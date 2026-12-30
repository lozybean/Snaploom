//! Time the offline pipeline with a 1280x6480 RGB24 page. No AppKit,
//! display permission, file output or pasteboard interaction required.
use snaploom::{
    Image,
    animation::Animation,
    scroll::{Scroll, Update},
};
use std::{
    hint::black_box,
    time::{Duration, Instant},
};

fn main() -> Result<(), String> {
    let input = std::env::args_os()
        .nth(1)
        .ok_or("请提供一张 1280 × 6480、RGB24 格式的原始页面")?;
    let page = Image {
        width: 1280,
        height: 6480,
        rgb: std::fs::read(input).map_err(|e| e.to_string())?,
    };
    if page.rgb.len() != 1280 * 6480 * 3 {
        return Err("页面应为 1280 × 6480、每像素 3 字节的原始 RGB 数据".into());
    }
    let mut scroll = Scroll::new(page.crop(0, 0, 1280, 1080));
    let start = Instant::now();
    for i in 1..=36 {
        if scroll.push(page.crop(0, i * 150, 1280, 1080)) != Update::Added(150) {
            return Err(format!(
                "第 {i} 步无法正确拼接，请使用具有足够可区分内容的长页面"
            ));
        }
        if i % 3 == 0 {
            black_box(scroll.preview(480, 1200));
        }
    }
    let stitch = start.elapsed();
    let start = Instant::now();
    let mut png = Vec::new();
    scroll.png(&mut png)?;
    let encode = start.elapsed();
    drop(scroll);
    drop(png);
    let start = Instant::now();
    let mut gif = Animation::new(1280, 720, Vec::new())?;
    for i in 0..30 {
        gif.push(
            &page.crop(0, i * 35, 1280, 720),
            Duration::from_millis(i as u64 * 100),
        )?;
    }
    black_box(gif.finish(Duration::from_secs(3))?);
    let animated = start.elapsed();
    // Only the input size and stride matter for the channel conversion.
    let start = Instant::now();
    for _ in 0..24 {
        black_box(Image::from_bgra(
            1920,
            1080,
            1920 * 4,
            black_box(&page.rgb),
        )?);
    }
    println!(
        "拼接及预览 {stitch:.2?}   PNG {encode:.2?}   GIF {animated:.2?}   像素转换 {:.2?}",
        start.elapsed()
    );
    Ok(())
}
