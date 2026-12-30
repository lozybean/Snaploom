//! Append only the newly visible strip. Match consecutive viewports, never
//! the entire growing document, so matching cost is independent of its length.
use super::{Image, Result, write_png};
use std::io::Write;

const MAX_PIXELS: usize = 36_000_000;
const COLUMNS: usize = 48;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Update {
    Same,
    Added(usize),
    Uncertain,
    Full,
}

pub struct Scroll {
    strips: Vec<Vec<u8>>,
    last: Image,
    height: usize,
}

impl Scroll {
    pub fn new(first: Image) -> Self {
        Self {
            height: first.height,
            last: first,
            strips: Vec::new(),
        }
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn push(&mut self, next: Image) -> Update {
        let w = self.last.width;
        if (w, self.last.height) != (next.width, next.height) {
            return Update::Uncertain;
        }
        if self.last.rgb == next.rgb {
            return Update::Same;
        }
        let Some(dy) = displacement(&self.last, &next) else {
            return Update::Uncertain;
        };
        if dy == 0 {
            return Update::Same;
        }
        if w * (self.height + dy) > MAX_PIXELS {
            return Update::Full;
        }
        // Keep the stable top of the old viewport. Its bottom overlaps the new frame.
        self.strips.push(self.last.rgb[..dy * w * 3].to_vec());
        self.last = next;
        self.height += dy;
        Update::Added(dy)
    }

    pub fn png(&self, writer: impl Write) -> Result<()> {
        write_png(
            writer,
            self.last.width,
            self.height,
            self.strips
                .iter()
                .map(Vec::as_slice)
                .chain(std::iter::once(self.last.rgb.as_slice())),
        )
    }
}

// Sample across each line rather than the scrollbar or window edges.
// Luma is used only for registration. Original RGB pixels are preserved.
fn fingerprint(img: &Image) -> Vec<[u8; COLUMNS]> {
    img.rgb
        .chunks_exact(3 * img.width)
        .map(|row| {
            std::array::from_fn(|i| {
                let x = (i + 1) * img.width / (COLUMNS + 1) * 3;
                ((row[x] as u16 * 3 + row[x + 1] as u16 * 6 + row[x + 2] as u16) / 10) as u8
            })
        })
        .collect()
}

fn displacement(a: &Image, b: &Image) -> Option<usize> {
    let h = a.height;
    if h < 24 || a.width < 16 {
        return None;
    }
    let (a, b) = (fingerprint(a), fingerprint(b));
    if a == b {
        return Some(0);
    }
    // Examine 48 lines per hypothesis. A clipped loss tolerates blinking
    // carets, minor antialiasing differences and a few changing pixels.
    let score = |dy: usize, lines: usize| {
        let mut err = 0u32;
        for n in 0..lines {
            let y = (2 * n + 1) * (h - dy) / (2 * lines);
            for (p, q) in a[dy + y].iter().zip(&b[y]) {
                err += p.abs_diff(*q).min(48) as u32;
            }
        }
        err as f64 / (lines * COLUMNS) as f64
    };
    let mut best = (f64::MAX, 0);
    let mut second = f64::MAX;
    for dy in 0..=h * 2 / 3 {
        let error = score(dy, 48);
        if error < best.0 {
            second = best.0;
            best = (error, dy);
        } else {
            second = second.min(error);
        }
    }
    if best.0 > 2.4 || second < best.0 * 1.25 + 0.08 || score(best.1, h - best.1) > 2.5 {
        None
    } else {
        Some(best.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(width: usize, height: usize) -> Image {
        let mut seed = 713u32;
        let rgb = (0..width * height * 3)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            })
            .collect();
        Image { width, height, rgb }
    }

    #[test]
    fn scroll_encode_decode_exact_pixels() {
        let img = page(120, 540);
        let slice = |y| img.crop(0, y, 120, 180);
        let mut s = Scroll::new(slice(0));
        assert_eq!(s.push(slice(0)), Update::Same);
        assert_eq!(s.push(slice(165)), Update::Uncertain);
        assert_eq!(s.push(slice(87)), Update::Added(87));
        assert_eq!(s.push(slice(56)), Update::Uncertain);
        for y in [172, 233, 311, 360] {
            assert!(matches!(s.push(slice(y)), Update::Added(_)));
        }
        assert_eq!(s.height(), 540);
        let mut png = Vec::new();
        s.png(&mut png).unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let mut rgb = vec![0; img.rgb.len()];
        reader.next_frame(&mut rgb).unwrap();
        assert_eq!(rgb, img.rgb);
    }

    #[test]
    fn no_guess_for_periodic_content() {
        let mut repeat = page(128, 320);
        for i in 128 * 3 * 25..repeat.rgb.len() {
            repeat.rgb[i] = repeat.rgb[i % (128 * 3 * 25)];
        }
        let mut s = Scroll::new(repeat.crop(0, 0, 128, 180));
        assert_eq!(s.push(repeat.crop(0, 63, 128, 180)), Update::Uncertain);
    }

    #[test]
    fn match_text_and_ignore_caret() {
        let mut img = page(420, 680);
        for (i, pixel) in img.rgb.chunks_exact_mut(3).enumerate() {
            let (x, y) = (i % 420, i / 420);
            if y % 24 < 10 || !(25..=390).contains(&x) || pixel[0] < 145 {
                pixel.fill(255);
            } else {
                pixel.fill(22);
            }
        }
        let mut next = img.crop(0, 140, 420, 480);
        next.rgb[0..100].fill(0);
        assert_eq!(
            Scroll::new(img.crop(0, 0, 420, 480)).push(next),
            Update::Added(140)
        );
    }
}
