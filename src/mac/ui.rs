mod annotation;
mod toolbar;
use super::{Region, STATE, main_thread};
use annotation::Mark;
use objc2::{
    AnyThread, DefinedClass, MainThreadOnly, define_class, msg_send, rc::Retained,
    runtime::AnyObject,
};
use objc2_app_kit::*;
use objc2_foundation::*;
use snaploom::history::History;
use snaploom::{Image, Result, mosaic::Mosaic};
use std::cell::{Cell, RefCell};
pub use toolbar::Tool;

pub fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}
pub fn inside(r: NSRect, p: NSPoint) -> bool {
    p.x >= r.origin.x
        && p.x < r.origin.x + r.size.width
        && p.y >= r.origin.y
        && p.y < r.origin.y + r.size.height
}
fn between(a: NSPoint, b: NSPoint) -> NSRect {
    rect(
        a.x.min(b.x),
        a.y.min(b.y),
        (a.x - b.x).abs(),
        (a.y - b.y).abs(),
    )
}
fn clamp(p: NSPoint, r: NSRect) -> NSPoint {
    NSPoint::new(
        p.x.round().clamp(r.origin.x, r.origin.x + r.size.width),
        p.y.round().clamp(r.origin.y, r.origin.y + r.size.height),
    )
}
fn color(r: f64, g: f64, b: f64, a: f64) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, a)
}
fn pill(r: NSRect, radius: f64, c: &NSColor) {
    c.setFill();
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, radius, radius).fill();
}
fn text(s: &str, r: NSRect, c: &NSColor) {
    let s = NSString::from_str(s);
    let font = NSFont::systemFontOfSize(13.);
    // SAFETY: both keys are defined by AppKit, and types match the keys.
    unsafe {
        let attrs = NSDictionary::<NSString, AnyObject>::from_slices(
            &[NSFontAttributeName, NSForegroundColorAttributeName],
            &[&font, c],
        );
        let size = s.sizeWithAttributes(Some(&attrs));
        s.drawAtPoint_withAttributes(
            NSPoint::new(
                (r.origin.x + (r.size.width - size.width) / 2.).round(),
                (r.origin.y + (r.size.height - size.height) / 2.).round(),
            ),
            Some(&attrs),
        );
    }
}

pub fn bitmap(img: &Image) -> Result<Retained<NSImage>> {
    let (w, h) = (img.width as isize, img.height as isize);
    // Ask AppKit to allocate the bitmap so pins don't borrow the source.
    let rep=unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),std::ptr::null_mut(),w,h,8,3,false,false,
            NSDeviceRGBColorSpace,w*3,24)
    }.ok_or("无法创建截图预览")?;
    if rep.bitmapData().is_null() {
        return Err("无法分配预览内存".into());
    }
    unsafe { std::ptr::copy_nonoverlapping(img.rgb.as_ptr(), rep.bitmapData(), img.rgb.len()) }
    let result = NSImage::initWithSize(NSImage::alloc(), NSSize::new(w as f64, h as f64));
    result.addRepresentation(&rep);
    Ok(result)
}

define_class!(
    #[unsafe(super=NSPanel)]
    #[thread_kind=MainThreadOnly]
    #[name="SnaploomPanel"]
    pub(super) struct Panel;
    impl Panel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_key(&self)->bool {true}
    }
);

impl Panel {
    fn make(frame: NSRect, level: isize) -> Retained<Self> {
        let panel = unsafe {
            let mask = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
            let p: Retained<Self> = msg_send![Self::alloc(main_thread()),
                initWithContentRect:frame, styleMask:mask, backing:NSBackingStoreType::Buffered, defer:false];
            p.setReleasedWhenClosed(false);
            p
        };
        panel.setHidesOnDeactivate(false);
        panel.setOpaque(false);
        panel.setHasShadow(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setLevel(level);
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
        panel.setFrame_display(frame, false);
        panel
    }
}

// A tipped pushpin, shared by the toolbar and the pin's hover button.
fn pushpin(x: f64, y: f64, ink: &NSColor) {
    let path = NSBezierPath::bezierPath();
    let point = |a: f64, b: f64| NSPoint::new(x + 0.8 * a + 0.6 * b, y - 0.6 * a + 0.8 * b);
    path.moveToPoint(point(-4., 7.));
    for (a, b) in [
        (4., 7.),
        (4., 5.),
        (3., 5.),
        (3., 0.),
        (5.5, -2.),
        (5.5, -3.),
        (0.9, -3.),
        (0., -9.),
        (-0.9, -3.),
        (-5.5, -3.),
        (-5.5, -2.),
        (-3., 0.),
        (-3., 5.),
        (-4., 5.),
    ] {
        path.lineToPoint(point(a, b));
    }
    path.closePath();
    ink.setFill();
    path.fill();
}

struct Selection {
    source: Image,
    preview: Retained<NSImage>,
    screen: NSRect,
    area: Region,
    mode: isize,
    selected: Option<NSRect>,
    tool: Tool,
    drag: Option<Mark>,
    moving: Option<(NSPoint, NSRect)>,
    resizing: Option<(i8, i8, NSRect)>,
    erasing: bool,
    notice: Option<&'static str>,
    marks: History<Mark>,
    hover: Option<Tool>,
    color: usize,
    highlight: usize,
    editor: Option<(NSPoint, Retained<NSTextField>)>,
}
fn handles(r: NSRect) -> impl Iterator<Item = (i8, i8, NSPoint)> {
    [
        (-1, -1),
        (0, -1),
        (1, -1),
        (-1, 0),
        (1, 0),
        (-1, 1),
        (0, 1),
        (1, 1),
    ]
    .into_iter()
    .map(move |(x, y)| {
        (
            x,
            y,
            NSPoint::new(
                r.origin.x + (1 + x) as f64 * r.size.width / 2.,
                r.origin.y + (1 + y) as f64 * r.size.height / 2.,
            ),
        )
    })
}
impl Selection {
    fn ink(&self) -> usize {
        if self.tool == Tool::Highlighter {
            self.highlight
        } else {
            self.color
        }
    }
    fn draw(&self, bounds: NSRect) {
        self.preview.drawInRect(bounds);
        color(0.02, 0.035, 0.06, 0.47).setFill();
        let bg = color(0.12, 0.13, 0.16, 0.94);
        let white = NSColor::whiteColor();
        let Some(r) = self.selected else {
            NSBezierPath::fillRect(bounds);
            let hint = match self.mode {
                2 => format!(
                    "框选后向下滚动   ·   {} 保存",
                    super::hotkey::current()[1].label()
                ),
                3 => format!(
                    "框选 GIF 录制区域   ·   {} 停止并保存",
                    super::hotkey::current()[2].label()
                ),
                _ => "拖动框选   ·   空格选全屏   ·   Esc 取消".into(),
            };
            let label = rect(
                (bounds.size.width - 360.) / 2.,
                bounds.size.height - 100.,
                360.,
                40.,
            );
            pill(label, 12., &bg);
            text(&hint, label, &white);
            return;
        };
        let (x, y, w, h) = (r.origin.x, r.origin.y, r.size.width, r.size.height);
        let (sw, sh) = (bounds.size.width, bounds.size.height);
        for area in [
            rect(0., 0., sw, y),
            rect(0., y + h, sw, sh - y - h),
            rect(0., y, x, h),
            rect(x + w, y, sw - x - w, h),
        ] {
            NSBezierPath::fillRect(area)
        }
        NSGraphicsContext::saveGraphicsState_class();
        NSBezierPath::bezierPathWithRect(r).addClip();
        for mark in self.marks.items().iter().chain(self.drag.iter()) {
            let _ = mark.draw(self, false);
        }
        NSGraphicsContext::restoreGraphicsState_class();
        let blue = toolbar::blue();
        blue.setStroke();
        let border = NSBezierPath::bezierPathWithRect(r);
        border.setLineWidth(1.6);
        border.stroke();
        let label = toolbar::dimensions(self, r);
        pill(label, 6., &bg);
        text(
            &format!("{:.0} × {:.0} px", w * self.area.scale, h * self.area.scale),
            label,
            &white,
        );
        if self.drag.is_none() && self.moving.is_none() && self.resizing.is_none() && !self.erasing
        {
            for (_, _, p) in handles(r) {
                let dot =
                    NSBezierPath::bezierPathWithOvalInRect(rect(p.x - 4.5, p.y - 4.5, 9., 9.));
                blue.setFill();
                dot.fill();
                white.setStroke();
                dot.setLineWidth(1.25);
                dot.stroke();
            }
            toolbar::draw(self, r);
            if let Some(notice) = self.notice {
                let label = rect((sw - 384.) / 2., sh / 2. - 18., 384., 36.);
                pill(label, 9., &bg);
                text(notice, label, &white);
            }
        }
    }
    fn down(&mut self, p: NSPoint, count: isize, canvas: &Canvas) -> Option<Tool> {
        self.notice = None;
        self.hover = None;
        if let Some(r) = self.selected {
            if let Some(hit) = toolbar::hit(self, r, p) {
                match hit {
                    toolbar::Hit::Button(tool) => return Some(tool),
                    toolbar::Hit::Color(i) => {
                        if self.tool == Tool::Highlighter {
                            self.highlight = i
                        } else {
                            self.color = i
                        }
                    }
                    toolbar::Hit::Gap => {}
                }
                return None;
            }
            if let Some((x, y, _)) = handles(r).find(|(_, _, a)| (a.x - p.x).hypot(a.y - p.y) <= 6.)
            {
                self.resizing = Some((x, y, r));
                return None;
            }
            if inside(r, p) {
                let p = clamp(p, r);
                match self.tool {
                    Tool::Select if count == 2 => return Some(Tool::Copy),
                    Tool::Select => self.moving = Some((p, r)),
                    Tool::Erase => {
                        self.erasing = true;
                        self.marks.remove_last_matching(|m| m.hit(p))
                    }
                    Tool::Text => {
                        let left = p.x.min((r.origin.x + r.size.width - 92.).max(r.origin.x));
                        let bottom = (p.y - 18.).clamp(
                            r.origin.y,
                            (r.origin.y + r.size.height - 26.).max(r.origin.y),
                        );
                        let width = (r.origin.x + r.size.width - left).clamp(92., 380.);
                        let field = NSTextField::textFieldWithString(ns_string!(""), main_thread());
                        field.setFrame(rect(left, bottom, width, 28.));
                        field.setFont(Some(&NSFont::boldSystemFontOfSize(19.)));
                        field.setPlaceholderString(Some(ns_string!("输入文字，回车确认")));
                        unsafe {
                            field.setTarget(Some(canvas));
                            field.setAction(Some(objc2::sel!(acceptText:)))
                        }
                        canvas.addSubview(&field);
                        if let Some(w) = canvas.window() {
                            w.makeFirstResponder(Some(&field));
                        }
                        self.editor = Some((NSPoint::new(left, bottom), field));
                    }
                    _ => self.drag = Some(Mark::new(self.tool, p, self.ink())),
                }
                return None;
            }
        }
        self.marks = History::default();
        self.selected = None;
        self.tool = Tool::Select;
        self.drag = Some(Mark::new(Tool::Select, clamp(p, self.area.rect), 0));
        None
    }
    fn moved(&mut self, p: NSPoint) {
        if self.erasing {
            if self.selected.is_some_and(|r| inside(r, p)) {
                self.marks.remove_last_matching(|m| m.hit(p))
            }
            return;
        }
        if let Some((hx, hy, initial)) = self.resizing {
            let p = clamp(p, self.area.rect);
            let (mut x, mut y) = (initial.origin.x, initial.origin.y);
            let (mut right, mut top) = (x + initial.size.width, y + initial.size.height);
            if hx < 0 {
                x = p.x.min(right - 3.)
            } else if hx > 0 {
                right = p.x.max(x + 3.)
            }
            if hy < 0 {
                y = p.y.min(top - 3.)
            } else if hy > 0 {
                top = p.y.max(y + 3.)
            }
            self.selected = Some(rect(x, y, right - x, top - y));
            return;
        }
        if let Some((anchor, initial)) = self.moving {
            let mut r = initial;
            r.origin.x = (initial.origin.x + p.x - anchor.x)
                .round()
                .clamp(0., self.screen.size.width - r.size.width);
            r.origin.y = (initial.origin.y + p.y - anchor.y)
                .round()
                .clamp(0., self.screen.size.height - r.size.height);
            if let Some(old) = self.selected.replace(r) {
                self.marks.for_each_mut(|m| {
                    m.shift(r.origin.x - old.origin.x, r.origin.y - old.origin.y)
                });
            }
            return;
        }
        if let Some(mark) = self.drag.as_mut() {
            if mark.tool == Tool::Select {
                mark.update(clamp(p, self.area.rect));
                self.selected = Some(between(mark.a, mark.b))
            } else if let Some(r) = self.selected {
                mark.update(clamp(p, r))
            }
        }
    }
    fn up(&mut self, p: NSPoint) -> Option<Tool> {
        if self.erasing {
            self.erasing = false;
            return None;
        }
        self.moved(p);
        self.moving = None;
        self.resizing = None;
        let mark = self.drag.take()?;
        if mark.tool != Tool::Select {
            let valid = match mark.tool {
                Tool::Pen | Tool::Highlighter => true,
                Tool::Mosaic | Tool::Box | Tool::Oval => {
                    mark.a.x != mark.b.x && mark.a.y != mark.b.y
                }
                _ => mark.a != mark.b,
            };
            if valid {
                self.marks.push(mark)
            }
            return None;
        }
        let r = self.selected?;
        if r.size.width < 3. || r.size.height < 3. {
            self.selected = None;
            return None;
        }
        match self.mode {
            2 => Some(Tool::Scroll),
            3 => Some(Tool::Gif),
            _ => None,
        }
    }
    fn apply(&mut self, tool: Tool) {
        self.notice = None;
        if tool == Tool::Cancel {
            return super::cancel();
        }
        if self.drag.is_some() || self.moving.is_some() || self.resizing.is_some() || self.erasing {
            return;
        }
        let Some(r) = self.selected else { return };
        let mut area = self.area;
        area.rect = rect(
            r.origin.x,
            self.screen.size.height - r.origin.y - r.size.height,
            r.size.width,
            r.size.height,
        );
        let frame = rect(
            self.screen.origin.x + r.origin.x,
            self.screen.origin.y + r.origin.y,
            r.size.width,
            r.size.height,
        );
        match tool {
            Tool::Undo => self.marks.undo(),
            Tool::Redo => self.marks.redo(),
            Tool::Scroll | Tool::Gif => {
                if !self.marks.items().is_empty() {
                    self.notice = Some("录制实时画面前，请先撤销所有标注");
                    return;
                }
                if r.size.width < 32. || r.size.height < 48. {
                    self.notice = Some("录制区域太小，请重新框选");
                    return;
                }
                super::record(area, frame, tool == Tool::Gif)
            }
            Tool::Copy | Tool::Float | Tool::Pin | Tool::Save => {
                let px = |v: f64| (v * area.scale).round() as usize;
                let image = self.source.crop(
                    px(area.rect.origin.x),
                    px(area.rect.origin.y),
                    px(r.size.width),
                    px(r.size.height),
                );
                match annotation::flatten(self, r, image) {
                    Ok(image) => super::export(image, frame, tool),
                    Err(_) => self.notice = Some("标注渲染失败，未导出截图"),
                }
            }
            _ => {
                self.tool = if self.tool == tool {
                    Tool::Select
                } else {
                    tool
                }
            }
        }
    }
}
define_class!(
    #[unsafe(super=NSView)]
    #[thread_kind=MainThreadOnly]
    #[name="SnaploomSelectionView"]
    #[ivars=RefCell<Selection>]
    struct Canvas;
    impl Canvas {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts(&self)->bool{true}
        #[unsafe(method(acceptsFirstMouse:))]
        fn first(&self,_:*mut NSEvent)->bool{true}
        #[unsafe(method(resetCursorRects))]
        fn cursor(&self){self.addCursorRect_cursor(self.bounds(),&NSCursor::crosshairCursor());}
        #[unsafe(method(drawRect:))]
        fn draw(&self,_:NSRect){
            if let Ok(s)=self.ivars().try_borrow(){s.draw(self.bounds())}
        }
        #[unsafe(method(mouseDown:))]
        fn down(&self,e:&NSEvent){
            self.finish_text(true);
            let action=self.ivars().borrow_mut().down(e.locationInWindow(),e.clickCount(),self);
            self.respond(action)
        }
        #[unsafe(method(acceptText:))]
        fn accept_text(&self,_:&NSTextField){self.finish_text(true)}
        #[unsafe(method(cancelOperation:))]
        fn cancel_text(&self,_:*mut AnyObject){self.finish_text(false)}
        #[unsafe(method(mouseMoved:))]
        fn hover(&self,e:&NSEvent){
            let Ok(mut s)=self.ivars().try_borrow_mut() else{return};
            let hovered=s.selected.and_then(|r|toolbar::hit(&s,r,e.locationInWindow()));
            if hovered.is_some(){NSCursor::arrowCursor().set()}else{NSCursor::crosshairCursor().set()}
            let next=match hovered{Some(toolbar::Hit::Button(t))=>Some(t),_=>None};
            if s.hover!=next{s.hover=next;self.setNeedsDisplay(true)}
        }
        #[unsafe(method(mouseDragged:))]
        fn moved(&self,e:&NSEvent){
            self.ivars().borrow_mut().moved(e.locationInWindow());
            self.setNeedsDisplay(true)
        }
        #[unsafe(method(mouseUp:))]
        fn up(&self,e:&NSEvent){
            let action=self.ivars().borrow_mut().up(e.locationInWindow());
            self.respond(action)
        }
        #[unsafe(method(rightMouseDown:))]
        fn right(&self,_:&NSEvent){self.respond(Some(Tool::Cancel))}
        #[unsafe(method(keyDown:))]
        fn key(&self,e:&NSEvent){
            let action=match e.keyCode(){
                53=>Tool::Cancel,36|76|8=>Tool::Copy,1=>Tool::Save,35=>Tool::Float,3=>Tool::Pin,
                46=>Tool::Mosaic,15=>Tool::Box,31=>Tool::Oval,34=>Tool::Line,0=>Tool::Arrow,
                11=>Tool::Pen,4=>Tool::Highlighter,17=>Tool::Text,14=>Tool::Erase,
                6 if e.modifierFlags().contains(NSEventModifierFlags::Shift)=>Tool::Redo,
                6=>Tool::Undo,5=>Tool::Gif,37=>Tool::Scroll,
                49=>{
                    let mut s=self.ivars().borrow_mut();
                    if s.drag.is_some()||s.resizing.is_some()||s.moving.is_some(){return}
                    s.selected=Some(s.area.rect);
                    self.setNeedsDisplay(true);
                    match s.mode {2=>Tool::Scroll,3=>Tool::Gif,_=>return}
                }
                _=>return
            };
            self.respond(Some(action))
        }
    }
);
impl Canvas {
    fn finish_text(&self, commit: bool) {
        let editor = self.ivars().borrow_mut().editor.take();
        let Some((p, field)) = editor else { return };
        if let Some(window) = self.window() {
            window.makeFirstResponder(Some(self));
        }
        let value = field.stringValue().to_string();
        field.removeFromSuperview();
        if commit && !value.trim().is_empty() {
            let mut s = self.ivars().borrow_mut();
            let ink = s.ink();
            s.marks.push(Mark::label(p, value, ink));
        }
        self.setNeedsDisplay(true);
    }
    fn respond(&self, tool: Option<Tool>) {
        let _window = self.window();
        self.setNeedsDisplay(true);
        if let Some(tool) = tool {
            self.ivars().borrow_mut().apply(tool)
        }
    }
}
pub fn select(source: Image, area: Region, frame: NSRect, mode: isize) -> Result<Retained<Panel>> {
    let preview = bitmap(&source)?;
    let panel = Panel::make(frame, NSPopUpMenuWindowLevel);
    let state = Selection {
        source,
        preview,
        screen: frame,
        area,
        mode,
        selected: None,
        tool: Tool::Select,
        drag: None,
        moving: None,
        resizing: None,
        erasing: false,
        notice: None,
        marks: History::default(),
        hover: None,
        color: 0,
        highlight: 1,
        editor: None,
    };
    let view = Canvas::alloc(main_thread()).set_ivars(RefCell::new(state));
    let view: Retained<Canvas> = unsafe { msg_send![super(view),initWithFrame:area.rect] };
    panel.setContentView(Some(&view));
    panel.setAcceptsMouseMovedEvents(true);
    let opts = NSTrackingAreaOptions::MouseMoved
        | NSTrackingAreaOptions::InVisibleRect
        | NSTrackingAreaOptions::ActiveAlways;
    let tracking = unsafe {
        NSTrackingArea::initWithRect_options_owner_userInfo(
            NSTrackingArea::alloc(),
            view.bounds(),
            opts,
            Some(&view),
            None,
        )
    };
    view.addTrackingArea(&tracking);
    panel.makeFirstResponder(Some(&view));
    panel.makeKeyAndOrderFront(None);
    panel.orderFrontRegardless();
    Ok(panel)
}
struct PinState {
    image: Retained<NSImage>,
    pinned: Cell<bool>,
    drag_origin: Cell<Option<NSPoint>>,
    hover: Cell<bool>,
}

define_class!(
    #[unsafe(super=NSView)]
    #[thread_kind=MainThreadOnly]
    #[name="SnaploomPinView"]
    #[ivars=PinState]
    struct Pin;
    impl Pin {
        #[unsafe(method(drawRect:))]
        fn draw(&self,_:NSRect){
            self.ivars().image.drawInRect(self.bounds());
            if let Some(button)=self.button(){
                let pinned=self.ivars().pinned.get();
                let accent=toolbar::blue();
                let dark=color(0.08,0.10,0.15,0.96);
                pill(button,13.,if pinned {&accent} else {&dark});
                let white=NSColor::whiteColor();
                pushpin(button.origin.x+13.,button.origin.y+13.,&white);
            }
        }
        #[unsafe(method(acceptsFirstMouse:))]
        fn first(&self,_:*mut NSEvent)->bool{true}
        #[unsafe(method(mouseEntered:))]
        fn entered(&self,_:&NSEvent){self.hover(true)}
        #[unsafe(method(mouseExited:))]
        fn exited(&self,_:&NSEvent){self.hover(false)}
        #[unsafe(method(mouseDown:))]
        fn down(&self,e:&NSEvent){
            self.ivars().drag_origin.set(None);
            if e.clickCount() >= 2 {
                self.close_pin();
                return
            }
            let Some(w)=self.window() else{return};
            if e.modifierFlags().contains(NSEventModifierFlags::Option)
                || self.button().is_some_and(|b|inside(b,e.locationInWindow())) {
                let pinned=!self.ivars().pinned.get();
                self.ivars().pinned.set(pinned);
                w.setLevel(pin_level(pinned));
                self.setNeedsDisplay(true);
            } else {
                // Keep the grab offset in window points. Only start moving on
                // a drag, so an ordinary click can still become a double click.
                self.ivars().drag_origin.set(Some(e.locationInWindow()));
            }
            w.orderFrontRegardless();
        }
        #[unsafe(method(mouseDragged:))]
        fn drag(&self,_:&NSEvent){
            let Some(offset)=self.ivars().drag_origin.get() else{return};
            let Some(w)=self.window() else{return};
            let mouse=NSEvent::mouseLocation();
            w.setFrameOrigin(NSPoint::new(mouse.x-offset.x,mouse.y-offset.y));
        }
        #[unsafe(method(mouseUp:))]
        fn up(&self,_:&NSEvent){self.ivars().drag_origin.set(None)}
        #[unsafe(method(rightMouseDown:))]
        fn right(&self,_:&NSEvent){self.close_pin()}
        #[unsafe(method(scrollWheel:))]
        fn scroll(&self,e:&NSEvent){
            let Some(w)=self.window() else {return};
            let dy=e.scrollingDeltaY().clamp(-20.,20.);
            if e.modifierFlags().contains(NSEventModifierFlags::Option){
                w.setAlphaValue((w.alphaValue()+dy*0.02).clamp(0.15,1.));
                return
            }
            if self.ivars().pinned.get(){return}
            let r=w.frame();
            let factor=(dy*0.018).exp();
            let p=e.locationInWindow();
            let (width,height)=(r.size.width*factor,r.size.height*factor);
            if width.max(height)>8192. || width.max(height)<42. && factor<1. {return}
            w.setFrame_display(rect(r.origin.x+p.x*(1.-factor),r.origin.y+p.y*(1.-factor),width,height),true);
        }
    }
);

fn pin_level(pinned: bool) -> isize {
    NSFloatingWindowLevel + isize::from(pinned)
}

impl Pin {
    fn button(&self) -> Option<NSRect> {
        let size = self.bounds().size;
        (self.ivars().hover.get() && size.width >= 36. && size.height >= 36.)
            .then(|| rect(size.width - 32., size.height - 32., 26., 26.))
    }

    fn hover(&self, inside: bool) {
        self.ivars().hover.set(inside);
        self.setNeedsDisplay(true);
    }

    fn close_pin(&self) {
        if let Some(window) = self.window() {
            window.orderOut(None);
            STATE.with_borrow_mut(|s| {
                s.pins
                    .retain(|pin| !std::ptr::eq(pin as &NSWindow, &*window))
            });
        }
    }
}

pub fn pin(image: Retained<NSImage>, frame: NSRect, pinned: bool) {
    let window = Panel::make(frame, pin_level(pinned));
    window.setHasShadow(true);
    window.setMovable(true);
    window.setMovableByWindowBackground(false);
    let state = PinState {
        image,
        pinned: Cell::new(pinned),
        drag_origin: Cell::new(None),
        hover: Cell::new(false),
    };
    let view = Pin::alloc(main_thread()).set_ivars(state);
    let view: Retained<Pin> = unsafe {
        msg_send![super(view),initWithFrame:rect(0.,0.,frame.size.width,frame.size.height)]
    };
    window.setContentView(Some(&view));
    // AppKit retains the area for the lifetime of its owner view.
    let options = NSTrackingAreaOptions::MouseEnteredAndExited
        | NSTrackingAreaOptions::InVisibleRect
        | NSTrackingAreaOptions::ActiveAlways;
    let tracking = unsafe {
        NSTrackingArea::initWithRect_options_owner_userInfo(
            NSTrackingArea::alloc(),
            view.bounds(),
            options,
            Some(&view),
            None,
        )
    };
    view.addTrackingArea(&tracking);
    window.orderFrontRegardless();
    STATE.with_borrow_mut(|s| s.pins.push(window))
}

// A click-through border lies entirely outside the captured pixels.
define_class!(
    #[unsafe(super=NSView)]
    #[thread_kind=MainThreadOnly]
    #[name="SnaploomIndicator"]
    #[ivars=bool]
    struct Border;
    impl Border {
        #[unsafe(method(drawRect:))]
        fn draw(&self,_:NSRect){
            let r=self.bounds();
            let c=if *self.ivars(){color(1.,0.25,0.18,1.)}else{color(0.04,0.87,0.68,1.)};
            c.setStroke();
            let path=NSBezierPath::bezierPathWithRect(rect(1.,1.,r.size.width-2.,r.size.height-2.));
            path.setLineWidth(2.);
            path.stroke();
        }
    }
);
pub fn indicator(frame: NSRect, gif: bool) -> Retained<Panel> {
    let (w, h) = (frame.size.width + 4., frame.size.height + 4.);
    let panel = Panel::make(
        rect(frame.origin.x - 2., frame.origin.y - 2., w, h),
        NSStatusWindowLevel,
    );
    panel.setIgnoresMouseEvents(true);
    let view = Border::alloc(main_thread()).set_ivars(gif);
    let view: Retained<Border> = unsafe { msg_send![super(view),initWithFrame:rect(0.,0.,w,h)] };
    panel.setContentView(Some(&view));
    panel.orderFrontRegardless();
    panel
}
