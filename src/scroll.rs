//! Append only the newly visible strip. Match consecutive viewports, never
//! the entire growing document, so matching cost is independent of its length.
use super::{Image, Result, write_png};
use std::io::Write;

const MAX_PIXELS: usize = 36_000_000;
const COLUMNS: usize = 48;
type Row = [u8; COLUMNS];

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
    rows: Vec<Row>,
    last_start: usize,
    height: usize,
}

impl Scroll {
    pub fn new(first: Image) -> Self {
        Self {
            height: first.height,
            rows: fingerprint(&first),
            last: first,
            last_start: 0,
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
        let rows = fingerprint(&next);
        if self.rows == rows {
            return Update::Same;
        }
        let Some((dy, seam)) = displacement(&self.rows, &rows) else {
            // A small reverse scroll (e.g. trackpad bounce) is already in the
            // output. Keep the furthest confirmed viewport as the anchor.
            let captured = self.height - self.last.height;
            if captured > 0
                && displacement(&rows, &self.rows).is_some_and(|(back, _)| back <= captured)
            {
                return Update::Same;
            }
            return Update::Uncertain;
        };
        if dy == 0 {
            return Update::Same;
        }
        if w * (self.height + dy) > MAX_PIXELS {
            return Update::Full;
        }
        // Join inside matching content. This keeps one copy of a fixed
        // heading from the first frame and one footer from the final frame.
        let seam = seam.max(self.last_start.saturating_sub(dy));
        let stride = w * 3;
        let strip = &self.last.rgb[self.last_start * stride..(dy + seam) * stride];
        if !strip.is_empty() {
            self.strips.push(strip.to_vec());
        }
        self.last_start = seam;
        self.rows = rows;
        self.last = next;
        self.height += dy;
        Update::Added(dy)
    }

    fn bands(&self) -> impl Iterator<Item = &[u8]> {
        self.strips.iter().map(Vec::as_slice).chain(std::iter::once(
            &self.last.rgb[self.last_start * self.last.width * 3..],
        ))
    }

    /// Sample directly from the stitched strips. No full-length bitmap is
    /// allocated, including for 36 MP documents.
    pub fn preview(&self, max_w: usize, max_h: usize) -> Image {
        let w = self.last.width;
        let factor = (max_w as f64 / w as f64)
            .min(max_h as f64 / self.height as f64)
            .min(1.);
        let width = (w as f64 * factor).round().max(1.) as usize;
        let height = (self.height as f64 * factor).round().max(1.) as usize;
        // Column positions are identical on every row of the preview.
        let columns: Vec<_> = (0..width)
            .map(|x| (2 * x + 1) * w / (2 * width) * 3)
            .collect();
        let mut rgb = Vec::with_capacity(width * height * 3);
        let mut first = 0;
        let mut y = 0;
        for band in self.bands() {
            let end = first + band.len() / (w * 3);
            while y < height {
                let row = if height > 1 {
                    y * (self.height - 1) / (height - 1)
                } else {
                    self.height - 1
                };
                if row >= end {
                    break;
                }
                let start = (row - first) * w * 3;
                for &x in &columns {
                    let index = start + x;
                    rgb.extend_from_slice(&band[index..index + 3]);
                }
                y += 1;
            }
            first = end;
        }
        Image { width, height, rgb }
    }

    pub fn png(&self, mut writer: impl Write) -> Result<()> {
        write_png(&mut writer, self.last.width, self.height, &mut self.bands())
    }
}

// Sample across each line rather than the scrollbar or window edges.
// Luma is used only for registration. Original RGB pixels are preserved.
fn fingerprint(img: &Image) -> Vec<Row> {
    if img.width == 0 {
        return vec![];
    }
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

fn error(a: &Row, b: &Row) -> u32 {
    a.iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(*y).min(48) as u32)
        .sum()
}

// Return a positive translation and the first row to keep in the new frame.
// Discard stationary edge bands only for registration, never from the output.
fn displacement(a: &[Row], b: &[Row]) -> Option<(usize, usize)> {
    let h = a.len();
    let changed = |i: &usize| error(&a[*i], &b[*i]) >= COLUMNS as u32;
    let Some(top) = (0..h).find(changed) else {
        return Some((0, 0));
    };
    let end = (top..h).rfind(changed)? + 1;
    if (top != 0 || end < h)
        && end - top >= 48
        && let Some(dy) = offset(&a[top..end], &b[top..end])
    {
        return Some((dy, top + (end - top - dy) / 2));
    }
    // Unchanged margins can just be whitespace on a sparse document.
    offset(a, b).map(|dy| (dy, (h - dy) / 2))
}

fn offset(a: &[Row], b: &[Row]) -> Option<usize> {
    let h = a.len();
    // At speed, as little as 1/8 of a screen can suffice if distinctive.
    // Verify the full overlap and reject ties, including periodic content.
    let min_overlap = h.div_ceil(8).max(24);
    if h < min_overlap {
        return None;
    }
    let score = |dy: usize, lines: usize, limit: f64| {
        let scale = (lines * COLUMNS) as f64;
        let budget = (limit * scale).ceil() as u32;
        let mut err = 0u32;
        for n in 0..lines {
            let y = (2 * n + 1) * (h - dy) / (2 * lines);
            err += error(&a[dy + y], &b[y]);
            if err > budget {
                return f64::INFINITY;
            }
        }
        err as f64 / scale
    };
    let mut best = (f64::INFINITY, 0);
    let mut second = f64::MAX;
    for dy in 0..=h - min_overlap {
        // All terms are non-negative. Once even a tie is impossible, skip
        // the remaining samples. The best score can only decrease.
        let limit = best.0.min(2.4) * 1.25 + 0.08;
        let value = score(dy, 40.min(h - dy), limit);
        if value < best.0 {
            second = best.0;
            best = (value, dy);
        } else {
            second = second.min(value);
        }
    }
    let (value, dy) = best;
    if value > 2.4 || second < value * 1.25 + 0.08 {
        return None;
    }
    let loss = score(dy, h - dy, 2.5);
    if loss > 2.5 {
        return None;
    }
    // Similar-looking lines on white backgrounds can have low absolute
    // error even at the wrong offset. Compare the mismatch to the detail in
    // the overlap itself. Short overlaps need especially strong evidence.
    let fast = dy > h * 2 / 3;
    if dy > 0 && (fast || loss > 0.1) {
        let detail: u32 = b[..h - dy].windows(4).map(|w| error(&w[0], &w[3])).sum();
        let detail = detail as f64 / ((h - dy - 3) * COLUMNS) as f64;
        if (fast && detail < 0.24) || loss > 0.1 + detail * if fast { 0.14 } else { 0.4 } {
            return None;
        }
    }
    Some(dy)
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
        assert_eq!(s.push(slice(56)), Update::Same); // previously captured
        for y in [172, 233, 311, 360] {
            assert!(matches!(s.push(slice(y)), Update::Added(_)));
        }
        assert_pixels(&s, &img);
    }

    fn assert_pixels(s: &Scroll, img: &Image) {
        assert_eq!(s.height(), img.height);
        assert!(s.preview(img.width, img.height).rgb == img.rgb);
        let thumb = s.preview(64, 130);
        assert!(thumb.width <= 64 && thumb.height <= 130);
        assert_eq!(thumb.rgb.len(), thumb.width * thumb.height * 3);
        let last = (img.height - 1) * img.width * 3 + (img.width / (2 * thumb.width)) * 3;
        assert_eq!(
            &thumb.rgb[(thumb.height - 1) * thumb.width * 3..][..3],
            &img.rgb[last..last + 3]
        );
        let mut png = Vec::new();
        s.png(&mut png).unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let mut rgb = vec![0; img.rgb.len()];
        let info = reader.next_frame(&mut rgb).unwrap();
        assert_eq!(
            (info.width as usize, info.height as usize),
            (img.width, img.height)
        );
        assert!(rgb == img.rgb, "output contains a gap or repeated pixels");
    }

    #[test]
    fn quick_swipe_bounce_and_missed_frame() {
        let img = page(140, 1450);
        let view = |y| img.crop(0, y, 140, 400);
        let mut s = Scroll::new(view(0));
        assert_eq!(s.push(view(350)), Update::Added(350));
        assert_eq!(s.push(view(339)), Update::Same);
        // A dropped transition must not replace the last good anchor.
        assert_eq!(s.push(view(920)), Update::Uncertain);
        assert_eq!(s.height(), 750);
        for (y, delta) in [(668, 318), (671, 3), (700, 29), (1050, 350)] {
            assert_eq!(s.push(view(y)), Update::Added(delta));
        }
        assert_pixels(&s, &img);
    }

    #[test]
    fn stationary_edges_appear_only_once() {
        let img = page(144, 1060);
        let stride = img.width * 3;
        // Fixed top 60 and bottom 40, 300 rows of scrolling content.
        let view = |y| {
            let mut frame = img.crop(0, y, img.width, 400);
            frame.rgb[..60 * stride].copy_from_slice(&img.rgb[..60 * stride]);
            frame.rgb[360 * stride..].copy_from_slice(&img.rgb[1020 * stride..]);
            frame
        };
        let mut s = Scroll::new(view(0));
        for y in [10, 85, 335, 419, 420, 660] {
            let start = s.height() - 400;
            assert_eq!(s.push(view(y)), Update::Added(y - start));
        }
        assert_pixels(&s, &img);
    }

    #[test]
    fn no_jump_across_missing_or_blank_overlaps() {
        let mut img = page(96, 800);
        let mut s = Scroll::new(img.crop(0, 0, 96, 320));
        assert_eq!(s.push(img.crop(0, 380, 96, 320)), Update::Uncertain);
        assert_eq!(s.height(), 320);
        img.rgb[96 * 3 * 260..96 * 3 * 320].fill(255);
        let mut s = Scroll::new(img.crop(0, 0, 96, 320));
        assert_eq!(s.push(img.crop(0, 260, 96, 320)), Update::Uncertain);
        assert_eq!(s.height(), 320);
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
