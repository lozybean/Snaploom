use super::*;
use objc2_core_graphics::{CGContext, CGLineCap, CGLineJoin};
use toolbar::Style;

struct Frost {
    rect: NSRect,
    grid: Mosaic,
    preview: Option<Retained<NSImage>>,
}

pub(super) struct Mark {
    pub tool: Tool,
    pub a: NSPoint,
    pub b: NSPoint,
    pub style: Style,
    points: Vec<NSPoint>,
    pub label: String,
    frost: RefCell<Option<Frost>>,
}

fn distance(p: NSPoint, a: NSPoint, b: NSPoint) -> f64 {
    let (x, y) = (b.x - a.x, b.y - a.y);
    let t = (((p.x - a.x) * x + (p.y - a.y) * y) / (x * x + y * y).max(0.001)).clamp(0., 1.);
    (p.x - a.x - t * x).hypot(p.y - a.y - t * y)
}

fn type_style(style: Style) -> Retained<NSDictionary<NSString, AnyObject>> {
    let font = font(style);
    let color = toolbar::ink(style.ink, style.alpha());
    unsafe {
        NSDictionary::from_slices(
            &[NSFontAttributeName, NSForegroundColorAttributeName],
            &[&*font as &AnyObject, &color],
        )
    }
}
pub(super) fn font(style: Style) -> Retained<NSFont> {
    if style.variant == 1 {
        NSFont::boldSystemFontOfSize(style.font_size())
    } else {
        NSFont::systemFontOfSize(style.font_size())
    }
}
impl Mark {
    pub fn stamp(value: String, style: Style) -> Self {
        let mut m = Self::new(Tool::Watermark, NSPoint::new(0., 0.), style);
        m.label = value;
        m
    }
    pub fn new(tool: Tool, p: NSPoint, style: Style) -> Self {
        Self {
            tool,
            a: p,
            b: p,
            style,
            points: vec![p],
            label: String::new(),
            frost: RefCell::new(None),
        }
    }

    pub fn label(p: NSPoint, value: String, style: Style) -> Self {
        let mut mark = Self::new(Tool::Text, p, style);
        let size =
            unsafe { NSString::from_str(&value).sizeWithAttributes(Some(&type_style(style))) };
        mark.b = NSPoint::new(p.x + size.width, p.y + size.height);
        mark.label = value;
        mark
    }

    pub fn update(&mut self, p: NSPoint) {
        if self.b == p {
            return;
        }
        self.b = p;
        self.frost.take();
        if matches!(self.tool, Tool::Pen | Tool::Highlighter) || self.is_brush() {
            self.points.push(p)
        }
    }

    pub fn shift(&mut self, dx: f64, dy: f64) {
        for p in self.points.iter_mut().chain([&mut self.a, &mut self.b]) {
            p.x += dx;
            p.y += dy;
        }
        self.frost.take();
    }

    fn is_brush(&self) -> bool {
        self.tool == Tool::Mosaic && self.style.brush
    }
    fn stroke_hit(&self, p: NSPoint) -> bool {
        let radius = (self.style.width(self.tool) / 2.).max(6.);
        self.points
            .windows(2)
            .any(|pair| distance(p, pair[0], pair[1]) <= radius)
            || distance(p, self.a, self.a) <= radius
    }
    pub fn hit(&self, p: NSPoint) -> bool {
        let r = between(self.a, self.b);
        match self.tool {
            Tool::Watermark => false,
            Tool::Spotlight => inside(r, p),
            Tool::Box if self.style.variant == 2 => inside(r, p),
            Tool::Box => {
                let (x, y) = (p.x - r.origin.x, p.y - r.origin.y);
                let (w, h) = (r.size.width, r.size.height);
                x >= -6.
                    && y >= -6.
                    && x <= w + 6.
                    && y <= h + 6.
                    && x.min(y).min(w - x).min(h - y) <= 6.
            }
            Tool::Oval => {
                let (a, b) = (r.size.width / 2., r.size.height / 2.);
                let (x, y) = (p.x - r.origin.x - a, p.y - r.origin.y - b);
                let d = (x / a.max(1.)).hypot(y / b.max(1.));
                (self.style.variant == 2 && d <= 1.) || (d - 1.).abs() * a.min(b) <= 6.
            }
            Tool::Mosaic if self.is_brush() => self.stroke_hit(p),
            Tool::Mosaic | Tool::Text => inside(r, p),
            Tool::Pen | Tool::Highlighter => self.stroke_hit(p),
            _ => distance(p, self.a, self.b) <= 6.,
        }
    }

    fn mask_rect(&self, r: NSRect) -> NSRect {
        if !self.is_brush() {
            return r;
        }
        let mut lo = self.a;
        let mut hi = self.a;
        for p in &self.points {
            lo.x = lo.x.min(p.x);
            lo.y = lo.y.min(p.y);
            hi.x = hi.x.max(p.x);
            hi.y = hi.y.max(p.y);
        }
        let radius = self.style.width(self.tool) / 2.;
        rect(
            lo.x - radius,
            lo.y - radius,
            hi.x - lo.x + 2. * radius,
            hi.y - lo.y + 2. * radius,
        )
    }

    fn clip_brush(&self) -> Result<()> {
        let cg = NSGraphicsContext::currentContext()
            .ok_or("无法绘制涂抹区域")?
            .CGContext();
        let c = Some(&*cg);
        CGContext::begin_path(c);
        CGContext::set_line_cap(c, CGLineCap::Round);
        CGContext::set_line_join(c, CGLineJoin::Round);
        CGContext::set_line_width(c, self.style.width(self.tool));
        CGContext::move_to_point(c, self.a.x, self.a.y);
        for p in self.points.iter().skip(1) {
            CGContext::add_line_to_point(c, p.x, p.y)
        }
        if self.points.len() == 1 {
            CGContext::add_line_to_point(c, self.a.x + 0.1, self.a.y)
        }
        CGContext::replace_path_with_stroked_path(c);
        CGContext::clip(c);
        Ok(())
    }

    pub fn draw(&self, s: &Selection, export: bool) -> Result<()> {
        let r = between(self.a, self.b);
        let ink = toolbar::ink(self.style.ink, self.style.alpha());
        let path = match self.tool {
            Tool::Mosaic => {
                let Some(selection) = s.selected else {
                    return Ok(());
                };
                // Resizing can clip a mark. Average only pixels still inside
                // the crop, even when the crop was subsequently moved.
                let extent = self.mask_rect(r);
                let r = between(
                    clamp(extent.origin, selection),
                    clamp(extent.max(), selection),
                );
                if r.is_empty() {
                    return Ok(());
                }
                let mut cached = self.frost.borrow_mut();
                if cached.as_ref().is_none_or(|layer| layer.rect != r) {
                    let scale = s.area.scale;
                    let px = |n: f64| (n * scale).round() as usize;
                    let grid = Mosaic::effect(
                        &s.source,
                        [
                            px(r.origin.x),
                            px(s.screen.size.height - r.max().y),
                            px(r.size.width),
                            px(r.size.height),
                        ],
                        scale,
                        self.style.percent,
                        self.style.variant == 1,
                    )
                    .ok_or("无法生成马赛克")?;
                    let preview = bitmap(&grid.preview()).ok();
                    *cached = Some(Frost {
                        rect: r,
                        grid,
                        preview,
                    });
                }
                if let Some(layer) = cached.as_ref() {
                    let full;
                    let image = if export {
                        let (width, height) = layer.grid.size();
                        let mut patch = Image {
                            width,
                            height,
                            rgb: vec![0; width * height * 3],
                        };
                        layer.grid.paint(&mut patch, 0, 0);
                        full = bitmap(&patch)?;
                        Some(&full)
                    } else {
                        layer.preview.as_ref()
                    };
                    NSGraphicsContext::saveGraphicsState_class();
                    let clip = if self.is_brush() {
                        self.clip_brush()
                    } else {
                        Ok(())
                    };
                    if clip.is_ok() {
                        if let Some(img) = image {
                            img.drawInRect(r)
                        } else {
                            NSColor::lightGrayColor().setFill();
                            NSBezierPath::fillRect(r);
                        }
                    }
                    NSGraphicsContext::restoreGraphicsState_class();
                    clip?;
                }
                return Ok(());
            }
            Tool::Text => {
                unsafe {
                    NSString::from_str(&self.label)
                        .drawAtPoint_withAttributes(self.a, Some(&type_style(self.style)))
                }
                return Ok(());
            }
            Tool::Box => NSBezierPath::bezierPathWithRect(r),
            Tool::Oval => NSBezierPath::bezierPathWithOvalInRect(r),
            Tool::Line | Tool::Arrow => {
                let path = NSBezierPath::bezierPath();
                let (a, b) = (self.a, self.b);
                path.moveToPoint(a);
                path.lineToPoint(b);
                if self.tool == Tool::Arrow {
                    let head = |a: NSPoint, b: NSPoint| {
                        let angle = (a.y - b.y).atan2(a.x - b.x);
                        let len = (a.x - b.x)
                            .hypot(a.y - b.y)
                            .min(8. + self.style.width(self.tool) * 2.);
                        for turn in [-0.48, 0.48] {
                            let v = angle + turn;
                            path.moveToPoint(b);
                            path.lineToPoint(NSPoint::new(
                                b.x + len * v.cos(),
                                b.y + len * v.sin(),
                            ));
                        }
                    };
                    head(a, b);
                    if self.style.variant == 1 {
                        head(b, a)
                    }
                }
                path
            }
            Tool::Pen | Tool::Highlighter => {
                let path = NSBezierPath::bezierPath();
                path.moveToPoint(self.a);
                for &point in self.points.iter().skip(1) {
                    path.lineToPoint(point)
                }
                if self.points.len() == 1 {
                    path.lineToPoint(NSPoint::new(self.a.x + 0.1, self.a.y))
                }
                path
            }
            _ => return Ok(()),
        };
        if matches!(self.tool, Tool::Box | Tool::Oval) && self.style.variant == 2 {
            ink.setFill();
            path.fill();
            return Ok(());
        }
        if matches!(self.tool, Tool::Box | Tool::Oval | Tool::Line) && self.style.variant == 1 {
            let dash = [8., 6.];
            unsafe { path.setLineDash_count_phase(dash.as_ptr(), 2, 0.) }
        }
        ink.setStroke();
        path.setLineWidth(self.style.width(self.tool));
        path.setLineCapStyle(NSLineCapStyle::Round);
        path.setLineJoinStyle(NSLineJoinStyle::Round);
        path.stroke();
        Ok(())
    }
}

// Intersect inverse clips, so that even overlapping highlights stay clear.
fn spotlight(s: &Selection, r: NSRect) {
    let regions = || {
        s.marks
            .items()
            .iter()
            .chain(s.drag.iter())
            .filter(|m| m.tool == Tool::Spotlight && m.a.x != m.b.x && m.a.y != m.b.y)
    };
    let Some(_) = regions().next() else {
        return;
    };
    NSGraphicsContext::saveGraphicsState_class();
    for m in regions() {
        let hole = between(m.a, m.b);
        let p = NSBezierPath::bezierPathWithRect(r);
        match m.style.variant {
            0 => p.appendBezierPathWithRect(hole),
            1 => p.appendBezierPathWithOvalInRect(hole),
            _ => p.appendBezierPathWithRoundedRect_xRadius_yRadius(hole, 8., 8.),
        }
        p.setWindingRule(NSWindingRule::EvenOdd);
        p.addClip();
    }
    color(0., 0., 0., s.styles[Tool::Spotlight as usize].alpha()).setFill();
    NSBezierPath::fillRect(r);
    NSGraphicsContext::restoreGraphicsState_class();
}

fn stamp(r: NSRect, label: &str, style: Style) -> Result<()> {
    if label.trim().is_empty() {
        return Ok(());
    }
    let context = NSGraphicsContext::currentContext().ok_or("无法绘制水印")?;
    let cg = context.CGContext();
    let string = NSString::from_str(label);
    let attrs = type_style(style);
    let size = unsafe { string.sizeWithAttributes(Some(&attrs)) };
    let radius = r.size.width.hypot(r.size.height) * 0.5;
    let step = (size.width + 64.).max(144.);
    let nx = (radius / step).ceil() as i32;
    let ny = (radius / 92.).ceil() as i32;
    NSGraphicsContext::saveGraphicsState_class();
    CGContext::translate_ctm(Some(&cg), r.mid().x, r.mid().y);
    CGContext::rotate_ctm(Some(&cg), std::f64::consts::PI / 6.);
    for row in -ny..=ny {
        for col in -nx..=nx {
            let x = (col as f64 + (row & 1) as f64 * 0.5) * step - size.width / 2.;
            let y = row as f64 * 92. - size.height / 2.;
            unsafe { string.drawAtPoint_withAttributes(NSPoint::new(x, y), Some(&attrs)) }
        }
    }
    NSGraphicsContext::restoreGraphicsState_class();
    Ok(())
}

pub(super) fn draw_all(s: &Selection, r: NSRect, export: bool) -> Result<()> {
    for m in s.marks.items().iter().chain(s.drag.iter()) {
        m.draw(s, export)?
    }
    spotlight(s, r);
    if s.tool == Tool::Watermark {
        stamp(r, &s.stamp_text, s.style())?;
    } else if let Some(m) = s.watermark() {
        stamp(r, &m.label, m.style)?;
    }
    Ok(())
}

// Render only the crop. The preview and saved image share all path, text
// and color code, while handles, toolbar and dimming stay on the canvas.
pub(super) fn flatten(s: &Selection, selection: NSRect, mut image: Image) -> Result<Image> {
    if s.marks.items().is_empty() {
        return Ok(image);
    }
    let (w, h) = (image.width as isize, image.height as isize);
    if w == 0 || h == 0 {
        return Err("选区无效".into());
    }
    // AppKit allocates the owned, non-planar premultiplied RGBA bitmap.
    let rep=unsafe{
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),std::ptr::null_mut(),w,h,8,4,true,false,NSDeviceRGBColorSpace,w*4,32)
    }.ok_or("无法分配标注图像")?;
    let data = rep.bitmapData();
    if data.is_null() {
        return Err("无法读取标注图像".into());
    }
    let len = image.width * image.height * 4;
    // Do not keep a Rust slice alive while AppKit draws into this buffer.
    for (pixel, rgb) in unsafe { std::slice::from_raw_parts_mut(data, len) }
        .chunks_exact_mut(4)
        .zip(image.rgb.chunks_exact(3))
    {
        pixel[..3].copy_from_slice(rgb);
        pixel[3] = 255;
    }
    let context =
        NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep).ok_or("无法创建标注画布")?;
    let previous = NSGraphicsContext::currentContext();
    NSGraphicsContext::setCurrentContext(Some(&context));
    let cg = context.CGContext();
    CGContext::scale_ctm(Some(&cg), s.area.scale, s.area.scale);
    CGContext::translate_ctm(Some(&cg), -selection.origin.x, -selection.origin.y);
    let result = draw_all(s, selection, true);
    CGContext::flush(Some(&cg));
    NSGraphicsContext::setCurrentContext(previous.as_deref());
    result?;
    for (pixel, rgb) in unsafe { std::slice::from_raw_parts(data, len) }
        .chunks_exact(4)
        .zip(image.rgb.chunks_exact_mut(3))
    {
        rgb.copy_from_slice(&pixel[..3])
    }
    Ok(image)
}
