//! Publish one pasteboard item so recipients can negotiate image formats
//! without inserting the poster and the animation as separate attachments.
use super::output::Saved;
use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_app_kit::*;
use objc2_foundation::*;
use snaploom::Result;

fn item(data: &NSData, gif: Option<(&NSURL, &[u8])>) -> Result<Retained<NSPasteboardItem>> {
    let item = NSPasteboardItem::new();
    let png = unsafe { NSPasteboardTypePNG };
    if let Some((url, poster)) = gif {
        if !item.setData_forType(data, ns_string!("com.compuserve.gif")) {
            return Err("无法复制 GIF".into());
        }
        let path = url.absoluteString().ok_or("无法读取 GIF 路径")?;
        if !item.setString_forType(&path, unsafe { NSPasteboardTypeFileURL })
            || !item.setData_forType(&NSData::with_bytes(poster), png)
        {
            return Err("无法添加 GIF 文件地址或预览图".into());
        }
    } else if !item.setData_forType(data, png) {
        return Err("无法复制 PNG".into());
    }
    Ok(item)
}

fn write(board: &NSPasteboard, item: &NSPasteboardItem) -> Result<()> {
    let objects = NSArray::from_slice(&[ProtocolObject::<dyn NSPasteboardWriting>::from_ref(item)]);
    board.clearContents();
    if board.writeObjects(&objects) {
        Ok(())
    } else {
        Err("无法写入剪贴板".into())
    }
}

fn write_text(board: &NSPasteboard, text: &str) -> Result<String> {
    if text.trim().is_empty() {
        return Err("没有可复制的文字".into());
    }
    let data = NSPasteboardItem::new();
    if !data.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString }) {
        return Err("无法准备文字剪贴板".into());
    }
    write(board, &data)?;
    Ok("已复制文字".into())
}

pub fn copy_text(text: &str) -> Result<String> {
    write_text(&NSPasteboard::generalPasteboard(), text)
}

pub fn copy_png(bytes: &[u8]) -> Result<String> {
    let image = item(&NSData::with_bytes(bytes), None)?;
    write(&NSPasteboard::generalPasteboard(), &image)?;
    Ok("已复制".into())
}

fn movie_item(url: &NSURL) -> Result<Retained<NSPasteboardItem>> {
    let item = NSPasteboardItem::new();
    let path = url.absoluteString().ok_or("无法读取视频路径")?;
    if !item.setString_forType(&path, unsafe { NSPasteboardTypeFileURL }) {
        return Err("无法复制视频文件".into());
    }
    Ok(item)
}

pub fn after_save(saved: Saved) -> Result<String> {
    let failed = || {
        format!(
            "{}，但未能复制到剪贴板。文件位于 {}",
            saved.message,
            saved.path.display()
        )
    };
    let url = NSURL::fileURLWithPath(&NSString::from_str(&saved.path.to_string_lossy()));
    if saved.path.extension().is_some_and(|ext| ext == "mp4") {
        let movie = movie_item(&url).map_err(|_| failed())?;
        write(&NSPasteboard::generalPasteboard(), &movie).map_err(|_| failed())?;
        return Ok("视频已保存并复制".into());
    }
    // Reuse the committed file. Avoid a second large Vec for scrolls/GIFs.
    let data =
        NSData::dataWithContentsOfURL_options_error(&url, NSDataReadingOptions::MappedIfSafe)
            .map_err(|_| failed())?;
    let image =
        item(&data, saved.poster.as_deref().map(|poster| (&*url, poster))).map_err(|_| failed())?;
    write(&NSPasteboard::generalPasteboard(), &image).map_err(|_| failed())?;
    Ok(format!("{}并复制", saved.message))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn movie_copies_only_the_file_reference() {
        objc2::rc::autoreleasepool(|_| {
            let board = NSPasteboard::pasteboardWithUniqueName();
            let url = NSURL::fileURLWithPath(ns_string!("/tmp/Snaploom 录屏.mp4"));
            let item = movie_item(&url).unwrap();
            write(&board, &item).unwrap();
            assert_eq!(
                board.stringForType(unsafe { NSPasteboardTypeFileURL }),
                url.absoluteString()
            );
            assert!(board.dataForType(unsafe { NSPasteboardTypePNG }).is_none());
            assert!(
                board
                    .dataForType(ns_string!("com.compuserve.gif"))
                    .is_none()
            );
        });
    }

    #[test]
    fn text_roundtrip_and_empty_scan_preserves_clipboard() {
        objc2::rc::autoreleasepool(|_| {
            let board = NSPasteboard::pasteboardWithUniqueName();
            let text = "测试文字\nSnaploom 123";
            write_text(&board, text).unwrap();
            let change = board.changeCount();
            assert!(write_text(&board, "  \n ").is_err());
            assert_eq!(board.changeCount(), change);
            assert_eq!(
                board
                    .stringForType(unsafe { NSPasteboardTypeString })
                    .unwrap()
                    .to_string(),
                text
            );
        })
    }
    #[test]
    fn pasteboard_offers_gif_file_and_png_as_one_item() {
        objc2::rc::autoreleasepool(|_| {
            let board = NSPasteboard::pasteboardWithUniqueName();
            let url = NSURL::fileURLWithPath(ns_string!("/tmp/Snaploom Sample.gif"));
            let gif = NSData::with_bytes(b"GIF89a");
            let image = item(&gif, Some((&url, b"poster"))).unwrap();
            write(&board, &image).unwrap();
            assert_eq!(board.pasteboardItems().unwrap().count(), 1);
            assert_eq!(
                *board.dataForType(ns_string!("com.compuserve.gif")).unwrap(),
                *gif
            );
            assert_eq!(
                board
                    .dataForType(unsafe { NSPasteboardTypePNG })
                    .unwrap()
                    .length(),
                6
            );
            assert_eq!(
                board.stringForType(unsafe { NSPasteboardTypeFileURL }),
                url.absoluteString()
            );
            let png = item(&NSData::with_bytes(b"png"), None).unwrap();
            write(&board, &png).unwrap();
            assert_eq!(
                board
                    .dataForType(unsafe { NSPasteboardTypePNG })
                    .unwrap()
                    .length(),
                3
            );
            assert!(
                board
                    .dataForType(ns_string!("com.compuserve.gif"))
                    .is_none()
            );
        });
    }
}
