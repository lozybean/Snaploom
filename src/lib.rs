//! Pixel processing, with no dependency on a particular window system.
pub mod animation;
pub mod auto_scroll;
pub mod history;
pub mod mosaic;
pub mod ocr;
pub mod qr;
pub mod scroll;
pub mod shortcut;

use std::io::Write;

pub type Result<T> = std::result::Result<T, String>;

/// Packed sRGB, top row first. No padding or alpha.
#[derive(Clone, Debug)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u8>,
}

impl Image {
    pub fn from_bgra(w: usize, h: usize, stride: usize, bytes: &[u8]) -> Result<Self> {
        if w == 0
            || h == 0
            || w > 16384
            || h > 16384
            || stride < 4 * w
            || stride.checked_mul(h).is_none_or(|len| len > bytes.len())
        {
            return Err("屏幕帧的尺寸无效".into());
        }
        let mut rgb = vec![0; w * h * 3];
        for (src, dst) in bytes.chunks_exact(stride).zip(rgb.chunks_exact_mut(w * 3)) {
            let (pixels, _) = src[..4 * w].as_chunks::<4>();
            let (out, _) = dst.as_chunks_mut::<3>();
            for (&[b, g, r, _], rgb) in pixels.iter().zip(out) {
                *rgb = [r, g, b];
            }
        }
        Ok(Self {
            width: w,
            height: h,
            rgb,
        })
    }

    pub fn crop(&self, x: usize, y: usize, w: usize, h: usize) -> Self {
        if x >= self.width || y >= self.height || w == 0 || h == 0 {
            return Self {
                width: 0,
                height: 0,
                rgb: Vec::new(),
            };
        }
        let w = w.min(self.width.saturating_sub(x));
        let h = h.min(self.height.saturating_sub(y));
        let mut rgb = Vec::with_capacity(w * h * 3);
        for row in self.rgb.chunks_exact(self.width * 3).skip(y).take(h) {
            rgb.extend_from_slice(&row[x * 3..(x + w) * 3]);
        }
        Self {
            width: w,
            height: h,
            rgb,
        }
    }

    pub fn png(&self, mut writer: impl Write) -> Result<()> {
        write_png(
            &mut writer,
            self.width,
            self.height,
            &mut std::iter::once(self.rgb.as_slice()),
        )
    }
}

// Still images, GIF posters and scroll bands share a single encoder.
#[inline(never)]
fn write_png(
    writer: &mut dyn Write,
    width: usize,
    height: usize,
    slices: &mut dyn Iterator<Item = &[u8]>,
) -> Result<()> {
    let mut enc = png::Encoder::new(writer, width as u32, height as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    enc.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let mut png = enc.write_header().map_err(|e| e.to_string())?;
    {
        let mut stream = png
            .stream_writer_with_size(65536)
            .map_err(|e| e.to_string())?;
        for bytes in slices {
            stream.write_all(bytes).map_err(|e| e.to_string())?;
        }
        stream.finish().map_err(|e| e.to_string())?;
    }
    png.finish().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padded_bgra_and_crop() {
        let i = Image::from_bgra(
            2,
            2,
            10,
            &[
                3, 2, 1, 255, 6, 5, 4, 255, 0, 0, 9, 8, 7, 255, 12, 11, 10, 255, 0, 0,
            ],
        )
        .unwrap();
        assert_eq!(i.crop(1, 0, 1, 2).rgb, [4, 5, 6, 10, 11, 12]);
        assert_eq!(i.crop(0, 1, 7, 9).rgb, [7, 8, 9, 10, 11, 12]);
        assert!(Image::from_bgra(2, 2, 8, &[0; 15]).is_err());
        assert!(i.crop(usize::MAX, 0, 3, 2).rgb.is_empty());
    }
}
