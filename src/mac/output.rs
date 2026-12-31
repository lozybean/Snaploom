use super::capture::{Live, Region};
use snaploom::{
    Result,
    animation::Animation,
    scroll::{Scroll, Update},
};
use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, TryRecvError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub struct Saved {
    pub path: PathBuf,
    pub poster: Option<Vec<u8>>,
    pub message: &'static str,
}

// Never show a partially written image or recording in Finder.
pub(super) struct Pending(PathBuf, PathBuf);
impl Pending {
    // AVAssetWriter creates the file itself, so give it a fresh path.
    pub(super) fn movie() -> Result<Self> {
        let dir = super::output_directory()?;
        let now = UNIX_EPOCH.elapsed().map_err(|e| e.to_string())?;
        Ok(Self(
            dir.join(format!(".Snaploom-{}.part.mp4", now.as_nanos())),
            dir.join(format!("Snaploom-{}.mp4", now.as_millis())),
        ))
    }
    pub(super) fn path(&self) -> &Path {
        &self.0
    }
    fn create(ext: &str) -> Result<(Self, BufWriter<File>)> {
        let dir = super::output_directory()?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?;
        let stem = format!("Snaploom-{}", now.as_millis());
        let temp = dir.join(format!(".{stem}.part"));
        Self::open(temp, dir.join(format!("{stem}.{ext}")))
    }
    // Keep the temporary file beside the user's destination so the final
    // rename is atomic, even when saving to another volume.
    fn at(target: &Path) -> Result<(Self, BufWriter<File>)> {
        let stamp = UNIX_EPOCH.elapsed().map_err(|e| e.to_string())?.as_nanos();
        let temp = target.with_file_name(format!(".snaploom-{stamp}.part"));
        Self::open(temp, target.to_owned())
    }
    fn open(temp: PathBuf, target: PathBuf) -> Result<(Self, BufWriter<File>)> {
        let file = File::options()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&temp)
            .map_err(|e| e.to_string())?;
        Ok((Self(temp, target), BufWriter::new(file)))
    }
    fn commit(self, mut writer: BufWriter<File>) -> Result<PathBuf> {
        writer.flush().map_err(|e| e.to_string())?;
        self.publish()
    }
    pub(super) fn publish(self) -> Result<PathBuf> {
        fs::rename(&self.0, &self.1).map_err(|e| e.to_string())?;
        Ok(self.1.clone())
    }
}

// Copy the finished encoding, never the preview or the GIF poster. A failed
// write must leave both the original and any previous destination intact.
pub fn save_copy(source: &Path, target: &Path) -> Result<()> {
    let mut input = File::open(source).map_err(|e| e.to_string())?;
    if source == target {
        return Ok(());
    }
    let (file, mut writer) = Pending::at(target)?;
    std::io::copy(&mut input, &mut writer).map_err(|e| e.to_string())?;
    file.commit(writer)?;
    Ok(())
}
impl Drop for Pending {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub fn save_png(image: &snaploom::Image, target: &Path) -> Result<()> {
    let (file, mut writer) = Pending::at(target)?;
    image.png(&mut writer)?;
    file.commit(writer)?;
    Ok(())
}

pub enum Command {
    Finish,
    Cancel,
    Pause,
    Resume,
}

pub enum Report {
    Preview(usize, snaploom::Image),
    Gap,
    Gif(u64),
    Video { seconds: u64, paused: bool },
    Saving,
}

// A failed comparison is transient until the stream has had time to
// catch up. Check on idle timeouts too: a static screen sends no new frame.
#[derive(Default)]
struct Progress {
    gap: Option<Instant>,
    alerted: bool,
    last_height: usize,
    last_report: Option<Instant>,
}

#[derive(Debug, PartialEq)]
enum DisplayChange {
    Gap,
    Refresh,
}

impl Progress {
    fn update(
        &mut self,
        now: Instant,
        change: Option<Update>,
        height: usize,
    ) -> Option<DisplayChange> {
        match change {
            Some(Update::Uncertain) => {
                self.gap.get_or_insert(now);
            }
            Some(Update::Added(_) | Update::Same) => {
                self.gap = None;
            }
            _ => {}
        }
        if let Some(start) = self.gap {
            if !self.alerted && now.duration_since(start) >= Duration::from_millis(450) {
                self.alerted = true;
                return Some(DisplayChange::Gap);
            }
            return None;
        }
        // Don't update the preview for every captured frame.
        let ready = self
            .last_report
            .is_none_or(|t| now.duration_since(t) >= Duration::from_millis(125));
        if self.alerted || (height != self.last_height && ready) {
            self.alerted = false;
            self.last_height = height;
            self.last_report = Some(now);
            return Some(DisplayChange::Refresh);
        }
        None
    }
}

pub fn record(
    area: Region,
    gif: bool,
    rx: Receiver<Command>,
    report: impl Fn(Report),
) -> Result<Option<Saved>> {
    let preview = |s: &Scroll, change| {
        report(match change {
            DisplayChange::Gap => Report::Gap,
            DisplayChange::Refresh => Report::Preview(s.height(), s.preview(480, 1200)),
        });
    };
    let (live, frames) = Live::start(area, gif)?;
    let started = Instant::now();
    let mut first = None;
    let mut animation = None;
    let mut poster = None;
    let mut scroll: Option<Scroll> = None;
    let mut seconds = None;
    let mut progress = Progress::default();
    let mut capped = false;
    loop {
        match rx.try_recv() {
            Ok(Command::Cancel) | Err(TryRecvError::Disconnected) => return Ok(None),
            Ok(Command::Finish) => break,
            Ok(Command::Pause | Command::Resume) | Err(TryRecvError::Empty) => {}
        }
        live.check()?;
        if let Some(t) = first {
            let elapsed = Instant::now().duration_since(t).as_secs();
            if gif && seconds != Some(elapsed) {
                seconds = Some(elapsed);
                report(Report::Gif(elapsed));
            }
            if elapsed >= if gif { 60 } else { 300 } {
                capped = true;
                break;
            }
        } else if started.elapsed() > Duration::from_secs(8) {
            return Err("没有收到屏幕画面".into());
        }
        let Ok((image, at)) = frames.recv_timeout(Duration::from_millis(100)) else {
            if let Some(s) = &scroll
                && let Some(refresh) = progress.update(Instant::now(), None, s.height())
            {
                preview(s, refresh);
            }
            continue;
        };
        let start = *first.get_or_insert(at);
        if gif {
            if animation.is_none() {
                let (file, writer) = Pending::create("gif")?;
                let mut png = Vec::new();
                image.png(&mut png)?;
                poster = Some(png);
                animation = Some((file, Animation::new(image.width, image.height, writer)?));
            }
            if let Some((_, gif)) = animation.as_mut() {
                gif.push(&image, at.duration_since(start))?
            }
        } else {
            let (change, height) = if let Some(s) = &mut scroll {
                (s.push(image), s.height())
            } else {
                let height = image.height;
                scroll = Some(Scroll::new(image));
                (Update::Same, height)
            };
            if change == Update::Full {
                capped = true;
                break;
            }
            if let Some(refresh) = progress.update(at, Some(change), height)
                && let Some(s) = &scroll
            {
                preview(s, refresh);
            }
        }
    }
    let end = Instant::now();
    drop(live);
    report(Report::Saving);
    let path = if let Some((file, gif)) = animation {
        file.commit(gif.finish(end.duration_since(first.unwrap()))?)?
    } else if let Some(s) = scroll {
        let (file, mut writer) = Pending::create("png")?;
        s.png(&mut writer)?;
        file.commit(writer)?
    } else {
        return Err("还未采集到画面".into());
    };
    let message = if progress.gap.is_some() {
        "仅保存已拼接部分"
    } else if capped {
        "已达上限，已保存"
    } else {
        "已保存"
    };
    Ok(Some(Saved {
        path,
        poster,
        message,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_retries_quietly_and_warns_only_for_unresolved_gaps() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut progress = Progress::default();
        assert!(progress.update(at(0), Some(Update::Same), 700).is_some());
        assert_eq!(progress.update(at(20), Some(Update::Uncertain), 700), None);
        assert_eq!(progress.update(at(75), Some(Update::Added(50)), 750), None);
        assert_eq!(
            progress.update(at(130), None, 750),
            Some(DisplayChange::Refresh)
        );
        assert!(progress.gap.is_none());
        assert_eq!(progress.update(at(200), Some(Update::Uncertain), 750), None);
        assert_eq!(progress.update(at(630), Some(Update::Uncertain), 750), None);
        assert_eq!(
            progress.update(at(660), None, 750),
            Some(DisplayChange::Gap)
        );
        assert_eq!(progress.update(at(800), None, 750), None);
        assert_eq!(
            progress.update(at(810), Some(Update::Same), 750),
            Some(DisplayChange::Refresh)
        );
        assert!(progress.gap.is_none());
    }
}
