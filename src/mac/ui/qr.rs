use super::*;
use snaploom::qr;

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

pub(super) fn present(results: &[String]) -> Result<String> {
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
            return crate::mac::clipboard::copy_text(raw);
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
