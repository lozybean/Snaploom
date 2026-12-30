use super::*;
use objc2_core_graphics::CGContext;

struct Frost {
    rect: NSRect,
    grid: Mosaic,
    preview: Option<Retained<NSImage>>,
}

pub(super) struct Mark {
    pub tool: Tool,
    pub a: NSPoint,
    pub b: NSPoint,
    pub ink: usize,
    points: Vec<NSPoint>,
    label: String,
    frost: RefCell<Option<Frost>>,
}

fn distance(p: NSPoint, a: NSPoint, b: NSPoint) -> f64 {
    let (x, y) = (b.x - a.x, b.y - a.y);
    let t = (((p.x - a.x) * x + (p.y - a.y) * y) / (x * x + y * y).max(0.001)).clamp(0., 1.);
    (p.x - a.x - t * x).hypot(p.y - a.y - t * y)
}

fn type_style(ink: usize) -> Retained<NSDictionary<NSString, AnyObject>> {
    let font = NSFont::boldSystemFontOfSize(19.);
    let color = toolbar::ink(ink, 1.);
    unsafe {
        NSDictionary::from_slices(
            &[NSFontAttributeName, NSForegroundColorAttributeName],
            &[&*font as &AnyObject, &color],
        )
    }
}
impl Mark {
    pub fn new(tool: Tool, p: NSPoint, ink: usize) -> Self {
        Self {
            tool,
            a: p,
            b: p,
            ink,
            points: vec![p],
            label: String::new(),
            frost: RefCell::new(None),
        }
    }

    pub fn label(p: NSPoint, value: String, ink: usize) -> Self {
        let mut mark = Self::new(Tool::Text, p, ink);
        let size = unsafe { NSString::from_str(&value).sizeWithAttributes(Some(&type_style(ink))) };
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
        if matches!(self.tool, Tool::Pen | Tool::Highlighter) {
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

    pub fn hit(&self, p: NSPoint) -> bool {
        let r = between(self.a, self.b);
        match self.tool {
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
                ((x / a.max(1.)).hypot(y / b.max(1.)) - 1.).abs() * a.min(b) <= 6.
            }
            Tool::Mosaic | Tool::Text => inside(r, p),
            Tool::Pen | Tool::Highlighter => {
                self.points
                    .windows(2)
                    .any(|pair| distance(p, pair[0], pair[1]) <= 9.)
                    || distance(p, self.a, self.a) <= 6.
            }
            _ => distance(p, self.a, self.b) <= 6.,
        }
    }

    pub fn draw(&self, s: &Selection, export: bool) -> Result<()> {
        let r = between(self.a, self.b);
        let marker = self.tool == Tool::Highlighter;
        let ink = toolbar::ink(self.ink, if marker { 0.42 } else { 1. });
        let path = match self.tool {
            Tool::Mosaic => {
                let Some(selection) = s.selected else {
                    return Ok(());
                };
                // Resizing can clip a mark. Average only pixels still inside
                // the crop, even when the crop was subsequently moved.
                let r = between(clamp(self.a, selection), clamp(self.b, selection));
                if r.is_empty() {
                    return Ok(());
                }
                let mut cached = self.frost.borrow_mut();
                if cached.as_ref().is_none_or(|layer| layer.rect != r) {
                    let scale = s.area.scale;
                    let px = |n: f64| (n * scale).round() as usize;
                    let grid = Mosaic::sample(
                        &s.source,
                        px(r.origin.x),
                        px(s.screen.size.height - r.origin.y - r.size.height),
                        px(r.size.width),
                        px(r.size.height),
                        scale,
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
                    if export {
                        let (width, height) = layer.grid.size();
                        let mut patch = Image {
                            width,
                            height,
                            rgb: vec![0; 3 * width * height],
                        };
                        layer.grid.paint(&mut patch, 0, 0);
                        bitmap(&patch)?.drawInRect(r);
                    } else if let Some(preview) = &layer.preview {
                        preview.drawInRect(r);
                    } else {
                        NSColor::lightGrayColor().setFill();
                        NSBezierPath::fillRect(r);
                    }
                }
                return Ok(());
            }
            Tool::Text => {
                unsafe {
                    NSString::from_str(&self.label)
                        .drawAtPoint_withAttributes(self.a, Some(&type_style(self.ink)))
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
                    let angle = (a.y - b.y).atan2(a.x - b.x);
                    let len = (a.x - b.x).hypot(a.y - b.y).min(13.);
                    for turn in [-0.48, 0.48] {
                        let v = angle + turn;
                        path.moveToPoint(b);
                        path.lineToPoint(NSPoint::new(b.x + len * v.cos(), b.y + len * v.sin()));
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
        ink.setStroke();
        path.setLineWidth(if marker { 15. } else { 3. });
        path.setLineCapStyle(NSLineCapStyle::Round);
        path.setLineJoinStyle(NSLineJoinStyle::Round);
        path.stroke();
        Ok(())
    }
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
    let result = s
        .marks
        .items()
        .iter()
        .try_for_each(|mark| mark.draw(s, true));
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
