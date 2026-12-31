mod annotation;
mod live;
mod ocr_result;
mod qr;
pub(super) mod receipt;
mod recognize;
mod resize;
pub(super) use live::LiveUI;
mod toolbar;
use super::{Recording, Region, STATE, main_thread, video, windows::Picker};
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
use std::sync::Arc;
pub use toolbar::Tool;
use toolbar::{OptionItem, Style, VideoItem};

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

// The frozen canvas and its Core Graphics representation share the same
// immutable RGB allocation. Providers can outlive the window or the worker.
fn cg_image(
    img: Arc<Image>,
) -> Result<objc2_core_foundation::CFRetained<objc2_core_graphics::CGImage>> {
    use objc2_core_graphics::{
        CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage,
        kCGColorSpaceSRGB,
    };
    use std::{ffi::c_void, ptr::NonNull};
    unsafe extern "C-unwind" fn release(info: *mut c_void, _: NonNull<c_void>, _: usize) {
        // SAFETY: one strong reference was transferred to this provider.
        unsafe { drop(Arc::from_raw(info.cast::<Image>())) };
    }
    let (w, h) = (img.width, img.height);
    if w == 0 || h == 0 || w.checked_mul(h).and_then(|n| n.checked_mul(3)) != Some(img.rgb.len()) {
        return Err("截图像素无效".into());
    }
    let space =
        CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB })).ok_or("无法创建色彩空间")?;
    let data = img.rgb.as_ptr().cast();
    let len = img.rgb.len();
    let owner = Arc::into_raw(img);
    // SAFETY: owner keeps the exact RGB allocation alive until release().
    let Some(provider) =
        (unsafe { CGDataProvider::with_data(owner.cast_mut().cast(), data, len, Some(release)) })
    else {
        unsafe { drop(Arc::from_raw(owner)) };
        return Err("无法创建截图缓冲区".into());
    };
    unsafe {
        CGImage::new(
            w,
            h,
            8,
            24,
            w * 3,
            Some(&space),
            CGBitmapInfo::empty(),
            Some(&provider),
            std::ptr::null(),
            true,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }
    .ok_or_else(|| "无法创建截图预览".into())
}

pub fn bitmap(image: impl Into<Arc<Image>>) -> Result<Retained<NSImage>> {
    let image = image.into();
    let (w, h) = (image.width, image.height);
    let cg = cg_image(image)?;
    Ok(NSImage::initWithCGImage_size(
        NSImage::alloc(),
        &cg,
        NSSize::new(w as f64, h as f64),
    ))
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

// Toolbar pushpin.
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
    source: Arc<Image>,
    preview: Retained<NSImage>,
    screen: NSRect,
    area: Region,
    selected: Option<NSRect>,
    picker: Picker,
    tool: Tool,
    drag: Option<Mark>,
    moving: Option<(NSPoint, NSRect)>,
    resizing: Option<resize::Drag>,
    erasing: bool,
    scanning: Option<Arc<recognize::Input>>,
    notice: Option<&'static str>,
    marks: History<Mark>,
    hover: Option<Tool>,
    styles: [Style; Tool::Copy as usize + 1],
    video: video::Options,
    slider: Option<NSRect>,
    bar_pos: Option<NSPoint>,
    grip: Option<NSPoint>,
    stamp_text: String,
    stamp_field: Option<Retained<NSTextField>>,
    editor: Option<(NSPoint, Retained<NSTextField>)>,
}
impl Selection {
    fn style(&self) -> Style {
        self.styles[self.tool as usize]
    }
    fn watermark(&self) -> Option<&Mark> {
        self.marks
            .items()
            .iter()
            .rev()
            .find(|m| m.tool == Tool::Watermark)
    }
    fn commit_stamp(&mut self) {
        let style = self.style();
        let changed = match self.watermark() {
            Some(m) => m.label != self.stamp_text || m.style != style,
            None => !self.stamp_text.trim().is_empty(),
        };
        if changed {
            self.marks.push(Mark::stamp(self.stamp_text.clone(), style))
        }
        self.tool = Tool::Select;
    }
    fn change_setting(&mut self, option: OptionItem) {
        let style = &mut self.styles[self.tool as usize];
        match option {
            OptionItem::Color(i) => style.ink = i,
            OptionItem::Variant(i, _) => style.variant = i,
            OptionItem::Size(i) => style.size = i,
            OptionItem::Brush(b) => style.brush = b,
            OptionItem::Video(item) => match item {
                VideoItem::Resolution(res) => self.video.resolution = res,
                VideoItem::Fps(fps) => self.video.fps = fps,
                VideoItem::SystemAudio => self.video.system_audio ^= true,
                VideoItem::Microphone => self.video.microphone ^= true,
                VideoItem::Cursor => self.video.cursor ^= true,
                VideoItem::Start => {
                    if let Some(r) = self.selected {
                        self.record(r, Recording::Video(self.video));
                    }
                }
            },
            _ => {}
        }
    }
    fn draw(&self, bounds: NSRect) {
        self.preview.drawInRect(bounds);
        color(0.02, 0.035, 0.06, 0.47).setFill();
        let bg = color(0.12, 0.13, 0.16, 0.94);
        let white = NSColor::whiteColor();
        let Some(r) = self.selected.or(self.picker.preview()) else {
            NSBezierPath::fillRect(bounds);
            let hint = "拖动框选   ·   空格选全屏   ·   Esc 取消";
            let label = rect(
                (bounds.size.width - 360.) / 2.,
                bounds.size.height - 100.,
                360.,
                40.,
            );
            pill(label, 12., &bg);
            text(hint, label, &white);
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
        if self.selected.is_some() {
            NSGraphicsContext::saveGraphicsState_class();
            NSBezierPath::bezierPathWithRect(r).addClip();
            let _ = annotation::draw_all(self, r, false);
            NSGraphicsContext::restoreGraphicsState_class();
        }
        let blue = toolbar::blue();
        blue.setStroke();
        let border = NSBezierPath::bezierPathWithRect(r);
        border.setLineWidth(1.6);
        border.stroke();
        if self.selected.is_none() {
            // A suggestion has no handles or toolbar. Any drag here must
            // still start a free crop, including drags from a window edge.
            let width = 344_f64.min(sw - 12.);
            let left = (r.mid().x - width / 2.).clamp(6., (sw - width - 6.).max(6.));
            let bottom = if y + h + 46. <= sh {
                y + h + 8.
            } else if y >= 46. {
                y - 40.
            } else {
                sh - 64.
            };
            let label = rect(left.round(), bottom, width, 32.);
            pill(label, 8., &bg);
            text(
                &format!(
                    "窗口  {:.0} × {:.0} px    ·    单击选中    ·    拖动框选",
                    w * self.area.scale,
                    h * self.area.scale
                ),
                label,
                &white,
            );
            return;
        }
        let label = toolbar::dimensions(self, r);
        pill(label, 6., &bg);
        text(
            &format!("{:.0} × {:.0} px", w * self.area.scale, h * self.area.scale),
            label,
            &white,
        );
        if self.drag.is_none() && self.moving.is_none() && self.resizing.is_none() && !self.erasing
        {
            for (_, p) in resize::handles(r) {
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
        if self.scanning.is_some() {
            return self.selected.and_then(|r| match toolbar::hit(self, r, p) {
                Some(toolbar::Hit::Button(Tool::Cancel)) => Some(Tool::Cancel),
                _ => None,
            });
        }
        self.notice = None;
        self.hover = None;
        if let Some(r) = self.selected {
            if let Some(hit) = toolbar::hit(self, r, p) {
                match hit {
                    toolbar::Hit::Button(tool) => return Some(tool),
                    toolbar::Hit::Choice(option) => self.change_setting(option),
                    toolbar::Hit::Slider(track) => {
                        self.slider = Some(track);
                        self.moved(p);
                    }
                    toolbar::Hit::Grip(grab) => self.grip = Some(grab),
                    toolbar::Hit::Gap => {}
                }
                return None;
            }
            if let Some(handle) = resize::hit(r, p) {
                self.resizing = Some(resize::Drag::new(handle, r, p));
                resize::set_cursor(handle);
                return None;
            }
            if self.tool == Tool::Watermark {
                self.commit_stamp();
                return None;
            }
            if inside(r, p) {
                let p = clamp(p, r);
                match self.tool {
                    Tool::Select if count == 2 => return Some(Tool::Copy),
                    Tool::Select | Tool::Video => {
                        self.moving = Some((p, r));
                        NSCursor::closedHandCursor().set();
                    }
                    Tool::Erase => {
                        self.erasing = true;
                        self.marks.remove_last_matching(|m| m.hit(p))
                    }
                    Tool::Text => {
                        let left = p.x.min((r.origin.x + r.size.width - 92.).max(r.origin.x));
                        let height = self.style().font_size() + 12.;
                        let bottom = (p.y - height * 0.65).clamp(
                            r.origin.y,
                            (r.origin.y + r.size.height - height).max(r.origin.y),
                        );
                        let width = (r.origin.x + r.size.width - left).clamp(92., 380.);
                        let field = NSTextField::textFieldWithString(ns_string!(""), main_thread());
                        field.setFrame(rect(left, bottom, width, height));
                        field.setFont(Some(&annotation::font(self.style())));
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
                    _ => self.drag = Some(Mark::new(self.tool, p, self.style())),
                }
                return None;
            }
        }
        if self.selected.is_none() {
            self.picker.track(p);
        }
        self.marks = History::default();
        self.selected = None;
        self.tool = Tool::Select;
        self.drag = Some(Mark::new(
            Tool::Select,
            clamp(p, self.area.rect),
            self.style(),
        ));
        None
    }
    fn moved(&mut self, p: NSPoint) {
        if let Some(track) = self.slider {
            let value = ((p.x - track.origin.x) * 100. / track.size.width)
                .round()
                .clamp(5., 100.);
            self.styles[self.tool as usize].percent = value as u8;
            return;
        }
        if let Some(grab) = self.grip {
            self.bar_pos = Some(NSPoint::new(p.x - grab.x, p.y - grab.y));
            return;
        }
        if self.erasing {
            if self.selected.is_some_and(|r| inside(r, p)) {
                self.marks.remove_last_matching(|m| m.hit(p))
            }
            return;
        }
        if let Some(drag) = self.resizing {
            self.selected = Some(drag.update(p, self.area.rect));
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
                if self.picker.still_clicking(mark.a, p) {
                    return;
                }
                mark.update(clamp(p, self.area.rect));
                self.selected = Some(between(mark.a, mark.b))
            } else if let Some(r) = self.selected {
                mark.update(clamp(p, r))
            }
        }
    }
    fn up(&mut self, p: NSPoint) -> Option<Tool> {
        if self.slider.is_some() || self.grip.is_some() {
            self.moved(p);
            self.slider = None;
            self.grip = None;
            return None;
        }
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
                Tool::Mosaic if mark.style.brush => true,
                Tool::Spotlight | Tool::Mosaic | Tool::Box | Tool::Oval => {
                    mark.a.x != mark.b.x && mark.a.y != mark.b.y
                }
                _ => mark.a != mark.b,
            };
            if valid {
                self.marks.push(mark)
            }
            return None;
        }
        if let Some(window) = self.picker.take() {
            self.selected = Some(window);
            return None;
        }
        let r = self.selected?;
        if r.size.width < 3. || r.size.height < 3. {
            self.selected = None;
            return None;
        }
        None
    }
    fn region(&self, r: NSRect) -> (Region, NSRect) {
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
        (area, frame)
    }
    fn record(&mut self, r: NSRect, mode: Recording) {
        if self.marks.items().iter().any(|m| m.tool != Tool::Watermark)
            || self.watermark().is_some_and(|m| !m.label.is_empty())
        {
            self.notice = Some("录制实时画面前，请先撤销所有标注");
            return;
        }
        if r.size.width < 32. || r.size.height < 48. {
            self.notice = Some("录制区域太小，请重新框选");
            return;
        }
        if let Recording::Video(options) = mode {
            options.save();
        }
        let (area, frame) = self.region(r);
        super::record(area, frame, mode)
    }
    fn apply(&mut self, tool: Tool) {
        if self.scanning.is_some() && tool != Tool::Cancel {
            return;
        }
        self.notice = None;
        if tool == Tool::Cancel {
            return super::cancel();
        }
        if self.drag.is_some() || self.moving.is_some() || self.resizing.is_some() || self.erasing {
            return;
        }
        if self.selected.is_none() && matches!(tool, Tool::Copy | Tool::Save) {
            self.selected = self.picker.take();
        }
        let Some(r) = self.selected else { return };
        if self.tool == Tool::Watermark {
            self.commit_stamp();
            if tool == Tool::Watermark {
                return;
            }
        }
        match tool {
            Tool::Watermark => {
                self.stamp_text = self
                    .watermark()
                    .map(|m| m.label.clone())
                    .unwrap_or_default();
                if let Some(style) = self.watermark().map(|m| m.style) {
                    self.styles[Tool::Watermark as usize] = style;
                }
                self.tool = Tool::Watermark;
            }
            Tool::Undo => self.marks.undo(),
            Tool::Redo => self.marks.redo(),
            Tool::Scroll => self.record(r, Recording::Scroll),
            Tool::Gif => self.record(r, Recording::Gif),
            Tool::Copy | Tool::Pin | Tool::Save | Tool::Ocr | Tool::Qr => {
                let (area, frame) = self.region(r);
                let px = |v: f64| (v * area.scale).round() as usize;
                let region = [
                    px(area.rect.origin.x),
                    px(area.rect.origin.y),
                    px(r.size.width),
                    px(r.size.height),
                ];
                let scanning = matches!(tool, Tool::Ocr | Tool::Qr);
                if scanning && self.marks.items().is_empty() {
                    let source = self.source.clone();
                    return recognize::start(self, tool, source, region);
                }
                let [x, y, w, h] = region;
                let image = self.source.crop(x, y, w, h);
                match annotation::flatten(self, r, image) {
                    Ok(image) if scanning => {
                        let region = [0, 0, image.width, image.height];
                        recognize::start(self, tool, Arc::new(image), region)
                    }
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
    unsafe impl NSObjectProtocol for Canvas {}
    unsafe impl NSControlTextEditingDelegate for Canvas {
        #[unsafe(method(controlTextDidChange:))]
        fn changed(&self,_:&NSNotification){
            self.read_stamp();
        }
    }
    unsafe impl NSTextFieldDelegate for Canvas {}
    impl Canvas {
        #[unsafe(method(acceptStamp:))]
        fn accept_stamp(&self,_:&NSTextField){
            self.read_stamp();
            if self.ivars().try_borrow().is_ok_and(|s|s.tool==Tool::Watermark) {
                self.respond(Some(Tool::Watermark));
            }
        }
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts(&self)->bool{true}
        #[unsafe(method(acceptsFirstMouse:))]
        fn first(&self,_:*mut NSEvent)->bool{true}
        #[unsafe(method(cursorUpdate:))]
        fn cursor(&self,e:&NSEvent){self.update_pointer(e.locationInWindow())}
        #[unsafe(method(drawRect:))]
        fn draw(&self,_:NSRect){
            if let Ok(s)=self.ivars().try_borrow(){s.draw(self.bounds())}
        }
        #[unsafe(method(mouseDown:))]
        fn down(&self,e:&NSEvent){
            // Starting a movie from the submenu dismisses the selection.
            let _window = self.window();
            self.finish_text(true);
            self.read_stamp();
            let action=self.ivars().borrow_mut().down(e.locationInWindow(),e.clickCount(),self);
            self.respond(action)
        }
        #[unsafe(method(acceptText:))]
        fn accept_text(&self,_:&NSTextField){self.finish_text(true)}
        #[unsafe(method(cancelOperation:))]
        fn cancel_text(&self,_:*mut AnyObject){
            self.finish_text(false);
            if self.ivars().try_borrow().is_ok_and(|s|s.tool==Tool::Watermark) {
                self.ivars().borrow_mut().tool=Tool::Select;
                self.sync_stamp();
                self.setNeedsDisplay(true);
            }
        }
        #[unsafe(method(mouseMoved:))]
        fn hover(&self,e:&NSEvent){self.update_pointer(e.locationInWindow())}
        #[unsafe(method(mouseDragged:))]
        fn moved(&self,e:&NSEvent){
            self.ivars().borrow_mut().moved(e.locationInWindow());
            self.update_pointer(e.locationInWindow());
            self.sync_stamp();
            self.setNeedsDisplay(true)
        }
        #[unsafe(method(mouseUp:))]
        fn up(&self,e:&NSEvent){
            let action=self.ivars().borrow_mut().up(e.locationInWindow());
            self.respond(action);
            self.update_pointer(e.locationInWindow())
        }
        #[unsafe(method(rightMouseDown:))]
        fn right(&self,_:&NSEvent){self.respond(Some(Tool::Cancel))}
        #[unsafe(method(keyDown:))]
        fn key(&self,e:&NSEvent){
            if self.ivars().borrow().scanning.is_some() && e.keyCode()!=53 {return}
            let cmd=e.modifierFlags().contains(NSEventModifierFlags::Command);
            let action=match e.keyCode(){
                53=>Tool::Cancel,36|76=>Tool::Copy,
                8 if cmd=>Tool::Copy,1 if cmd=>Tool::Save,
                6 if cmd && e.modifierFlags().contains(NSEventModifierFlags::Shift)=>Tool::Redo,
                6 if cmd=>Tool::Undo,
                49=>{
                    {
                        let mut s=self.ivars().borrow_mut();
                        if s.drag.is_some()||s.resizing.is_some()||s.moving.is_some(){return}
                        s.picker.take();
                        s.selected=Some(s.area.rect);
                    }
                    self.sync_stamp();
                    if let Some(w)=self.window(){self.update_pointer(w.mouseLocationOutsideOfEventStream())}
                    self.setNeedsDisplay(true);return
                }
                _=>return
            };
            self.respond(Some(action))
        }
    }
);
impl Canvas {
    fn update_pointer(&self, p: NSPoint) {
        let Ok(mut s) = self.ivars().try_borrow_mut() else {
            return;
        };
        if let Some(drag) = s.resizing {
            resize::set_cursor(drag.handle);
            return;
        }
        if s.moving.is_some() {
            NSCursor::closedHandCursor().set();
            return;
        }
        if s.drag.is_some() || s.erasing {
            NSCursor::crosshairCursor().set();
            return;
        }
        let Some(r) = s.selected else {
            if s.picker.track(p) {
                self.setNeedsDisplay(true);
            }
            NSCursor::crosshairCursor().set();
            return;
        };
        if s.grip.is_some() || s.slider.is_some() {
            NSCursor::arrowCursor().set();
            return;
        }
        let hovered = toolbar::hit(&s, r, p);
        if hovered.is_some() || s.scanning.is_some() {
            NSCursor::arrowCursor().set();
        } else if let Some(handle) = resize::hit(r, p) {
            resize::set_cursor(handle);
        } else if matches!(s.tool, Tool::Select | Tool::Video) && inside(r, p) {
            NSCursor::openHandCursor().set();
        } else {
            NSCursor::crosshairCursor().set();
        }
        let next = match hovered {
            Some(toolbar::Hit::Button(tool)) => Some(tool),
            _ => None,
        };
        if s.hover != next {
            s.hover = next;
            self.setNeedsDisplay(true);
        }
    }
    fn read_stamp(&self) {
        let Ok(mut s) = self.ivars().try_borrow_mut() else {
            return;
        };
        if let Some(field) = s.stamp_field.as_ref() {
            let raw = field.stringValue().to_string();
            s.stamp_text = raw.chars().filter(|c| !c.is_control()).take(16).collect();
            self.setNeedsDisplay(true);
        }
    }
    fn sync_stamp(&self) {
        let (frame, field) = {
            let s = self.ivars().borrow();
            (toolbar::field_rect(&s), s.stamp_field.clone())
        };
        match (frame, field) {
            (Some(frame), Some(field)) => field.setFrame(frame),
            (Some(frame), None) => {
                let text = self.ivars().borrow().stamp_text.clone();
                let field =
                    NSTextField::textFieldWithString(&NSString::from_str(&text), main_thread());
                field.setFrame(frame);
                field.setFont(Some(&NSFont::systemFontOfSize(13.)));
                field.setPlaceholderString(Some(ns_string!("水印文字，最多 16 字")));
                unsafe {
                    field.setTarget(Some(self));
                    field.setDelegate(Some(objc2::runtime::ProtocolObject::from_ref(self)));
                    field.setAction(Some(objc2::sel!(acceptStamp:)));
                }
                self.ivars().borrow_mut().stamp_field = Some(field.clone());
                self.addSubview(&field);
                if let Some(w) = self.window() {
                    w.makeFirstResponder(Some(&field));
                }
            }
            (None, Some(field)) => {
                self.ivars().borrow_mut().stamp_field = None;
                unsafe {
                    field.setDelegate(None);
                    field.setTarget(None);
                    field.setAction(None);
                }
                if let Some(w) = self.window() {
                    w.makeFirstResponder(Some(self));
                }
                field.removeFromSuperview();
            }
            _ => {}
        }
    }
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
            let style = s.style();
            s.marks.push(Mark::label(p, value, style));
        }
        self.setNeedsDisplay(true);
    }
    fn respond(&self, tool: Option<Tool>) {
        let _window = self.window();
        self.setNeedsDisplay(true);
        if let Some(tool) = tool {
            self.ivars().borrow_mut().apply(tool)
        }
        self.sync_stamp();
    }
}
pub fn select(
    source: Image,
    area: Region,
    frame: NSRect,
    picker: Picker,
) -> Result<Retained<Panel>> {
    let source = Arc::new(source);
    let preview = bitmap(source.clone())?;
    let panel = Panel::make(frame, NSPopUpMenuWindowLevel);
    let state = Selection {
        source,
        preview,
        screen: frame,
        area,
        selected: None,
        picker,
        tool: Tool::Select,
        drag: None,
        moving: None,
        resizing: None,
        erasing: false,
        scanning: None,
        notice: None,
        marks: History::default(),
        hover: None,
        styles: Style::defaults(),
        video: video::Options::load(),
        slider: None,
        bar_pos: None,
        grip: None,
        stamp_text: String::new(),
        stamp_field: None,
        editor: None,
    };
    let view = Canvas::alloc(main_thread()).set_ivars(RefCell::new(state));
    let view: Retained<Canvas> = unsafe { msg_send![super(view),initWithFrame:area.rect] };
    panel.setContentView(Some(&view));
    panel.setAcceptsMouseMovedEvents(true);
    let opts = NSTrackingAreaOptions::MouseMoved
        | NSTrackingAreaOptions::CursorUpdate
        | NSTrackingAreaOptions::InVisibleRect
        | NSTrackingAreaOptions::ActiveInKeyWindow;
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
    view.update_pointer(panel.mouseLocationOutsideOfEventStream());
    Ok(panel)
}
// All pins float, drag and resize. There is no second pin state to manage.
define_class!(
    #[unsafe(super=NSView)]
    #[thread_kind=MainThreadOnly]
    #[name="SnaploomPinView"]
    #[ivars=(Retained<NSImage>,Cell<Option<NSPoint>>)]
    struct Pin;
    impl Pin {
        #[unsafe(method(drawRect:))]
        fn draw(&self,_:NSRect){self.ivars().0.drawInRect(self.bounds())}
        #[unsafe(method(acceptsFirstMouse:))]
        fn first(&self,_:*mut NSEvent)->bool{true}
        #[unsafe(method(mouseDown:))]
        fn down(&self,e:&NSEvent){
            if e.clickCount() >= 2 {self.close_pin();return}
            self.ivars().1.set(Some(e.locationInWindow()));
            if let Some(w)=self.window(){w.orderFrontRegardless()}
        }
        #[unsafe(method(mouseDragged:))]
        fn drag(&self,_:&NSEvent){
            let Some(offset)=self.ivars().1.get() else{return};
            let Some(w)=self.window() else{return};
            let mouse=NSEvent::mouseLocation();
            w.setFrameOrigin(NSPoint::new(mouse.x-offset.x,mouse.y-offset.y));
        }
        #[unsafe(method(mouseUp:))]
        fn up(&self,_:&NSEvent){self.ivars().1.set(None)}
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
                    .retain(|pin| !std::ptr::eq(pin as &NSWindow, &*window))
            });
        }
    }
}

pub fn pin(image: Retained<NSImage>, frame: NSRect) {
    let window = Panel::make(frame, NSFloatingWindowLevel + 1);
    window.setHasShadow(true);
    window.setMovable(true);
    window.setMovableByWindowBackground(false);
    let state = (image, Cell::new(None));
    let view = Pin::alloc(main_thread()).set_ivars(state);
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
            let c=if *self.ivars(){color(1.,0.25,0.18,1.)}else{toolbar::blue()};
            c.setStroke();
            let path=NSBezierPath::bezierPathWithRect(rect(1.,1.,r.size.width-2.,r.size.height-2.));
            path.setLineWidth(2.);
            path.stroke();
        }
    }
);
pub fn indicator(frame: NSRect, recording: bool) -> Retained<Panel> {
    let (w, h) = (frame.size.width + 4., frame.size.height + 4.);
    let panel = Panel::make(
        rect(frame.origin.x - 2., frame.origin.y - 2., w, h),
        NSStatusWindowLevel,
    );
    panel.setIgnoresMouseEvents(true);
    let view = Border::alloc(main_thread()).set_ivars(recording);
    let view: Retained<Border> = unsafe { msg_send![super(view),initWithFrame:rect(0.,0.,w,h)] };
    panel.setContentView(Some(&view));
    panel.orderFrontRegardless();
    panel
}
