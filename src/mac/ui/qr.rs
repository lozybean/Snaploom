use super::*;
use crate::mac::{dismiss, done};
use dispatch2::DispatchQueue;
use snaploom::qr;
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) fn start(selection: &mut Selection, image: Arc<Image>, region: [usize; 4]) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    selection.scanning = Some(id);
    selection.notice = Some("正在识别二维码…");
    std::thread::spawn(move || {
        let results = qr::scan_region(&image, region);
        drop(image);
        DispatchQueue::main().exec_async(move || {
            let panel = STATE.with_borrow(|s| s.overlay.clone());
            let Some(view) = panel.and_then(|p| p.contentView()) else {
                return;
            };
            let Some(canvas) = view.downcast_ref::<Canvas>() else {
                return;
            };
            {
                let mut selection = canvas.ivars().borrow_mut();
                if selection.scanning != Some(id) {
                    return;
                }
                selection.scanning = None;
                if results.is_empty() {
                    selection.notice = Some("未识别到二维码，请框选完整二维码后重试");
                    canvas.setNeedsDisplay(true);
                    return;
                }
            }
            drop(view);
            dismiss();
            done(present(&results));
        });
    });
}

fn webpage(text: &str) -> Option<(Retained<NSURL>, String)> {
    let address = qr::web_address(text)?;
    let url = NSURL::URLWithString(&NSString::from_str(&address))?;
    let host = url.host()?.to_string();
    if host.is_empty()
        || url.user().is_some()
        || url.password().is_some()
        || !matches!(url.scheme()?.to_string().as_str(), "https" | "http")
    {
        return None;
    }
    Some((url, host))
}

fn present(results: &[String]) -> Result<String> {
    let mtm = main_thread();
    NSApplication::sharedApplication(mtm).activate();
    let mut index = 0;
    loop {
        let raw = &results[index];
        let webpage = webpage(raw);
        let alert = NSAlert::new(mtm);
        let title = match results.len() {
            1 => "二维码识别结果".to_owned(),
            count => format!("二维码识别结果  {}/{count}", index + 1),
        };
        alert.setMessageText(&NSString::from_str(&title));
        if let Some((_, host)) = &webpage {
            alert.setInformativeText(&NSString::from_str(&format!("网页域名　{host}")));
        }
        let text = NSString::from_str(raw);
        let height = if raw.len() < 96 { 60. } else { 124. };
        let scroll =
            NSScrollView::initWithFrame(NSScrollView::alloc(mtm), rect(0., 0., 358., height));
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setDrawsBackground(false);
        let content = NSTextView::initWithFrame(NSTextView::alloc(mtm), rect(0., 0., 336., height));
        content.setEditable(false);
        content.setSelectable(true);
        content.setDrawsBackground(false);
        content.setHorizontallyResizable(false);
        content.setVerticallyResizable(true);
        content.setMaxSize(NSSize::new(336., 100_000.));
        content.setFont(Some(&NSFont::systemFontOfSize(14.)));
        content.setString(&text);
        scroll.setDocumentView(Some(&content));
        alert.setAccessoryView(Some(&scroll));
        // Return copies by default. Opening a web page requires its own click.
        alert.addButtonWithTitle(ns_string!("复制"));
        if webpage.is_some() {
            alert.addButtonWithTitle(ns_string!("用浏览器打开"));
        }
        if results.len() > 1 {
            alert.addButtonWithTitle(ns_string!("下一个"));
        }
        alert
            .addButtonWithTitle(ns_string!("关闭"))
            .setKeyEquivalent(ns_string!("\u{1b}"));
        let answer = alert.runModal() - NSAlertFirstButtonReturn;
        if answer == 0 {
            let board = NSPasteboard::generalPasteboard();
            board.clearContents();
            return if board.setString_forType(&text, unsafe { NSPasteboardTypeString }) {
                Ok("已复制".into())
            } else {
                Err("未能复制识别结果".into())
            };
        }
        if answer == 1
            && let Some((url, _)) = &webpage
        {
            return if NSWorkspace::sharedWorkspace().openURL(url) {
                Ok("已打开网页".into())
            } else {
                Err("浏览器无法打开此网页".into())
            };
        }
        if results.len() > 1 && answer == 1 + isize::from(webpage.is_some()) {
            index = (index + 1) % results.len();
            continue;
        }
        return Ok("已关闭".into());
    }
}
