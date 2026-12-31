//! Exercise the real file/recording pipeline with a deterministic screen and
//! a private output directory. Never touches the user's Pictures or clipboard.
#![cfg(unix)]
use snaploom::{Image, Result};
use std::{
    fs,
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};

#[path = "../src/mac/frame_queue.rs"]
mod frame_queue;
#[allow(dead_code)] // Video commands and reports are covered by macOS tests.
#[path = "../src/mac/output.rs"]
mod output;
use output::{Command, Saved};

fn output_directory() -> Result<PathBuf> {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    Ok(DIR
        .get_or_init(|| {
            let serial = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
            let path =
                std::env::temp_dir().join(format!("snaploom-test-{}-{serial}", std::process::id()));
            fs::create_dir(&path).unwrap();
            path
        })
        .clone())
}

mod capture {
    use super::*;
    use std::cell::RefCell;
    pub struct Region(pub Vec<Image>, pub mpsc::Sender<Command>, pub bool);
    pub struct Live {
        _sender: mpsc::Sender<Command>,
    }
    impl Live {
        pub fn start(area: Region, _: bool) -> Result<(Self, Frames)> {
            Ok((
                Self {
                    _sender: area.1.clone(),
                },
                Frames(RefCell::new(area)),
            ))
        }
        pub fn check(&self) -> Result<()> {
            Ok(())
        }
    }
    // Stop after the last test frame, without timers or a WindowServer.
    pub struct Frames(RefCell<Region>);
    impl Frames {
        pub fn recv_timeout(&self, _: Duration) -> std::result::Result<(Image, Instant), ()> {
            let mut region = self.0.borrow_mut();
            let image = region.0.remove(0);
            if region.0.is_empty() {
                region
                    .1
                    .send(if region.2 {
                        Command::Cancel
                    } else {
                        Command::Finish
                    })
                    .unwrap();
            }
            Ok((image, Instant::now()))
        }
    }
}

fn record(frames: Vec<Image>, gif: bool, cancel: bool) -> Option<Saved> {
    let (tx, rx) = mpsc::channel();
    let first = frames[0].clone();
    let got_preview = std::cell::Cell::new(false);
    let result = output::record(capture::Region(frames, tx, cancel), gif, rx, |report| {
        use output::Report;
        match report {
            Report::Preview(height, preview) => {
                assert!(!gif);
                if !got_preview.replace(true) {
                    assert_eq!(height, first.height);
                    assert_eq!(preview.rgb, first.rgb);
                }
            }
            Report::Gif(elapsed) => {
                assert!(gif && elapsed <= 60);
            }
            Report::Gap => panic!("unexpected gap"),
            Report::Video { seconds, paused } => panic!("unexpected video {seconds} {paused}"),
            Report::Saving => assert!(!cancel),
        }
    })
    .unwrap();
    assert_eq!(got_preview.get(), !gif);
    result
}
fn png(image: &Image) -> Vec<u8> {
    let mut bytes = Vec::new();
    image.png(&mut bytes).unwrap();
    bytes
}

#[test]
fn screenshot_save_as_writes_only_the_chosen_png_and_preserves_it_on_failure() {
    let dir = std::env::temp_dir().join(format!(
        "snaploom-save-as-{}-{}",
        std::process::id(),
        std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    let target = dir.join("我的截图 1.png");
    let image = Image {
        width: 2,
        height: 1,
        rgb: vec![250, 12, 9, 3, 10, 255],
    };
    output::save_png(&image, &target).unwrap();
    assert_eq!(fs::read(&target).unwrap(), png(&image));

    let crop = image.crop(1, 0, 1, 1);
    output::save_png(&crop, &target).unwrap();
    let expected = png(&crop);
    assert_eq!(fs::read(&target).unwrap(), expected);
    let invalid = image.crop(0, 0, 0, 0);
    assert!(output::save_png(&invalid, &target).is_err());
    assert_eq!(fs::read(&target).unwrap(), expected);
    assert!(output::save_png(&image, &dir.join("missing/fail.png")).is_err());
    fs::remove_file(target).unwrap();
    fs::remove_dir(dir).unwrap(); // No partial files or second copy.
}

#[test]
fn recording_and_clipboard_payloads() {
    let page = Image {
        width: 128,
        height: 160,
        rgb: (0usize..128 * 160 * 3)
            .map(|i| ((i * i / 193) % 256) as u8)
            .collect(),
    };
    let frames = || vec![page.crop(0, 0, 128, 120), page.crop(0, 40, 128, 120)];
    let dir = output_directory().unwrap();
    let pending = output::Pending::movie().unwrap();
    fs::write(pending.path(), b"partial movie").unwrap();
    let path = pending.path().to_owned();
    drop(pending);
    assert!(!path.exists());
    let pending = output::Pending::movie().unwrap();
    fs::write(pending.path(), b"encoded movie").unwrap();
    let movie = pending.publish().unwrap();
    assert_eq!(movie.extension().unwrap(), "mp4");
    let target = dir.join("录屏 副本.mp4");
    output::save_copy(&movie, &target).unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"encoded movie");
    fs::remove_file(target).unwrap();
    fs::remove_file(movie).unwrap();
    let first = png(&frames()[0]);

    let scroll = record(frames(), false, false).unwrap();
    assert_eq!(scroll.message, "已保存");
    assert!(scroll.poster.is_none());
    let bytes = fs::read(&scroll.path).unwrap();
    let mut reader = png::Decoder::new(std::io::Cursor::new(&bytes))
        .read_info()
        .unwrap();
    let mut rgb = vec![0; page.rgb.len()];
    reader.next_frame(&mut rgb).unwrap();
    assert_eq!(rgb, page.rgb);
    let target = dir.join("网页 长图.png");
    fs::write(&target, b"old data").unwrap();
    output::save_copy(&scroll.path, &target).unwrap();
    assert_eq!(fs::read(&target).unwrap(), bytes);
    output::save_copy(&scroll.path, &scroll.path).unwrap();
    assert_eq!(fs::read(&scroll.path).unwrap(), bytes);
    assert!(output::save_copy(&dir, &target).is_err());
    assert_eq!(fs::read(&target).unwrap(), bytes);
    fs::remove_file(target).unwrap();
    fs::remove_file(scroll.path).unwrap();

    let gif = record(frames(), true, false).unwrap();
    assert_eq!(gif.poster.as_deref(), Some(first.as_slice()));
    let bytes = fs::read(&gif.path).unwrap();
    let target = dir.join("演示 动图.gif");
    output::save_copy(&gif.path, &target).unwrap();
    let exported = fs::read(&target).unwrap();
    assert_eq!(exported, bytes);
    assert!(output::save_copy(&gif.path, &dir.join("missing").join("fail.gif")).is_err());
    assert_eq!(fs::read(&gif.path).unwrap(), bytes);
    fs::remove_file(target).unwrap();
    let mut decoder = gif::DecodeOptions::new().read_info(&exported[..]).unwrap();
    assert!(decoder.read_next_frame().unwrap().is_some());
    assert!(decoder.read_next_frame().unwrap().is_some());
    assert!(decoder.read_next_frame().unwrap().is_none());
    fs::remove_file(gif.path).unwrap();

    assert!(record(frames(), true, true).is_none());
    assert!(record(frames(), false, true).is_none());
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    fs::remove_dir(dir).unwrap();
}
