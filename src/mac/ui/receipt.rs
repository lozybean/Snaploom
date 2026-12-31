//! Shared save panel and short-lived, non-activating result notices.
use super::*;
use crate::mac::{message, output};
use dispatch2::{DispatchQueue, DispatchTime};
use objc2_uniform_type_identifiers::{UTTypeGIF, UTTypeMPEG4Movie, UTTypePNG};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, UNIX_EPOCH},
};

const WIDTH: f64 = 410.;
const SAVE_X: f64 = WIDTH - 129.;

#[derive(Clone)]
struct Receipt {
    file: PathBuf,
    status: String,
    anchor: NSRect,
}

pub(in crate::mac) fn finished(file: PathBuf, status: String, anchor: NSRect, save_as: bool) {
    let receipt = Receipt {
        file,
        status,
        anchor,
    };
    if save_as {
        receipt.save_as()
    } else {
        receipt.show()
    }
}

pub(in crate::mac) fn hide() {
    if let Some((_, panel)) = STATE.with_borrow_mut(|s| s.receipt.take()) {
        panel.orderOut(None)
    }
}

fn show_for(panel: Retained<Panel>, duration: Duration) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    hide();
    panel.orderFrontRegardless();
    STATE.with_borrow_mut(|s| s.receipt = Some((id, panel)));
    let _ = DispatchQueue::main().after(DispatchTime::try_from(duration).unwrap(), move || {
        if STATE.with_borrow(|s| s.receipt.as_ref().is_some_and(|r| r.0 == id)) {
            hide();
        }
    });
}

pub(in crate::mac) fn notice(screen: NSRect, label: &'static str) {
    let frame = rect(screen.mid().x - 88., screen.origin.y + 96., 176., 38.);
    let panel = Panel::make(frame, NSPopUpMenuWindowLevel);
    panel.setIgnoresMouseEvents(true);
    panel.setHasShadow(true);
    let view = TextNotice::alloc(main_thread()).set_ivars(label);
    let view: Retained<TextNotice> =
        unsafe { msg_send![super(view),initWithFrame:rect(0.,0.,176.,38.)] };
    panel.setContentView(Some(&view));
    show_for(panel, Duration::from_millis(1300));
}

define_class!(
    #[unsafe(super=NSView)]
    #[thread_kind=MainThreadOnly]
    #[name="SnaploomTextNotice"]
    #[ivars=&'static str]
    struct TextNotice;
    impl TextNotice {
        #[unsafe(method(drawRect:))]
        fn draw(&self,_:NSRect){
            pill(self.bounds(),9., &color(0.1,0.12,0.17,0.95));
            toolbar::icon(Tool::Copy,rect(6.,3.,30.,32.),&color(0.31,0.90,0.57,1.));
            text(self.ivars(),rect(33.,0.,134.,38.),&NSColor::whiteColor());
        }
    }
);

impl Receipt {
    fn show(self) {
        let a = self.anchor;
        let left = NSScreen::screens(main_thread())
            .iter()
            .find(|s| inside(s.frame(), a.mid()))
            .map_or(a.origin.x, |s| s.visibleFrame().origin.x + 8.);
        let frame = rect((a.max().x - WIDTH).max(left), a.origin.y, WIDTH, 40.);
        let panel = Panel::make(frame, NSPopUpMenuWindowLevel);
        panel.setHasShadow(true);
        let v = Actions::alloc(main_thread()).set_ivars(self);
        let view: Retained<Actions> =
            unsafe { msg_send![super(v),initWithFrame:rect(0.,0.,WIDTH,40.)] };
        panel.setContentView(Some(&view));
        show_for(panel, Duration::from_secs(12));
    }

    fn save_as(self) {
        STATE.with_borrow_mut(|s| s.busy = true);
        let Some(target) = destination(&self.file) else {
            STATE.with_borrow_mut(|s| s.busy = false);
            return self.show();
        };
        std::thread::spawn(move || {
            let result = output::save_copy(&self.file, &target);
            DispatchQueue::main().exec_async(move || {
                STATE.with_borrow_mut(|s| s.busy = false);
                match result {
                    Ok(()) => Receipt {
                        file: target,
                        status: "已另存".into(),
                        ..self
                    }
                    .show(),
                    Err(err) => {
                        message(&format!(
                            "另存失败，原文件位于 {}。\n{err}",
                            self.file.display()
                        ));
                        self.show()
                    }
                }
            })
        });
    }
}

pub(in crate::mac) fn screenshot_destination() -> Option<PathBuf> {
    let stamp = UNIX_EPOCH.elapsed().unwrap_or_default().as_millis();
    destination(Path::new(&format!("Snaploom-{stamp}.png")))
}

fn destination(suggested: &Path) -> Option<PathBuf> {
    let mtm = main_thread();
    NSApplication::sharedApplication(mtm).activate();
    let panel = NSSavePanel::savePanel(mtm);
    let kind = match suggested
        .extension()?
        .to_str()?
        .to_ascii_lowercase()
        .as_str()
    {
        "gif" => unsafe { UTTypeGIF },
        "png" => unsafe { UTTypePNG },
        "mp4" => unsafe { UTTypeMPEG4Movie },
        _ => return None,
    };
    panel.setAllowedContentTypes(&NSArray::from_slice(&[kind]));
    panel.setAllowsOtherFileTypes(false);
    panel.setCanCreateDirectories(true);
    panel.setExtensionHidden(false);
    panel.setNameFieldStringValue(&NSString::from_str(
        &suggested.file_name()?.to_string_lossy(),
    ));
    let downloads = NSFileManager::defaultManager()
        .URLsForDirectory_inDomains(
            NSSearchPathDirectory::DownloadsDirectory,
            NSSearchPathDomainMask::UserDomainMask,
        )
        .firstObject();
    panel.setDirectoryURL(downloads.as_deref());
    if panel.runModal() != NSModalResponseOK {
        return None;
    }
    panel.URL()?.to_file_path()
}

pub(super) fn save_button(x: f64) {
    let blue = toolbar::blue();
    pill(rect(x, 5., 90., 30.), 6., &color(0.91, 0.94, 1., 1.));
    toolbar::icon(Tool::Save, rect(x + 3., 4., 28., 32.), &blue);
    text("另存为…", rect(x + 29., 0., 57., 40.), &blue);
}

define_class!(
    #[unsafe(super=NSView)]
    #[thread_kind=MainThreadOnly]
    #[name="SnaploomReceiptActions"]
    #[ivars=Receipt]
    struct Actions;
    impl Actions {
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts(&self,_:*mut NSEvent)->bool{true}
        #[unsafe(method(drawRect:))]
        fn draw(&self,_:NSRect){
            let ink=color(0.12,0.15,0.20,1.);
            pill(self.bounds(),9.,&NSColor::whiteColor());
            toolbar::icon(Tool::Copy,rect(4.,4.,26.,32.),&toolbar::ink(2,1.));
            text(&self.ivars().status,rect(27.,0.,146.,40.),&ink);
            text("在访达中显示",rect(177.,0.,102.,40.),&toolbar::blue());
            save_button(SAVE_X);
            toolbar::icon(Tool::Cancel,rect(WIDTH-38.,4.,38.,32.),&ink);
        }
        #[unsafe(method(mouseDown:))]
        fn down(&self,e:&NSEvent){
            let x=e.locationInWindow().x;
            if x<177. { return }
            let _keep_alive = self.window();
            let receipt = self.ivars().clone();
            hide();
            if x<SAVE_X {
                if let Some(url) = NSURL::from_file_path(&receipt.file) {
                    NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&NSArray::from_slice(&[&*url]));
                }
            } else if x < WIDTH-38. {
                receipt.save_as()
            }
        }
    }
);
