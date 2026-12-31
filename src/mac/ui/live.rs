//! Recording controls and click-through preview are separate from the screen
//! stream. ScreenCaptureKit excludes our process, even for edge-to-edge crops.
use super::*;
use crate::mac::scroll_target;
use crate::mac::{
    action,
    output::{Command, Report},
};
use dispatch2::{DispatchQueue, DispatchTime};
use objc2_core_graphics::CGDisplayBounds;
use snaploom::auto_scroll::{AutoScroll, Step};
use std::{
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

fn current() -> Option<Rc<LiveUI>> {
    STATE.with_borrow(|s| s.live.clone())
}
const BAR_H: f64 = 40.;
const BAR_W: f64 = 426.;
pub(in crate::mac) struct LiveUI {
    bar: Retained<Panel>,
    buttons: Retained<Controls>,
    preview: Option<(Retained<Panel>, Retained<Thumbnail>)>,
    area: Region,
    side: NSRect,
    mode: Recording,
    paused: Cell<Option<bool>>,
    height: Cell<usize>,
    title: RefCell<String>,
    automatic: RefCell<AutoScroll>,
    token: Cell<u64>,
    target: RefCell<Option<scroll_target::Session>>,
    gap: Cell<bool>,
    saving: Cell<bool>,
    pub(in crate::mac) save_as: Cell<bool>,
}
impl LiveUI {
    pub(in crate::mac) fn new(frame: NSRect, area: Region, mode: Recording) -> Rc<Self> {
        let screen = NSScreen::screens(main_thread())
            .iter()
            .find(|s| inside(s.frame(), frame.mid()))
            .map(|s| s.visibleFrame())
            .unwrap_or(frame);
        let left = screen.origin.x + 8.;
        let right = screen.origin.x + screen.size.width - 8.;
        let bottom = screen.origin.y + 8.;
        let top = screen.origin.y + screen.size.height - 8.;
        let w = if mode == Recording::Gif { 320. } else { BAR_W };
        let x = (frame.max().x - w).clamp(left, (right - w).max(left));
        let y = if frame.origin.y - bottom >= BAR_H + 10. {
            frame.origin.y - BAR_H - 10.
        } else if top - frame.max().y >= BAR_H + 10. {
            frame.max().y + 10.
        } else {
            bottom
        };
        let bar = Panel::make(rect(x, y, w, BAR_H), NSPopUpMenuWindowLevel);
        bar.setHasShadow(true);
        let b = Controls::alloc(main_thread());
        let buttons: Retained<Controls> = unsafe { msg_send![b,initWithFrame:rect(0.,0.,w,BAR_H)] };
        bar.setContentView(Some(&buttons));
        let (l, r) = (frame.origin.x - left - 10., right - frame.max().x - 10.);
        let width = l.max(r).clamp(108., 240.);
        let sx = if r >= width {
            frame.max().x + 10.
        } else if l >= width {
            frame.origin.x - width - 10.
        } else {
            right - width
        };
        let base = if y < frame.max().y {
            bottom.max(y + BAR_H + 10.)
        } else {
            bottom
        };
        let ceiling = if y >= frame.max().y { y - 10. } else { top };
        let side = rect(sx, base, width, (ceiling - base).max(30.));
        let preview = (mode == Recording::Scroll).then(|| {
            let window = Panel::make(side, NSStatusWindowLevel);
            window.setIgnoresMouseEvents(true);
            window.setHasShadow(true);
            let v = Thumbnail::alloc(main_thread()).set_ivars(RefCell::new(None));
            let view: Retained<Thumbnail> = unsafe {
                msg_send![super(v),initWithFrame:NSRect::new(NSPoint::new(0.,0.),side.size)]
            };
            window.setContentView(Some(&view));
            (window, view)
        });
        Rc::new(Self {
            bar,
            buttons,
            preview,
            side,
            area,
            mode,
            paused: Cell::new(None),
            height: Cell::new(0),
            title: RefCell::new("准备中…".into()),
            token: Cell::new(0),
            target: RefCell::default(),
            automatic: RefCell::default(),
            gap: Cell::new(false),
            saving: Cell::new(false),
            save_as: Cell::new(false),
        })
    }
    pub(in crate::mac) fn bar_frame(&self) -> NSRect {
        self.bar.frame()
    }
    pub(in crate::mac) fn show(&self) {
        self.bar.orderFrontRegardless();
    }
    fn title(&self, s: String) {
        self.title.replace(s);
        self.buttons.setNeedsDisplay(true)
    }
    pub(in crate::mac) fn update(&self, report: Report) {
        if self.saving.get() {
            return;
        }
        match report {
            Report::Preview(height, img) => {
                self.height.set(height);
                self.gap.set(false);
                self.title(format!("{height} px"));
                let (w, h) = (img.width as f64, img.height as f64);
                if let Some((window, view)) = &self.preview
                    && let Ok(b) = bitmap(img)
                {
                    let factor = (self.side.size.width / w).min(self.side.size.height / h);
                    let (w, h) = ((w * factor).round().max(1.), (h * factor).round().max(1.));
                    let y = self
                        .side
                        .origin
                        .y
                        .max(self.side.origin.y + (self.side.size.height - h) * 0.28);
                    let frame = rect(self.side.origin.x, y, w, h);
                    view.ivars().replace(Some(b));
                    window.setFrame_display(frame, true);
                    view.setNeedsDisplay(true);
                    if !window.isVisible() {
                        window.orderFrontRegardless()
                    }
                }
            }
            Report::Gap => {
                self.gap.set(true);
                self.pause("未接上 · 稍回滚");
            }
            Report::Gif(elapsed) => {
                self.title(format!("GIF  {:02}:{:02}", elapsed / 60, elapsed % 60))
            }
            Report::Video { seconds, paused } => {
                self.paused.set(Some(paused));
                let state = if paused { "已暂停" } else { "录屏" };
                self.title(format!("{state}  {:02}:{:02}", seconds / 60, seconds % 60))
            }
            Report::Saving => self.stop(),
        }
    }
    pub(in crate::mac) fn close(&self) {
        self.token.set(0);
        self.target.take();
        self.bar.orderOut(None);
        if let Some((w, _)) = &self.preview {
            w.orderOut(None)
        }
    }
    pub(in crate::mac) fn stop(&self) {
        self.saving.set(true);
        self.pause("正在结束…")
    }
    fn pause(&self, title: &str) {
        self.token.set(0);
        self.target.take();
        self.title(title.into())
    }
    fn point(&self) -> Option<NSPoint> {
        let r = self.area.rect;
        let display = CGDisplayBounds(self.area.display);
        let point = NSPoint::new(display.origin.x + r.mid().x, display.origin.y + r.mid().y);
        inside(display, point).then_some(point)
    }
    fn toggle(&self) {
        if matches!(self.mode, Recording::Video(_)) {
            if let Some(paused) = self.paused.take() {
                let cmd = if paused {
                    Command::Resume
                } else {
                    Command::Pause
                };
                STATE.with_borrow(|s| {
                    if let Some(tx) = &s.recording {
                        let _ = tx.send(cmd);
                    }
                });
                self.title(
                    if paused {
                        "正在继续…"
                    } else {
                        "正在暂停…"
                    }
                    .into(),
                );
            }
            return;
        }
        if self.token.get() != 0 {
            self.pause("已暂停");
            return;
        }
        if self.mode != Recording::Scroll || self.saving.get() || self.gap.get() {
            return;
        }
        if !scroll_target::request_access() {
            self.pause("需辅助功能权限");
            return;
        }
        static SERIAL: AtomicU64 = AtomicU64::new(1);
        let token = SERIAL.fetch_add(1, Ordering::Relaxed);
        self.automatic.replace(AutoScroll::default());
        let Some(target) = self.point().and_then(scroll_target::Session::start) else {
            self.pause("请手动滚动");
            return;
        };
        self.target.replace(Some(target));
        self.token.set(token);
        self.title("自动滚动中".into());
        schedule(token);
    }
    fn tick(&self, token: u64) {
        if self.token.get() != token || self.saving.get() {
            return;
        }
        let valid = self
            .point()
            .is_some_and(|p| self.target.borrow().as_ref().is_some_and(|s| s.valid(p)));
        if !valid {
            self.pause("已暂停");
            return;
        }
        let step = self.automatic.borrow_mut().next_step(
            self.height.get(),
            self.area.rect.size.height * self.area.scale,
        );
        match step {
            Step::Wait => {}
            Step::Pause => {
                self.pause("未再滚动 · 已停");
                return;
            }
            Step::Scroll(fraction) => {
                let sent = self
                    .target
                    .borrow()
                    .as_ref()
                    .is_some_and(|s| s.send(fraction));
                if !sent {
                    self.pause("请手动滚动");
                    return;
                }
            }
        }
        schedule(token)
    }
}
fn schedule(token: u64) {
    let _ = DispatchQueue::main().after(
        DispatchTime::try_from(Duration::from_millis(300)).unwrap(),
        move || {
            if let Some(ui) = current() {
                ui.tick(token)
            }
        },
    );
}

define_class!(
    #[unsafe(super=NSView)]
    #[thread_kind=MainThreadOnly]
    #[name="SnaploomThumbnail"]
    #[ivars=RefCell<Option<Retained<NSImage>>>]
    struct Thumbnail;
    impl Thumbnail {
        #[unsafe(method(drawRect:))]
        fn draw(&self,_:NSRect){
            if let Some(img)=&*self.ivars().borrow(){img.drawInRect(self.bounds())}
        }
    }
);
define_class!(
    #[unsafe(super=NSView)]
    #[thread_kind=MainThreadOnly]
    #[name="SnaploomLiveControls"]
    struct Controls;
    impl Controls {
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts(&self,_:*mut NSEvent)->bool{true}
        #[unsafe(method(drawRect:))]
        fn draw(&self,_:NSRect){
            let Some(ui)=current() else{return};
            let width=self.bounds().size.width;
            let ink=color(0.12,0.15,0.2,1.);
            pill(self.bounds(),9.,&NSColor::whiteColor());
            if let Recording::Video(v) = ui.mode {
                let sound = match (v.system_audio, v.microphone) {
                    (true,true) => "系统声 + 麦克风",
                    (true,false) => "系统声音",
                    (false,true) => "麦克风",
                    _ => "无声",
                };
                let caption = if ui.paused.get() == Some(false) { toolbar::ink(0, 1.) } else { ink.clone() };
                text(&ui.title.borrow(),rect(5.,19.,134.,20.),&caption);
                text(sound,rect(5.,1.,134.,18.),&color(0.35,0.38,0.43,1.));
                let button = rect(142.,5.,77.,30.);
                pill(button,6.,&color(0.90,0.94,1.,1.));
                let label = if ui.paused.get() == Some(true) { "继续" } else { "暂停" };
                let tint = if ui.paused.get().is_none() || ui.saving.get() {toolbar::ink(5,1.)} else { toolbar::blue() };
                text(label,button,&tint);
            } else {
                text(&ui.title.borrow(),rect(4.,0.,114.,40.),&ink);
            }
            if ui.mode == Recording::Scroll {
                let active=ui.token.get()!=0;
                let blue=toolbar::blue();
                pill(rect(119.,5.,101.,30.),6.,&color(0.90,0.94,1.,1.));
                text(if active {"Ⅱ  暂停"} else {"↓  自动滚动"},rect(119.,5.,101.,30.),&blue);
            }
            receipt::save_button(width-201.);
            text("取消",rect(width-108.,0.,48.,40.),&ink);
            pill(rect(width-57.,5.,51.,30.),6.,&toolbar::blue());
            text("完成",rect(width-57.,5.,51.,30.),&NSColor::whiteColor());
        }
        #[unsafe(method(mouseDown:))]
        fn down(&self,e:&NSEvent){
            let Some(ui)=current() else{return};
            if ui.saving.get(){return}
            let x=e.locationInWindow().x;
            let width=self.bounds().size.width;
            if x>=width-59. {action(5)}
            else if x>=width-109.{action(6)}
            else if x>=width-201.{
                ui.save_as.set(true);
                action(5)
            }
            else if match ui.mode {
                Recording::Scroll => (119.0..=220.0).contains(&x),
                Recording::Video(_) => (142.0..=219.0).contains(&x),
                Recording::Gif => false,
            } { ui.toggle() }
        }
    }
);
