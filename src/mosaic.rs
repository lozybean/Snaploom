//! Opaque, soft-edged mosaic. Only the selected pixels contribute.
//! Preview and export use the same grid, independent of display density.
use crate::Image;

pub struct Mosaic {
    columns: usize,
    rows: usize,
    colors: Vec<[u8; 3]>,
    width: usize,
    height: usize,
}

impl Mosaic {
    pub fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }
    pub fn sample(
        source: &Image,
        x: usize,
        y: usize,
        w: usize,
        h: usize,
        scale: f64,
    ) -> Option<Self> {
        Self::effect(source, [x, y, w, h], scale, 50, false)
    }

    pub fn effect(
        source: &Image,
        [x, y, w, h]: [usize; 4],
        scale: f64,
        strength: u8,
        blur: bool,
    ) -> Option<Self> {
        let width = w.min(source.width.saturating_sub(x));
        let height = h.min(source.height.saturating_sub(y));
        if width == 0 || height == 0 {
            return None;
        }

        // Divide the entire rectangle evenly: a thin last column should
        // never expose a sliver of unprocessed text along the edge.
        let span = 4. + 16. * strength.min(100) as f64 / 100.;
        let block = (span * scale.clamp(1., 4.) * if blur { 0.5 } else { 1. }).round() as usize;
        let columns = (width / block.max(1)).max(1);
        let rows = (height / block.max(1)).max(1);
        let mut colors = Vec::with_capacity(columns * rows);
        for row in 0..rows {
            let top = y + row * height / rows;
            let bottom = y + (row + 1) * height / rows;
            for col in 0..columns {
                let left = x + col * width / columns;
                let right = x + (col + 1) * width / columns;
                let mut sum = [0u32; 3];
                for line in top..bottom {
                    let start = (line * source.width + left) * 3;
                    for pixel in source.rgb[start..start + (right - left) * 3].chunks_exact(3) {
                        sum[0] += pixel[0] as u32;
                        sum[1] += pixel[1] as u32;
                        sum[2] += pixel[2] as u32;
                    }
                }
                let n = ((right - left) * (bottom - top)) as u32;
                // A small neutral lift gives dark areas a frosted finish.
                colors.push(sum.map(|v| ((v * 19 + 255 * n + 10 * n) / (20 * n)) as u8));
            }
        }
        if blur {
            // Separable blur over the opaque cell averages; never blend
            // sensitive source pixels back into the smoothed result.
            let mut temp = colors.clone();
            for _ in 0..3 {
                for y in 0..rows {
                    for x in 0..columns {
                        let i = y * columns + x;
                        let left = i - usize::from(x > 0);
                        let right = i + usize::from(x + 1 < columns);
                        temp[i] = mix(colors[i], mix(colors[left], colors[right], 128), 128);
                    }
                }
                for y in 0..rows {
                    for x in 0..columns {
                        let i = y * columns + x;
                        let top = i - columns * usize::from(y > 0);
                        let bottom = i + columns * usize::from(y + 1 < rows);
                        colors[i] = mix(temp[i], mix(temp[top], temp[bottom], 128), 128);
                    }
                }
            }
        }
        Some(Self {
            columns,
            rows,
            colors,
            width,
            height,
        })
    }

    /// AppKit scales this small, already softened bitmap to the selected
    /// bounds. Large Retina captures don't require another full-frame cache.
    pub fn preview(&self) -> Image {
        let width = self.width.min(self.columns * 10);
        let height = self.height.min(self.rows * 10);
        let mut image = Image {
            width,
            height,
            rgb: vec![0; 3 * width * height],
        };
        self.rasterize(&mut image, 0, 0, width, height);
        image
    }

    pub fn paint(&self, target: &mut Image, x: usize, y: usize) {
        self.rasterize(target, x, y, self.width, self.height)
    }

    fn rasterize(&self, target: &mut Image, x: usize, y: usize, width: usize, height: usize) {
        let w = width.min(target.width.saturating_sub(x));
        let h = height.min(target.height.saturating_sub(y));
        if w == 0 || h == 0 {
            return;
        }
        let horizontal: Vec<_> = (0..w).map(|i| blend(i, width, self.columns)).collect();
        let mut row = vec![[0; 3]; self.columns];
        for j in 0..h {
            let (a, b, alpha) = blend(j, height, self.rows);
            for (i, out) in row.iter_mut().enumerate() {
                *out = mix(
                    self.colors[a * self.columns + i],
                    self.colors[b * self.columns + i],
                    alpha,
                );
            }
            let offset = ((y + j) * target.width + x) * 3;
            for (dst, &(l, r, t)) in target.rgb[offset..offset + w * 3]
                .chunks_exact_mut(3)
                .zip(&horizontal)
            {
                dst.copy_from_slice(&mix(row[l], row[r], t));
            }
        }
    }
}

// Keep a flat center in each cell, smoothing only the transitions. The
// original pixels are never blended back in, even at the outer boundary.
fn blend(pixel: usize, span: usize, cells: usize) -> (usize, usize, u32) {
    let pos = ((pixel as f64 + 0.5) * cells as f64 / span as f64 - 0.5).max(0.);
    let start = pos.floor() as usize;
    let t = ((pos.fract() - 0.16) / 0.68).clamp(0., 1.);
    (
        start,
        (start + 1).min(cells - 1),
        (256. * t * t * (3. - 2. * t)).round() as u32,
    )
}

fn mix(left: [u8; 3], right: [u8; 3], t: u32) -> [u8; 3] {
    std::array::from_fn(|i| ((left[i] as u32 * (256 - t) + right[i] as u32 * t + 128) >> 8) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn solid(width: usize, height: usize, v: u8) -> Image {
        Image {
            width,
            height,
            rgb: vec![v; 3 * width * height],
        }
    }

    #[test]
    fn adjustable_block_size_and_blur() {
        let mut img = solid(120, 24, 0);
        for row in img.rgb.chunks_exact_mut(120 * 3) {
            row[60 * 3..].fill(255)
        }
        let patch =
            |strength, blur| Mosaic::effect(&img, [0, 0, 120, 24], 1., strength, blur).unwrap();
        let (fine, coarse, blur) = (patch(10, false), patch(100, false), patch(100, true));
        assert!(fine.columns > coarse.columns);
        let mut a = img.clone();
        let mut b = img.clone();
        coarse.paint(&mut a, 0, 0);
        blur.paint(&mut b, 0, 0);
        assert!(b.rgb[49 * 3] > a.rgb[49 * 3]);
        assert!(b.rgb[70 * 3] < a.rgb[70 * 3]);
    }

    #[test]
    fn averages_instead_of_exposing_text_or_painting_black() {
        let mut img = solid(37, 15, 235);
        for row in img.rgb.chunks_exact_mut(37 * 3) {
            for (x, c) in row.chunks_exact_mut(3).enumerate() {
                c.fill(if x % 2 == 0 { 255 } else { 0 });
            }
        }
        let m = Mosaic::sample(&img, 0, 0, 37, 15, 1.).unwrap();
        m.paint(&mut img, 0, 0);
        assert!(img.rgb.iter().all(|&v| (130..=145).contains(&v)));
        assert!(m.preview().rgb.iter().all(|&v| (130..=145).contains(&v)));
    }

    #[test]
    fn soft_edges_and_scaled_retina_blocks() {
        for scale in [1usize, 2] {
            let mut img = solid(24 * scale, 12 * scale, 0);
            for row in img.rgb.chunks_exact_mut(24 * 3 * scale) {
                row[12 * 3 * scale..].fill(255);
            }
            let m = Mosaic::sample(&img, 0, 0, img.width, img.height, scale as f64).unwrap();
            assert_eq!((m.columns, m.rows), (2, 1));
            m.paint(&mut img, 0, 0);
            let line: Vec<_> = img.rgb[..img.width * 3]
                .chunks_exact(3)
                .map(|p| p[0])
                .collect();
            assert!(line.windows(2).all(|w| w[0] <= w[1]));
            assert!(
                line[0] < 20
                    && line[12 * scale] > 120
                    && line[12 * scale] < 180
                    && line[23 * scale] == 255
            );
        }
    }

    #[test]
    fn clips_edges_and_never_samples_outside_selection() {
        let mut img = solid(73, 49, 0);
        let clean = solid(73, 49, 180);
        for y in 11..49 {
            img.rgb[(y * 73 + 12) * 3..(y + 1) * 73 * 3].fill(180);
        }
        let a = Mosaic::sample(&img, 12, 11, 100, 80, 2.).unwrap();
        let b = Mosaic::sample(&clean, 12, 11, 61, 38, 2.).unwrap();
        assert_eq!(a.preview().rgb, b.preview().rgb);
        let mut output = solid(64, 48, 7);
        a.paint(&mut output, 5, 10);
        for (i, p) in output.rgb.chunks_exact(3).enumerate() {
            assert_eq!(
                p,
                if i / 64 >= 10 && i % 64 >= 5 {
                    &[184; 3]
                } else {
                    &[7; 3]
                }
            );
        }
        assert!(Mosaic::sample(&img, 0, 0, 0, 4, 1.).is_none());
        assert!(Mosaic::sample(&img, 74, 0, 4, 4, 1.).is_none());
    }
}
