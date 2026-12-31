//! MP4 capture. Each resumed segment has a fresh screen stream and audio
//! inputs. Pauses release the devices and never become gaps in the movie.
mod audio;
mod microphone;
mod options;
mod writer;

use super::{
    Region,
    capture::Live,
    output::{Command, Pending, Report, Saved},
};
use microphone::Microphone;
use objc2::{
    rc::{Retained, autoreleasepool},
    runtime::ProtocolObject,
};
use objc2_core_foundation::CFRetained;
use objc2_core_media::{CMClock, CMSampleBuffer, CMTime, CMTimeFlags, CMTimeRoundingMethod};
use objc2_foundation::{NSActivityOptions, NSObjectProtocol, NSProcessInfo, ns_string};
pub use options::{Options, Resolution};
use snaploom::Result;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    ptr::NonNull,
    sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TryRecvError},
    time::{Duration, Instant},
};
use writer::Movie;

pub(super) const RATE: i32 = 48_000;
const TICK: Duration = Duration::from_millis(25);

fn time(ticks: i64) -> CMTime {
    unsafe { CMTime::new(ticks, RATE) }
}
fn ticks(time: CMTime) -> Result<i64> {
    if time.timescale <= 0
        || !time.flags.contains(CMTimeFlags::Valid)
        || time.flags.intersects(CMTimeFlags::ImpliedValueFlagsMask)
    {
        return Err("录屏样本时间戳无效".into());
    }
    Ok(unsafe { time.convert_scale(RATE, CMTimeRoundingMethod::Default) }.value)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Track {
    Screen,
    System,
    Mic,
}

pub(super) struct Sample {
    track: Track,
    data: CFRetained<CMSampleBuffer>,
}

// SAFETY: callbacks retain only fully ready samples and transfer them to
// one consumer. The worker never modifies sample data or attachments.
unsafe impl Send for Sample {}

impl Sample {
    pub(super) fn offer(tx: &SyncSender<Self>, track: Track, sample: &CMSampleBuffer) {
        unsafe {
            if sample.is_valid() && sample.data_is_ready() && sample.num_samples() > 0 {
                let data = CFRetained::retain(NonNull::from(sample));
                let _ = tx.try_send(Self { track, data });
            }
        }
    }
}

struct Segment {
    screen: Live,
    mic: Option<Microphone>,
    samples: Receiver<Sample>,
    host: CFRetained<CMClock>,
    started: Instant,
    first_pts: Option<i64>,
    offset: i64,
    gain: f32,
    activity: Retained<ProtocolObject<dyn NSObjectProtocol>>,
}

impl Segment {
    fn start(area: Region, options: Options, offset: i64) -> Result<Self> {
        let (tx, samples) = mpsc::sync_channel(12);
        let mic = options
            .microphone
            .then(|| Microphone::start(tx.clone()))
            .transpose()?;
        let screen = Live::movie(area, options, tx)?;
        Ok(Self {
            screen,
            mic,
            samples,
            host: unsafe { CMClock::host_time_clock() },
            started: Instant::now(),
            first_pts: None,
            offset,
            gain: if options.microphone && options.system_audio {
                0.7
            } else {
                1.0
            },
            activity: NSProcessInfo::processInfo().beginActivityWithOptions_reason(
                NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
                ns_string!("Snaploom 正在录屏"),
            ),
        })
    }

    fn elapsed(&self) -> Result<i64> {
        match self.first_pts {
            Some(first) => Ok(self.offset + (ticks(unsafe { self.host.time() })? - first).max(0)),
            None => Ok(self.offset),
        }
    }

    fn next(&mut self, movie: &mut Movie) -> Result<()> {
        self.screen.check()?;
        if self.first_pts.is_none() && self.started.elapsed() > Duration::from_secs(8) {
            return Err("未收到录屏画面，请检查屏幕录制权限。".into());
        }
        let sample = match self.samples.recv_timeout(TICK) {
            Ok(sample) => sample,
            Err(RecvTimeoutError::Timeout) => return Ok(()),
            Err(_) => return Err("录屏采集已中断".into()),
        };
        let pts = unsafe { sample.data.presentation_time_stamp() };
        match sample.track {
            Track::Screen => {
                let Some(frame) = (unsafe { sample.data.image_buffer() }) else {
                    return Ok(());
                };
                let pts = ticks(pts)?;
                let position = if let Some(first) = self.first_pts {
                    self.offset + pts - first
                } else {
                    // A display that was idle may start with a cached frame.
                    // Don't add time from before the user started recording.
                    let now = ticks(unsafe { self.host.time() })?;
                    self.first_pts = Some(pts.clamp(now - i64::from(RATE) / 4, now));
                    self.offset
                };
                movie.push(frame, position)?;
            }
            Track::System | Track::Mic => {
                let Some(first) = self.first_pts else {
                    return Ok(());
                };
                let pts = if sample.track == Track::Mic {
                    self.mic
                        .as_ref()
                        .ok_or("未启动麦克风")?
                        .host_time(pts, &self.host)?
                } else {
                    pts
                };
                let start = self.offset + ticks(pts)? - first;
                movie.mix(start, &audio::decode(&sample.data)?, self.gain)?;
            }
        }
        Ok(())
    }
}

impl Drop for Segment {
    fn drop(&mut self) {
        // Keep the background menu-bar process responsive during capture,
        // then allow App Nap again as soon as the user pauses or stops.
        unsafe { NSProcessInfo::processInfo().endActivity(&self.activity) }
    }
}

fn permitted(rx: &Receiver<Command>) -> Result<bool> {
    let permission = microphone::authorize()?;
    loop {
        if !matches!(rx.try_recv(), Err(TryRecvError::Empty)) {
            return Ok(false);
        }
        match permission.recv_timeout(TICK) {
            Ok(true) => return Ok(true),
            Err(RecvTimeoutError::Timeout) => {}
            _ => return Err("请在「系统设置 → 隐私与安全性 → 麦克风」中允许 Snaploom 使用麦克风，或关闭录屏菜单中的麦克风。".into()),
        }
    }
}

pub(super) fn record(
    area: Region,
    options: Options,
    rx: Receiver<Command>,
    report: impl Fn(Report),
) -> Result<Option<Saved>> {
    if options.microphone && !permitted(&rx)? {
        return Ok(None);
    }
    let file = Pending::movie()?;
    let mut movie = Movie::new(file.path(), options.dimensions(area), options)?;
    fs::set_permissions(file.path(), fs::Permissions::from_mode(0o600))
        .map_err(|e| e.to_string())?;
    let mut end = 0;
    let interruption = 'capture: loop {
        let mut segment = match Segment::start(area, options, end) {
            Ok(segment) => segment,
            Err(error) => break Some(error),
        };
        let mut seconds = None;
        let pause = loop {
            match rx.try_recv() {
                Ok(Command::Cancel) | Err(TryRecvError::Disconnected) => return Ok(None),
                Ok(Command::Finish) => break false,
                Ok(Command::Pause) if segment.first_pts.is_some() => break true,
                _ => {}
            }
            if let Err(error) = autoreleasepool(|_| segment.next(&mut movie)) {
                break 'capture Some(error);
            }
            if segment.first_pts.is_some() {
                end = segment.elapsed()?;
                autoreleasepool(|_| movie.advance(end, false))?;
                let now = (end / i64::from(RATE)) as u64;
                if seconds != Some(now) {
                    report(Report::Video {
                        seconds: now,
                        paused: false,
                    });
                    seconds = Some(now);
                }
            }
        };
        end = segment.elapsed()?;
        drop(segment);
        if !pause {
            break None;
        }
        movie.advance(end, true)?;
        report(Report::Video {
            seconds: (end / i64::from(RATE)) as u64,
            paused: true,
        });
        loop {
            match rx.recv() {
                Ok(Command::Cancel) | Err(_) => return Ok(None),
                Ok(Command::Finish) => break 'capture None,
                Ok(Command::Resume) => break,
                Ok(Command::Pause) => {}
            }
        }
    };
    report(Report::Saving);
    // On a capture interruption (e.g. display disconnected on resume),
    // finalize the portion already recorded if the encoder is still usable.
    if let Some(error) = interruption {
        if !movie.has_frame() {
            return Err(error);
        }
        movie.finish(end)?;
        let saved = file.publish()?;
        return Err(format!(
            "录屏中断。{error}\n已录制的部分保存在 {}",
            saved.display()
        ));
    }
    movie.finish(end)?;
    Ok(Some(Saved {
        path: file.publish()?,
        poster: None,
        message: "视频已保存",
    }))
}
