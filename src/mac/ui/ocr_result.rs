//! One non-modal native editor per result. Retain the recognized text only,
//! never the screenshot, and release the editor (including undo) on close.
use super::*;
use crate::mac::clipboard;
use NSAutoresizingMaskOptions as Mask;
use objc2::{runtime::ProtocolObject, sel};

const HINT: &str = "⌘C 复制所选文字    ⌘↩ 复制全部";

thread_local! {
    static WINDOWS: RefCell<Vec<Retained<ResultWindow>>> = const { RefCell::new(Vec::new()) };
}

struct Controls {
    text: Retained<NSTextView>,
    hint: Retained<NSTextField>,
    showing_error: Cell<bool>,
}

define_class!(
    #[unsafe(super=NSWindow)]
    #[thread_kind=MainThreadOnly]
    #[name="SnaploomOCRResult"]
    #[ivars=Controls]
    struct ResultWindow;

    unsafe impl NSObjectProtocol for ResultWindow {}
    unsafe impl NSTextDelegate for ResultWindow {
        #[unsafe(method(textDidChange:))]
        fn edited(&self, _: &NSNotification) {
            if self.ivars().showing_error.replace(false) {
                self.ivars().hint.setStringValue(&NSString::from_str(HINT));
            }
        }
    }
    unsafe impl NSTextViewDelegate for ResultWindow {}

    impl ResultWindow {
        #[unsafe(method(copyEverything:))]
        fn copy_all(&self, _: &NSButton) {
            self.copy_result()
        }

        #[unsafe(method(dismissResult:))]
        fn dismiss_result(&self, _: &NSButton) {
            self.close()
        }

        #[unsafe(method(close))]
        fn close_window(&self) {
            unsafe { let _: () = msg_send![super(self), close]; }
            WINDOWS.with_borrow_mut(|windows| {
                if let Some(i) = windows.iter().position(|w| std::ptr::eq(&**w, self)) {
                    // Keep the target alive until AppKit finishes dispatching this action.
                    let _ = Retained::autorelease_ptr(windows.swap_remove(i));
                }
            });
        }

        #[unsafe(method(sendEvent:))]
        fn send(&self, event: &NSEvent) {
            if event.r#type() == NSEventType::KeyDown && self.shortcut(event) {
                return;
            }
            unsafe { let _: () = msg_send![super(self), sendEvent:event]; }
        }
    }
);

impl ResultWindow {
    fn copy_result(&self) {
        let controls = self.ivars();
        let value = controls.text.string().to_string();
        match clipboard::copy_text(&value) {
            Ok(_) => {
                let screen = self.screen().map(|s| s.frame());
                self.close();
                if let Some(frame) = screen {
                    receipt::notice(frame, "文字已复制到剪贴板");
                }
            }
            Err(error) => {
                controls.showing_error.set(true);
                controls.hint.setStringValue(&NSString::from_str(&error));
                self.makeFirstResponder(Some(&controls.text));
            }
        }
    }

    // As a menu bar app we have no Edit menu to dispatch these commands.
    // Leave composition (including Escape and Return) to the input method.
    fn shortcut(&self, event: &NSEvent) -> bool {
        let text = &self.ivars().text;
        if text.hasMarkedText() {
            return false;
        }
        let flags = event.modifierFlags()
            & (NSEventModifierFlags::Command
                | NSEventModifierFlags::Shift
                | NSEventModifierFlags::Control
                | NSEventModifierFlags::Option);
        let cmd = NSEventModifierFlags::Command;
        if flags.is_empty() && event.keyCode() == 53 {
            self.close();
            return true;
        }
        if flags != cmd && flags != (cmd | NSEventModifierFlags::Shift) {
            return false;
        }
        if flags == cmd && matches!(event.keyCode(), 36 | 76) {
            self.copy_result();
            return true;
        }
        let Some(key) = event.charactersIgnoringModifiers() else {
            return false;
        };
        match key.to_string().to_ascii_lowercase().as_str() {
            "z" => {
                if let Some(manager) = text.undoManager() {
                    if flags == cmd {
                        manager.undo()
                    } else {
                        manager.redo()
                    }
                }
            }
            _ if flags != cmd => return false,
            "a" => unsafe { text.selectAll(None) },
            "x" => unsafe { text.cut(None) },
            "c" => {
                if text.selectedRange().length != 0 {
                    unsafe { text.copy(None) }
                }
            }
            "v" => unsafe { text.pasteAsPlainText(None) },
            "w" => self.close(),
            _ => return false,
        }
        true
    }
}

pub(super) fn show(value: &str, screen: NSRect) -> Result<String> {
    let mtm = main_thread();
    let visible = NSScreen::screens(mtm)
        .iter()
        .find(|s| inside(s.frame(), screen.mid()))
        .map_or(screen, |s| s.visibleFrame());
    let width = 560_f64.min(visible.size.width - 24.);
    let height = (164. + 21. * value.lines().take(12).count() as f64)
        .clamp(224., 416.)
        .min(visible.size.height - 64.);
    let frame = rect(
        (visible.mid().x - width / 2.).round(),
        (visible.mid().y - height / 2.).round(),
        width,
        height,
    );
    let scroll = NSTextView::scrollablePlainDocumentContentTextView(mtm);
    scroll.setFrame(rect(16., 58., width - 32., height - 74.));
    scroll.setAutoresizingMask(Mask::ViewWidthSizable | Mask::ViewHeightSizable);
    scroll.setBorderType(NSBorderType::BezelBorder);
    scroll.setHasVerticalScroller(true);
    scroll.setAutohidesScrollers(true);
    scroll.setHasHorizontalScroller(false);
    let text = scroll
        .documentView()
        .and_then(|v| v.downcast::<NSTextView>().ok())
        .ok_or("无法创建文字编辑框")?;
    text.setEditable(true);
    text.setSelectable(true);
    text.setRichText(false);
    text.setAllowsUndo(true);
    text.setAutomaticQuoteSubstitutionEnabled(false);
    text.setAutomaticDashSubstitutionEnabled(false);
    text.setAutomaticTextReplacementEnabled(false);
    text.setAutomaticSpellingCorrectionEnabled(false);
    text.setTextContainerInset(NSSize::new(8., 10.));
    text.setFont(Some(&NSFont::systemFontOfSize(15.)));
    text.setString(&NSString::from_str(value));
    text.setSelectedRange(NSRange::new(0, 0));

    let hint = NSTextField::labelWithString(&NSString::from_str(HINT), mtm);
    hint.setFont(Some(&NSFont::systemFontOfSize(12.)));
    hint.setTextColor(Some(&NSColor::secondaryLabelColor()));
    hint.setFrame(rect(18., 17., width - 236., 20.));
    hint.setAutoresizingMask(Mask::ViewWidthSizable | Mask::ViewMaxYMargin);
    let controls = Controls {
        text: text.clone(),
        hint: hint.clone(),
        showing_error: Cell::new(false),
    };
    let this = ResultWindow::alloc(mtm).set_ivars(controls);
    let style =
        NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Resizable;
    let window: Retained<ResultWindow> = unsafe {
        msg_send![super(this),initWithContentRect:frame,styleMask:style,backing:NSBackingStoreType::Buffered,defer:false]
    };
    unsafe { window.setReleasedWhenClosed(false) };
    window.setRestorable(false);
    text.setDelegate(Some(ProtocolObject::from_ref(&*window)));
    window.setTitle(ns_string!("文字识别结果"));
    window.setContentMinSize(NSSize::new(width.min(456.), height.min(182.)));
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::MoveToActiveSpace
            | NSWindowCollectionBehavior::FullScreenAuxiliary,
    );
    let content = window.contentView().ok_or("无法显示文字识别结果")?;
    content.addSubview(&scroll);
    content.addSubview(&hint);
    let button = |name: &NSString, action, x, w| {
        let button = unsafe {
            NSButton::buttonWithTitle_target_action(name, Some(&window), Some(action), mtm)
        };
        button.setFrame(rect(x, 11., w, 32.));
        button.setAutoresizingMask(Mask::ViewMinXMargin | Mask::ViewMaxYMargin);
        content.addSubview(&button);
        button
    };
    button(ns_string!("关闭"), sel!(dismissResult:), width - 208., 82.);
    let copy = button(
        ns_string!("复制全部"),
        sel!(copyEverything:),
        width - 122.,
        110.,
    );
    copy.setBezelColor(Some(&NSColor::controlAccentColor()));
    window.setInitialFirstResponder(Some(&text));
    NSApplication::sharedApplication(mtm).activate();
    window.makeKeyAndOrderFront(None);
    window.makeFirstResponder(Some(&text));
    text.scrollRangeToVisible(NSRange::new(0, 0));
    WINDOWS.with_borrow_mut(|windows| windows.push(window));
    Ok("已显示识别结果".into())
}
