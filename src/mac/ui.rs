use super::{Region, STATE, main_thread};
use objc2::{
    AnyThread, DefinedClass, MainThreadOnly, define_class, msg_send, rc::Retained,
    runtime::AnyObject,
};
use objc2_app_kit::*;
use objc2_foundation::*;
use snaploom::{Image, Result};
use std::cell::RefCell;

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

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Select,
    Box,
    Arrow,
    Cover,
    Undo,
    Scroll,
    Gif,
    Pin,
    Save,
    Copy,
    Cancel,
}
const TOOLS: [(Tool, &str); 10] = [
    (Tool::Box, "矩形"),
    (Tool::Arrow, "箭头"),
    (Tool::Cover, "遮挡"),
    (Tool::Undo, "撤销"),
    (Tool::Scroll, "长图"),
    (Tool::Gif, "GIF"),
    (Tool::Pin, "贴图"),
    (Tool::Save, "保存"),
    (Tool::Copy, "复制"),
    (Tool::Cancel, "取消"),
];
const STEP: f64 = 48.;

#[derive(Clone, Copy)]
struct Mark {
    tool: Tool,
    a: NSPoint,
    b: NSPoint,
}

impl Mark {
    fn lines(self) -> [(NSPoint, NSPoint); 3] {
        let (a, b) = (self.a, self.b);
        let angle = (a.y - b.y).atan2(a.x - b.x);
        let len = (a.x - b.x).hypot(a.y - b.y).min(13.);
        let tip = |v: f64| NSPoint::new(b.x + len * v.cos(), b.y + len * v.sin());
        [(a, b), (b, tip(angle - 0.48)), (b, tip(angle + 0.48))]
    }
    fn draw(self, clip: NSRect) {
        let r = between(self.a, self.b);
        if self.tool == Tool::Cover {
            NSColor::blackColor().setFill();
            NSBezierPath::fillRect(r);
            return;
        }
        let path = if self.tool == Tool::Box {
            NSBezierPath::bezierPathWithRect(r)
        } else {
            let path = NSBezierPath::bezierPath();
            for (a, b) in self.lines() {
                path.moveToPoint(clamp(a, clip));
                path.lineToPoint(clamp(b, clip))
            }
            path
        };
        color(1., 0.23, 0.18, 1.).setStroke();
        path.setLineWidth(3.);
        path.stroke()
    }
    fn render(self, img: &mut Image, selection: NSRect, scale: f64) {
        let to_pixel = |p: NSPoint| {
            let p = clamp(p, selection);
            (
                ((p.x - selection.origin.x) * scale).round() as i32,
                ((selection.origin.y + selection.size.height - p.y) * scale).round() as i32,
            )
        };
        let (w, h) = (img.width as i32, img.height as i32);
        let mut fill = |x0: i32, y0: i32, x1: i32, y1: i32, c: [u8; 3]| {
            for y in y0.max(0)..y1.min(h) {
                for x in x0.max(0)..x1.min(w) {
                    let i = (y as usize * img.width + x as usize) * 3;
                    img.rgb[i..i + 3].copy_from_slice(&c);
                }
            }
        };
        let (x, y) = to_pixel(self.a);
        let (u, v) = to_pixel(self.b);
        let (l, r, t, b) = (x.min(u), x.max(u), y.min(v), y.max(v));
        let k = (scale * 1.5).round() as i32;
        let red = [255, 59, 46];
        match self.tool {
            Tool::Cover => fill(l, t, r, b, [0; 3]),
            Tool::Box => {
                for x in [l, r] {
                    fill(x - k, t - k, x + k, b + k, red)
                }
                for y in [t, b] {
                    fill(l - k, y - k, r + k, y + k, red)
                }
            }
            Tool::Arrow => {
                for (a, b) in self.lines() {
                    let ((x, y), (u, v)) = (to_pixel(a), to_pixel(b));
                    let n = (x - u).abs().max((y - v).abs()).max(1);
                    for i in 0..=n {
                        let (x, y) = (x + (u - x) * i / n, y + (v - y) * i / n);
                        fill(x - k, y - k, x + k, y + k, red);
                    }
                }
            }
            _ => {}
        }
    }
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
    notice: Option<&'static str>,
    marks: Vec<Mark>,
}
impl Selection {
    fn bar(&self, r: NSRect) -> NSRect {
        let w = TOOLS.len() as f64 * STEP + 8.;
        let size = self.screen.size;
        let x = (r.origin.x + r.size.width - w).clamp(4., (size.width - w - 4.).max(4.));
        let y = if r.origin.y >= 52. {
            r.origin.y - 48.
        } else {
            (r.origin.y + r.size.height + 8.).min(size.height - 48.)
        };
        rect(x, y, w, 40.)
    }
    fn draw(&self, bounds: NSRect) {
        self.preview.drawInRect(bounds);
        color(0.015, 0.04, 0.09, 0.45).setFill();
        let bg = color(0.08, 0.10, 0.15, 0.97);
        let white = NSColor::whiteColor();
        let accent = color(0.22, 0.89, 0.72, 1.);
        let Some(r) = self.selected else {
            NSBezierPath::fillRect(bounds);
            let hint = match self.mode {
                2 => "框选滚动内容，避开固定栏   ·   ⌃⌥S 保存",
                3 => "框选 GIF 录制区域   ·   ⌃⌥G 停止并保存",
                _ => "拖动框选   ·   空格选全屏   ·   Esc 取消",
            };
            let box_rect = rect(
                (bounds.size.width - 340.) / 2.,
                bounds.size.height - 100.,
                340.,
                40.,
            );
            pill(box_rect, 12., &bg);
            text(hint, box_rect, &white);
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
            NSBezierPath::fillRect(area);
        }
        for m in &self.marks {
            m.draw(r)
        }
        if let Some(m) = self.drag.filter(|m| m.tool != Tool::Select) {
            m.draw(r)
        }
        accent.setStroke();
        let edge = NSBezierPath::bezierPathWithRect(r);
        edge.setLineWidth(1.5);
        edge.stroke();
        let label = rect(x.min(sw - 142.), (y + h + 6.).min(sh - 32.), 138., 26.);
        pill(label, 7., &bg);
        text(
            &format!("{:.0} × {:.0} px", w * self.area.scale, h * self.area.scale),
            label,
            &white,
        );
        if self.drag.is_none() && self.moving.is_none() {
            let bar = self.bar(r);
            pill(bar, 12., &bg);
            for (i, (tool, name)) in TOOLS.iter().enumerate() {
                let cell = rect(
                    bar.origin.x + 4. + i as f64 * STEP,
                    bar.origin.y + 4.,
                    STEP,
                    32.,
                );
                let active = *tool == self.tool || *tool == Tool::Copy;
                if active {
                    pill(cell, 8., &accent)
                }
                text(name, cell, if active { &bg } else { &white })
            }
            if let Some(notice) = self.notice {
                let label = rect((sw - 384.) / 2., sh / 2. - 18., 384., 36.);
                pill(label, 9., &bg);
                text(notice, label, &white);
            }
        }
    }

    fn down(&mut self, p: NSPoint, count: isize) -> Option<Tool> {
        self.notice = None;
        if let Some(r) = self.selected {
            let bar = self.bar(r);
            if inside(bar, p) {
                let i = ((p.x - bar.origin.x - 4.) / STEP).floor() as isize;
                return TOOLS.get(i as usize).map(|v| v.0);
            }
            if inside(r, p) {
                if count == 2 {
                    return Some(Tool::Copy);
                }
                if self.tool == Tool::Select {
                    self.moving = Some((p, r));
                    return None;
                } else {
                    let p = clamp(p, r);
                    self.drag = Some(Mark {
                        a: p,
                        b: p,
                        tool: self.tool,
                    });
                    return None;
                }
            }
        }
        self.marks.clear();
        self.selected = None;
        self.tool = Tool::Select;
        let p = clamp(p, self.area.rect);
        self.drag = Some(Mark {
            a: p,
            b: p,
            tool: Tool::Select,
        });
        None
    }
    fn moved(&mut self, p: NSPoint) {
        if let Some((anchor, initial)) = self.moving {
            let mut r = initial;
            r.origin.x = (initial.origin.x + p.x - anchor.x)
                .round()
                .clamp(0., self.screen.size.width - r.size.width);
            r.origin.y = (initial.origin.y + p.y - anchor.y)
                .round()
                .clamp(0., self.screen.size.height - r.size.height);
            if let Some(old) = self.selected.replace(r) {
                for mark in &mut self.marks {
                    for point in [&mut mark.a, &mut mark.b] {
                        point.x += r.origin.x - old.origin.x;
                        point.y += r.origin.y - old.origin.y;
                    }
                }
            }
            return;
        }
        if let Some(m) = self.drag.as_mut() {
            if m.tool == Tool::Select {
                m.b = clamp(p, self.area.rect);
                self.selected = Some(between(m.a, m.b));
            } else if let Some(sel) = self.selected {
                m.b = clamp(p, sel)
            }
        }
    }
    fn up(&mut self, p: NSPoint) -> Option<Tool> {
        self.moved(p);
        self.moving = None;
        let mark = self.drag.take()?;
        if mark.tool != Tool::Select {
            if mark.a != mark.b {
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
            Tool::Box | Tool::Arrow | Tool::Cover => {
                self.tool = if self.tool == tool {
                    Tool::Select
                } else {
                    tool
                }
            }
            Tool::Undo => {
                self.marks.pop();
            }
            Tool::Scroll | Tool::Gif => {
                if !self.marks.is_empty() {
                    self.notice = Some("录制实时画面前，请先撤销所有标注");
                    return;
                }
                if r.size.width < 32. || r.size.height < 48. {
                    self.notice = Some("录制区域太小，请重新框选");
                    return;
                }
                super::record(area, frame, tool == Tool::Gif)
            }
            Tool::Copy | Tool::Pin | Tool::Save => {
                let px = |n: f64| (n * area.scale).round() as usize;
                let mut cropped = self.source.crop(
                    px(area.rect.origin.x),
                    px(area.rect.origin.y),
                    px(r.size.width),
                    px(r.size.height),
                );
                for mark in &self.marks {
                    mark.render(&mut cropped, r, area.scale)
                }
                super::export(cropped, frame, tool);
            }
            _ => {}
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
            let action=self.ivars().borrow_mut().down(e.locationInWindow(),e.clickCount());
            self.respond(action)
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
                53=>Tool::Cancel,36|76|8=>Tool::Copy,1=>Tool::Save,35=>Tool::Pin,
                6=>Tool::Undo,5=>Tool::Gif,37=>Tool::Scroll,
                49=>{
                    let mut s=self.ivars().borrow_mut();
                    s.selected=Some(s.area.rect);
                    s.marks.clear();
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
        notice: None,
        marks: vec![],
    };
    let view = Canvas::alloc(main_thread()).set_ivars(RefCell::new(state));
    let view: Retained<Canvas> = unsafe { msg_send![super(view),initWithFrame:area.rect] };
    panel.setContentView(Some(&view));
    panel.makeFirstResponder(Some(&view));
    panel.makeKeyAndOrderFront(None);
    panel.orderFrontRegardless();
    Ok(panel)
}

define_class!(
    #[unsafe(super=NSView)]
    #[thread_kind=MainThreadOnly]
    #[name="SnaploomPinView"]
    #[ivars=Retained<NSImage>]
    struct Pin;
    impl Pin {
        #[unsafe(method(drawRect:))]
        fn draw(&self,_:NSRect){self.ivars().drawInRect(self.bounds());}
        #[unsafe(method(acceptsFirstMouse:))]
        fn first(&self,_:*mut NSEvent)->bool{true}
        #[unsafe(method(mouseDown:))]
        fn down(&self,e:&NSEvent){
            if e.clickCount()>1 {self.close_pin()}
            else if let Some(w)=self.window(){w.performWindowDragWithEvent(e)}
        }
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
            let r=w.frame();
            let factor=(dy*0.018).exp();
            let p=e.locationInWindow();
            let (width,height)=(r.size.width*factor,r.size.height*factor);
            if width.max(height)>8192. || width.max(height)<42. && factor<1. {return}
            w.setFrame_display(rect(r.origin.x+p.x*(1.-factor),r.origin.y+p.y*(1.-factor),width,height),true);
        }
    }
);
impl Pin {
    fn close_pin(&self) {
        if let Some(window) = self.window() {
            window.orderOut(None);
            STATE.with_borrow_mut(|s| {
                s.pins
                    .retain(|pin| pin.windowNumber() != window.windowNumber())
            });
        }
    }
}

pub fn pin(image: Retained<NSImage>, frame: NSRect) {
    let window = Panel::make(frame, NSFloatingWindowLevel);
    window.setHasShadow(true);
    let view = Pin::alloc(main_thread()).set_ivars(image);
    let view: Retained<Pin> = unsafe {
        msg_send![super(view),initWithFrame:rect(0.,0.,frame.size.width,frame.size.height)]
    };
    window.setContentView(Some(&view));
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
