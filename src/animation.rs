//! Bounded-memory GIF writer. Retain the most recent indexed frame until
//! its actual duration (including duplicate or dropped frames) is known.
use crate::{Image, Result};
use gif::{DisposalMethod, Encoder, Frame, Repeat};
use std::{borrow::Cow, io::Write, time::Duration};

pub struct Animation<W: Write> {
    writer: Encoder<W>,
    width: usize,
    height: usize,
    pending: Option<Frame<'static>>,
    previous: Vec<u8>,
    since: u64,
}

// A shared 6³ color cube and 40 extra grays keep UI text consistent and
// avoid per-frame palette training and temporal color flicker.
fn palette() -> Vec<u8> {
    let mut table = Vec::with_capacity(768);
    for i in 0u8..216 {
        table.extend_from_slice(&[i / 36 * 51, i / 6 % 6 * 51, i % 6 * 51]);
    }
    for i in 0..40 {
        table.extend_from_slice(&[(i * 255 / 39) as u8; 3]);
    }
    table
}

fn index(p: &[u8]) -> u8 {
    let (r, g, b) = (p[0] as usize, p[1] as usize, p[2] as usize);
    if r.max(g).max(b) - r.min(g).min(b) < 12 {
        return 216 + (((r + g + b) * 13 + 127) / 255) as u8;
    }
    (((r + 25) / 51) * 36 + ((g + 25) / 51) * 6 + (b + 25) / 51) as u8
}

impl<W: Write> Animation<W> {
    pub fn new(w: usize, h: usize, writer: W) -> Result<Self> {
        if w == 0 || h == 0 || w > u16::MAX as usize || h > u16::MAX as usize {
            return Err("GIF 尺寸无效".into());
        }
        let mut writer =
            Encoder::new(writer, w as u16, h as u16, &palette()).map_err(|e| e.to_string())?;
        writer
            .set_repeat(Repeat::Infinite)
            .map_err(|e| e.to_string())?;
        Ok(Self {
            writer,
            width: w,
            height: h,
            pending: None,
            previous: vec![0; w * h],
            since: 0,
        })
    }

    pub fn push(&mut self, img: &Image, elapsed: Duration) -> Result<()> {
        let (w, h) = (self.width, self.height);
        if (w, h) != (img.width, img.height) {
            return Err("录制过程中屏幕尺寸改变".into());
        }
        let first = self.pending.is_none();
        let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
        for (y, (row, old)) in img
            .rgb
            .chunks_exact(w * 3)
            .zip(self.previous.chunks_exact_mut(w))
            .enumerate()
        {
            for (x, (pixel, last)) in row.chunks_exact(3).zip(old).enumerate() {
                let value = index(pixel);
                if first || value != *last {
                    *last = value;
                    left = left.min(x);
                    right = right.max(x + 1);
                    top = top.min(y);
                    bottom = y + 1;
                }
            }
        }
        if bottom == 0 {
            return Ok(());
        }
        // The encoder consumes each delta synchronously. Reuse its storage
        // for the next delta, but release a full-frame buffer after a switch
        // to small changes such as a blinking caret.
        let mut data = self.flush(elapsed)?;
        let size = (right - left) * (bottom - top);
        if data.capacity() > size.saturating_mul(4).max(65536) {
            data = Vec::with_capacity(size);
        } else {
            data.clear();
            data.reserve_exact(size);
        }
        for y in top..bottom {
            data.extend_from_slice(&self.previous[y * w + left..y * w + right]);
        }
        self.pending = Some(Frame {
            left: left as u16,
            top: top as u16,
            width: (right - left) as u16,
            height: (bottom - top) as u16,
            dispose: DisposalMethod::Keep,
            buffer: Cow::Owned(data),
            ..Frame::default()
        });
        Ok(())
    }

    fn flush(&mut self, elapsed: Duration) -> Result<Vec<u8>> {
        let now = ((elapsed.as_millis() + 5) / 10) as u64;
        let buffer = if let Some(mut frame) = self.pending.take() {
            frame.delay = now.saturating_sub(self.since).clamp(2, 65535) as u16;
            self.writer.write_frame(&frame).map_err(|e| e.to_string())?;
            frame.buffer.into_owned()
        } else {
            Vec::new()
        };
        self.since = now;
        Ok(buffer)
    }

    pub fn finish(mut self, elapsed: Duration) -> Result<W> {
        if self.pending.is_none() {
            return Err("没有录到画面".into());
        }
        self.flush(elapsed)?;
        self.writer.into_inner().map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reuse_delta_buffer_but_release_oversized_storage() {
        let mut gif = Animation::new(512, 256, Vec::new()).unwrap();
        let mut img = Image {
            width: 512,
            height: 256,
            rgb: vec![0; 512 * 256 * 3],
        };
        gif.push(&img, Duration::ZERO).unwrap();
        let first = gif.pending.as_ref().unwrap().buffer.as_ptr();
        img.rgb.fill(255);
        gif.push(&img, Duration::from_millis(100)).unwrap();
        assert_eq!(first, gif.pending.as_ref().unwrap().buffer.as_ptr());
        img.rgb[0] = 0;
        gif.push(&img, Duration::from_millis(200)).unwrap();
        let Cow::Owned(delta) = &gif.pending.as_ref().unwrap().buffer else {
            panic!()
        };
        assert_eq!(delta.len(), 1);
        assert!(delta.capacity() < 1024);
        gif.finish(Duration::from_millis(300)).unwrap();
    }

    #[test]
    fn decode_deltas_and_timestamps() {
        let mut gif = Animation::new(80, 36, Vec::new()).unwrap();
        let mut img = Image {
            width: 80,
            height: 36,
            rgb: vec![255; 80 * 36 * 3],
        };
        gif.push(&img, Duration::ZERO).unwrap();
        gif.push(&img, Duration::from_millis(175)).unwrap();
        let off = (80 * 9 + 13) * 3;
        img.rgb[off..off + 3].copy_from_slice(&[255, 0, 0]);
        gif.push(&img, Duration::from_millis(410)).unwrap();
        let bytes = gif.finish(Duration::from_millis(700)).unwrap();
        let mut decoder = gif::DecodeOptions::new();
        decoder.set_color_output(gif::ColorOutput::RGBA);
        let mut r = decoder.read_info(&bytes[..]).unwrap();
        let f = r.read_next_frame().unwrap().unwrap();
        assert_eq!((f.width, f.height, f.delay), (80, 36, 41));
        let f = r.read_next_frame().unwrap().unwrap();
        assert_eq!(
            (f.left, f.top, f.width, f.height, f.delay),
            (13, 9, 1, 1, 29)
        );
        assert_eq!(&f.buffer[..], &[255, 0, 0, 255]);
        assert!(r.read_next_frame().unwrap().is_none());
    }

    #[test]
    fn static_frame_and_invalid_dimensions() {
        assert!(Animation::new(0, 40, Vec::new()).is_err());
        let mut gif = Animation::new(10, 10, Vec::new()).unwrap();
        let img = Image {
            width: 10,
            height: 10,
            rgb: vec![0; 300],
        };
        gif.push(&img, Duration::ZERO).unwrap();
        let bytes = gif.finish(Duration::from_secs(4)).unwrap();
        let mut r = gif::DecodeOptions::new().read_info(&bytes[..]).unwrap();
        assert_eq!(r.read_next_frame().unwrap().unwrap().delay, 400);
    }
}
