mod capture;
mod clipboard;
mod frame_queue;
mod hotkey;
mod login;
mod output;
mod scroll_target;
mod settings;
mod ui;
mod video;
mod windows;

use capture::Region;
use dispatch2::{DispatchQueue, DispatchTime, MainThreadBound};
use objc2::{
    MainThreadOnly, define_class, msg_send,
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
    live: Option<std::rc::Rc<ui::LiveUI>>,
    overlay: Option<Retained<ui::Panel>>,
    receipt: Option<(u64, Retained<ui::Panel>)>,
    pins: Vec<Retained<ui::Panel>>,
    recording: Option<mpsc::Sender<Command>>,
    busy: bool,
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

fn done(result: Result<String>) {
    let live = STATE.with_borrow_mut(|s| {
        s.busy = false;
        s.recording = None;
        s.live.take()
    });
    if let Some(live) = live {
        live.close()
    }
    if let Err(e) = result {
        message(&e)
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

fn begin() {
    ui::receipt::hide();
    if !CGPreflightScreenCaptureAccess() && !CGRequestScreenCaptureAccess() {
        message(
            "请在「系统设置 → 隐私与安全性 → 屏幕与系统音频录制」中允许 Snaploom 录屏，然后退出并重新打开应用。仅在 MP4 录屏时按所选设置采集声音。",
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
            match image.and_then(|(i, picker)| ui::select(i, area, frame, picker)) {
                Ok(panel) => STATE.with_borrow_mut(|s| s.overlay = Some(panel)),
                Err(e) => done(Err(e)),
            }
        })
    });
}

fn dismiss() -> Option<Retained<ui::Panel>> {
    let overlay = STATE.with_borrow_mut(|s| s.overlay.take())?;
    NSCursor::arrowCursor().set();
    overlay.orderOut(None);
    Some(overlay)
}

fn cancel() {
    dismiss();
    STATE.with_borrow_mut(|s| s.busy = false);
}

fn output_directory() -> Result<PathBuf> {
    let home = std::env::var_os("HOME").ok_or("找不到用户主目录")?;
    let dir = PathBuf::from(home).join("Pictures/Snaploom");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn save_screenshot(image: Image, panel: Retained<ui::Panel>) {
    // Keep the original selection and undo history out of the way of the
    // save panel. While busy with no active overlay, hotkeys are ignored.
    let screen = panel.frame();
    let panel = MainThreadBound::new(panel, main_thread());
    let restore = move || {
        let panel = panel.into_inner(main_thread());
        panel.makeKeyAndOrderFront(None);
        panel.orderFrontRegardless();
        STATE.with_borrow_mut(|s| s.overlay = Some(panel));
    };
    // Leave the canvas event handler before AppKit enters its modal run loop.
    DispatchQueue::main().exec_async(move || {
        let Some(target) = ui::receipt::screenshot_destination() else {
            return restore();
        };
        std::thread::spawn(move || {
            let result = output::save_png(&image, &target);
            DispatchQueue::main().exec_async(move || match result {
                Ok(()) => {
                    done(Ok("已保存".into()));
                    ui::receipt::notice(screen, "截图已保存");
                }
                Err(error) => {
                    message(&format!("无法保存截图到 {}。\n{error}", target.display()));
                    restore();
                }
            });
        });
    });
}

fn export(image: Image, frame: NSRect, kind: ui::Tool) {
    let Some(panel) = dismiss() else { return };
    match kind {
        ui::Tool::Save => save_screenshot(image, panel),
        ui::Tool::Pin => match ui::bitmap(image) {
            Ok(bitmap) => {
                ui::pin(bitmap, frame);
                done(Ok("已固定".into()))
            }
            Err(e) => done(Err(e)),
        },
        ui::Tool::Copy => {
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                let result = image.png(&mut bytes);
                DispatchQueue::main().exec_async(move || {
                    done(result.and_then(|_| clipboard::copy_png(&bytes)));
                })
            });
        }
        _ => unreachable!("invalid screenshot action"),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Recording {
    Scroll,
    Gif,
    Video(video::Options),
}

fn record(area: Region, frame: NSRect, mode: Recording) {
    dismiss();
    let panel = ui::indicator(frame, mode != Recording::Scroll);
    let live = ui::LiveUI::new(frame, area, mode);
    let (tx, rx) = mpsc::channel();
    STATE.with_borrow_mut(|s| {
        s.overlay = Some(panel);
        s.live = Some(live.clone());
        s.recording = Some(tx);
    });
    live.show();
    std::thread::spawn(move || {
        // Coalesce thumbnail updates if AppKit is busy (e.g. a permission dialog).
        // There is at most one pending frame on either side of the stitcher.
        let latest = std::sync::Arc::new(std::sync::Mutex::new(None));
        let result = autoreleasepool(|_| {
            let report = |update| {
                if latest.lock().unwrap().replace(update).is_some() {
                    return;
                }
                let next = latest.clone();
                DispatchQueue::main().exec_async(move || {
                    let update = next.lock().unwrap().take();
                    if let Some(update) = update
                        && let Some(ui) = STATE.with_borrow(|s| s.live.clone())
                    {
                        ui.update(update)
                    }
                });
            };
            match mode {
                Recording::Video(options) => video::record(area, options, rx, report),
                _ => output::record(area, mode == Recording::Gif, rx, report),
            }
        });
        DispatchQueue::main().exec_async(move || {
            dismiss();
            let live = STATE.with_borrow(|s| s.live.clone());
            match (result, live) {
                (Ok(Some(file)), Some(ui)) => {
                    let path = file.path.clone();
                    let message = file.message;
                    let anchor = ui.bar_frame();
                    let save_as = ui.save_as.get();
                    drop(ui);
                    let copied = clipboard::after_save(file);
                    let status = copied
                        .as_ref()
                        .map(String::as_str)
                        .unwrap_or(message)
                        .to_owned();
                    done(copied);
                    ui::receipt::finished(path, status, anchor, save_as);
                }
                (Err(error), _) => done(Err(error)),
                _ => done(Ok("已取消".into())),
            }
        })
    });
}

fn action(id: isize) {
    if id == 1 && settings::intercept() {
        return;
    }
    let active = STATE.with_borrow(|s| s.recording.clone().zip(s.live.clone()));
    if let Some((tx, live)) = active {
        match id {
            5 | 6 => {
                live.stop();
                let _ = tx.send(if id == 6 {
                    Command::Cancel
                } else {
                    Command::Finish
                });
            }
            9 => message("请先结束或取消录制。"),
            _ => {}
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
        1 => begin(),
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
            "唤起截图后，单击选中蓝框预览的窗口，或直接拖动自由框选。选区内部显示手形时可拖动移动，拖动任意一条边或四角可缩放。点标注工具可展开参数。拖动工具栏左侧的六个点可移动工具栏。双击选区或点绿色对勾复制。点下载按钮或按 ⌘S 选择文件名和位置，另存为 PNG，保留剪贴板内容。取消另存可继续编辑。Esc 取消截图。\n\n高亮可突出多个区域。水印输入文字后回车确认。点击下载按钮左边的大头针固定截图。贴图可拖动，滚轮缩放，按住 ⌥ 滚动调整透明度，双击关闭。\n\n点击文字扫描图标后可编辑识别结果。选中文字按 ⌘C 复制，或点「复制全部」。点旁边的二维码可复制扫码结果或打开网页。\n\n长图支持手动滚动和自动滚动。首次自动滚动需允许辅助功能，仅部分应用提供可操作的滚动条。长图和 GIF 点击「完成」保存并复制。\n\n录屏请点 GIF 右侧的摄像机，选分辨率、帧率、系统声音、麦克风和鼠标后点「开始录制」。可暂停和继续。点「完成」保存并复制 MP4 文件，或点「另存为…」选择文件名和目录。系统声音可能包含选区外应用的声音。\n\n设置中可开启登录时自动启动。隐藏菜单栏图标后，重新打开应用即可进入设置。",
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
                (1,"截图"),
                (0,""),(11,"设置…"),(8,"打开截图文件夹"),(10,"使用说明"),(9,"退出 Snaploom")
            ] {
                if id==0 {menu.addItem(&NSMenuItem::separatorItem(mtm));continue}
                let item=unsafe {NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(mtm),&NSString::from_str(name),Some(sel!(choose:)),ns_string!(""))};
                item.setTag(id);
                unsafe {item.setTarget(Some(self))};
                menu.addItem(&item);
            }
            let item=NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
            item.setMenu(Some(&menu));
            if let Some(button)=item.button(mtm){
                let icon = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                    ns_string!("viewfinder"), Some(ns_string!("Snaploom 截图")));
                button.setImagePosition(NSCellImagePosition::ImageOnly);
                button.setImage(icon.as_deref());
            }
            STATE.with_borrow_mut(|s|s.status=Some(item));
            settings::refresh_menu();
            if let Err(e)=hotkey::install(){
                settings::show();
                message(&e);
            } else if settings::hidden() && !login::launched_at_login() {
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
