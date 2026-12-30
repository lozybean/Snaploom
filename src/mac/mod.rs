mod capture;
mod clipboard;
mod hotkey;
mod output;
mod settings;
mod ui;

use capture::Region;
use dispatch2::{DispatchQueue, DispatchTime};
use objc2::{
    AnyThread, MainThreadOnly, define_class, msg_send,
    rc::{Retained, autoreleasepool},
    runtime::ProtocolObject,
    sel,
};
use objc2_app_kit::*;
use objc2_core_graphics::{CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess};
use objc2_foundation::*;
use output::Command;
use snaploom::{Image, Result};
use std::{cell::RefCell, fs, path::PathBuf, sync::mpsc, time::Duration};

#[derive(Default)]
struct State {
    status: Option<Retained<NSStatusItem>>,
    controls: Vec<Retained<NSMenuItem>>,
    overlay: Option<Retained<ui::Panel>>,
    pins: Vec<Retained<ui::Panel>>,
    recording: Option<mpsc::Sender<Command>>,
    busy: bool,
    revision: u64,
}

thread_local! {static STATE:RefCell<State>=RefCell::new(State::default());}

fn main_thread() -> MainThreadMarker {
    MainThreadMarker::new().expect("AppKit main thread")
}

fn message(text: &str) {
    let mtm = main_thread();
    let alert = NSAlert::new(mtm);
    alert.setMessageText(ns_string!("Snaploom"));
    alert.setInformativeText(&NSString::from_str(text));
    alert.addButtonWithTitle(ns_string!("好"));
    alert.runModal();
}

fn status(text: &str) {
    let item = STATE.with_borrow_mut(|state| {
        state.revision += 1;
        state.status.clone()
    });
    if let Some(button) = item.and_then(|item| item.button(main_thread())) {
        if text.is_empty() {
            button.setImagePosition(NSCellImagePosition::ImageOnly);
            button.setTitle(ns_string!(""));
            let icon = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                ns_string!("viewfinder"),
                Some(ns_string!("Snaploom 截图")),
            );
            button.setImage(icon.as_deref());
        } else {
            button.setImage(None);
            button.setImagePosition(NSCellImagePosition::NoImage);
            button.setTitle(&NSString::from_str(text));
        }
    }
}

fn done(result: Result<String>) {
    STATE.with_borrow_mut(|s| {
        s.busy = false;
        s.recording = None;
        for item in &s.controls {
            item.setHidden(true)
        }
    });
    settings::refresh_menu();
    match result {
        Ok(text) => {
            status(&text);
            let revision = STATE.with_borrow(|s| s.revision);
            let _ = DispatchQueue::main().after(
                DispatchTime::try_from(Duration::from_secs(2)).unwrap(),
                move || {
                    if STATE.with_borrow(|s| s.revision) == revision {
                        status("")
                    }
                },
            );
        }
        Err(e) => {
            status("");
            message(&e);
        }
    }
}

fn display() -> Result<(Region, NSRect)> {
    let p = NSEvent::mouseLocation();
    let screen = NSScreen::screens(main_thread())
        .iter()
        .find(|s| ui::inside(s.frame(), p))
        .or_else(|| NSScreen::mainScreen(main_thread()))
        .ok_or("未找到显示器")?;
    let frame = screen.frame();
    let id = screen
        .deviceDescription()
        .objectForKey(ns_string!("NSScreenNumber"))
        .and_then(|v| v.downcast_ref::<NSNumber>().map(|n| n.unsignedIntValue()))
        .ok_or("未找到显示器编号")?;
    Ok((
        Region {
            display: id,
            rect: NSRect::new(NSPoint::new(0., 0.), frame.size),
            scale: screen.backingScaleFactor(),
        },
        frame,
    ))
}

fn begin(mode: isize) {
    if !CGPreflightScreenCaptureAccess() && !CGRequestScreenCaptureAccess() {
        message(
            "请在「系统设置 → 隐私与安全性 → 屏幕与系统音频录制」中允许 Snaploom 录屏，然后退出并重新打开应用。Snaploom 不采集音频。",
        );
        return;
    }
    let (area, frame) = match display() {
        Ok(v) => v,
        Err(e) => return message(&e),
    };
    STATE.with_borrow_mut(|s| s.busy = true);
    // Keep the status icon unchanged until after the freeze frame.
    std::thread::spawn(move || {
        let image = autoreleasepool(|_| capture::still(area));
        DispatchQueue::main().exec_async(move || {
            match image.and_then(|i| ui::select(i, area, frame, mode)) {
                Ok(panel) => STATE.with_borrow_mut(|s| s.overlay = Some(panel)),
                Err(e) => done(Err(e)),
            }
        })
    });
}

fn dismiss() {
    let overlay = STATE.with_borrow_mut(|s| s.overlay.take());
    if let Some(overlay) = overlay {
        overlay.orderOut(None);
    }
}

fn cancel() {
    dismiss();
    STATE.with_borrow_mut(|s| s.busy = false);
    status("");
}

fn output_directory() -> Result<PathBuf> {
    let home = std::env::var_os("HOME").ok_or("找不到用户主目录")?;
    let dir = PathBuf::from(home).join("Pictures/Snaploom");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn export(image: Image, frame: NSRect, kind: ui::Tool) {
    dismiss();
    if matches!(kind, ui::Tool::Pin | ui::Tool::Float) {
        match ui::bitmap(&image) {
            Ok(bitmap) => {
                let pinned = kind == ui::Tool::Pin;
                ui::pin(bitmap, frame, pinned);
                done(Ok(if pinned { "已固定" } else { "已贴图" }.into()))
            }
            Err(e) => done(Err(e)),
        }
        return;
    }
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = image.png(&mut bytes).and_then(|_| {
            if kind == ui::Tool::Save {
                output::save(&bytes).map(Some)
            } else {
                Ok(None)
            }
        });
        DispatchQueue::main().exec_async(move || {
            done(result.and_then(|saved| match saved {
                Some(file) => clipboard::after_save(file),
                None => clipboard::copy_png(&bytes),
            }));
        })
    });
}

fn record(area: Region, frame: NSRect, gif: bool) {
    dismiss();
    let panel = ui::indicator(frame, gif);
    let (tx, rx) = mpsc::channel();
    STATE.with_borrow_mut(|s| {
        s.overlay = Some(panel);
        s.recording = Some(tx);
        for item in &s.controls {
            item.setHidden(false)
        }
    });
    settings::refresh_menu();
    status("准备中");
    std::thread::spawn(move || {
        let result = autoreleasepool(|_| {
            output::record(area, gif, rx, |text| {
                DispatchQueue::main().exec_async(move || status(&text));
            })
        });
        DispatchQueue::main().exec_async(move || {
            dismiss();
            done(result.and_then(|saved| match saved {
                Some(file) => clipboard::after_save(file),
                None => Ok("已取消".into()),
            }));
        })
    });
}

fn action(id: isize) {
    if (1..=4).contains(&id) && settings::intercept(id) {
        return;
    }
    let recording = STATE.with_borrow(|s| s.recording.clone());
    if let Some(tx) = recording {
        if matches!(id, 1..=3 | 5 | 6) {
            let _ = tx.send(if id == 6 {
                Command::Cancel
            } else {
                Command::Finish
            });
        } else if id == 9 {
            message("请先结束或取消录制。")
        }
        return;
    }
    if id == 9 {
        if STATE.with_borrow(|s| s.busy && s.overlay.is_none()) {
            return;
        }
        NSApplication::sharedApplication(main_thread()).terminate(None);
        return;
    }
    if STATE.with_borrow(|s| s.busy) {
        if STATE.with_borrow(|s| s.overlay.is_some()) {
            cancel()
        }
        return;
    }
    match id {
        1..=3 => begin(id),
        4 => {
            let Some(image) =
                NSImage::initWithPasteboard(NSImage::alloc(), &NSPasteboard::generalPasteboard())
            else {
                return message("剪贴板里没有可用的图片。");
            };
            let Ok((_, screen)) = display() else { return };
            let size = image.size();
            if size.width < 1. || size.height < 1. {
                return;
            }
            let scale = (screen.size.width * 0.65 / size.width)
                .min(screen.size.height * 0.65 / size.height)
                .min(1.);
            let (w, h) = (size.width * scale, size.height * scale);
            ui::pin(
                image,
                ui::rect(
                    screen.origin.x + (screen.size.width - w) * 0.5,
                    screen.origin.y + (screen.size.height - h) * 0.5,
                    w,
                    h,
                ),
                false,
            )
        }
        7 => {
            let pins = STATE.with_borrow_mut(|s| std::mem::take(&mut s.pins));
            for panel in pins {
                panel.orderOut(None)
            }
        }
        8 => match output_directory() {
            Ok(path) => {
                NSWorkspace::sharedWorkspace().openURL(&NSURL::fileURLWithPath(
                    &NSString::from_str(&path.to_string_lossy()),
                ));
            }
            Err(e) => message(&e),
        },
        11 => settings::show(),
        10 => message(
            "拖动蓝色圆点调整选区。悬停图标可查看快捷键。M 打马赛克，T 输入文字，⌘Z 撤销，⇧⌘Z 重做。回车复制，S 保存并复制，Esc 取消。\n\nF 固定，P 普通贴图。两种贴图均可拖动，双击或右键关闭。点击右上角大头针或按住 ⌥ 单击切换固定。普通贴图可滚轮缩放，⌥ 滚轮调整透明度。\n\n长图框选后向下滚动，菜单栏会显示已拼接的高度。长图或 GIF 再次按截图快捷键即可保存并复制。\n\n可在设置里修改全局快捷键或隐藏菜单栏图标。重新打开应用即可进入设置。",
        ),
        _ => {}
    }
}

define_class!(
    #[unsafe(super=NSObject)]
    #[thread_kind=MainThreadOnly]
    #[name="SnaploomDelegate"]
    struct Delegate;
    unsafe impl NSObjectProtocol for Delegate {}
    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn launched(&self,_:&NSNotification){
            let mtm=main_thread();
            let menu=NSMenu::new(mtm);
            for (id,name) in [
                (5,"结束并保存"),(6,"取消录制"),(1,"区域截图"),(2,"滚动长截图"),
                (3,"录制 GIF"),(0,""),(4,"贴出剪贴板"),(7,"关闭所有贴图"),
                (0,""),(11,"设置…"),(8,"打开截图文件夹"),(10,"使用说明"),(9,"退出 Snaploom")
            ] {
                if id==0 {menu.addItem(&NSMenuItem::separatorItem(mtm));continue}
                let item=unsafe {NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(mtm),&NSString::from_str(name),Some(sel!(choose:)),ns_string!(""))};
                item.setTag(id);
                unsafe {item.setTarget(Some(self))};
                if matches!(id,5|6){
                    item.setHidden(true);
                    STATE.with_borrow_mut(|s|s.controls.push(item.clone()));
                }
                menu.addItem(&item);
            }
            let item=NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
            item.setMenu(Some(&menu));
            STATE.with_borrow_mut(|s|s.status=Some(item));
            status("");
            settings::refresh_menu();
            let failed=hotkey::install();
            if !failed.is_empty(){
                settings::show();
                message(&format!("以下快捷键无法注册，可在设置中更换。\n{}",failed.join("、")));
            } else if settings::hidden() {
                settings::show();
            }
        }
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopen(&self,_:&NSApplication,_:bool)->bool{
            if !STATE.with_borrow(|s|s.busy){settings::show()}
            true
        }
    }
    impl Delegate {
        #[unsafe(method(choose:))]
        fn choose(&self,item:&NSMenuItem){
            let id=item.tag();
            // Close the menu before capturing the desktop.
            let _=DispatchQueue::main().after(DispatchTime::try_from(Duration::from_millis(160)).unwrap(),move||action(id));
        }
    }
);

pub fn run() {
    let mtm = main_thread();
    let app = NSApplication::sharedApplication(mtm);
    let delegate: Retained<Delegate> = unsafe { msg_send![Delegate::alloc(mtm), init] };
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    app.run();
}
