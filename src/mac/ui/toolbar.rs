use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Box,
    Oval,
    Line,
    Arrow,
    Pen,
    Highlighter,
    Mosaic,
    Text,
    Erase,
    Undo,
    Redo,
    Scroll,
    Gif,
    Cancel,
    Float,
    Pin,
    Save,
    Copy,
}
use Tool::*;

const BUTTONS: [(Tool, &str); 18] = [
    (Box, "矩形  R"),
    (Oval, "椭圆  O"),
    (Line, "直线  I"),
    (Arrow, "箭头  A"),
    (Pen, "画笔  B"),
    (Highlighter, "荧光笔  H"),
    (Mosaic, "柔化马赛克  M"),
    (Text, "文字  T"),
    (Erase, "橡皮擦  E"),
    (Undo, "撤销  ⌘Z"),
    (Redo, "重做  ⇧⌘Z"),
    (Scroll, "滚动长截图  L"),
    (Gif, "录制 GIF  G"),
    (Cancel, "取消  Esc"),
    (Float, "可移动贴图  P"),
    (Pin, "固定到屏幕  F"),
    (Save, "保存并复制  S"),
    (Copy, "复制  ↩"),
];
pub(super) const PALETTE: [[u8; 3]; 6] = [
    [245, 66, 67],
    [255, 201, 24],
    [31, 183, 112],
    [44, 121, 255],
    [27, 32, 41],
    [255, 255, 255],
];
pub(super) fn ink(index: usize, alpha: f64) -> Retained<NSColor> {
    let [r, g, b] = PALETTE[index];
    color(r as f64 / 255., g as f64 / 255., b as f64 / 255., alpha)
}
pub(super) fn blue() -> Retained<NSColor> {
    color(0.2, 0.45, 0.99, 1.)
}

fn separator(t: Tool) -> bool {
    matches!(t, Undo | Scroll | Cancel | Save)
}
fn bar(s: &Selection, r: NSRect) -> NSRect {
    let screen = s.screen.size;
    let width = (32. * BUTTONS.len() as f64 + 4. * 9. + 12.).min(screen.width - 8.);
    let x = (r.origin.x + r.size.width - width).clamp(4., screen.width - 4. - width);
    let y = if r.origin.y >= 52. {
        r.origin.y - 48.
    } else if r.origin.y + r.size.height + 52. < screen.height {
        r.origin.y + r.size.height + 8.
    } else {
        8.
    };
    rect(x, y, width, 40.)
}

pub(super) fn dimensions(s: &Selection, r: NSRect) -> NSRect {
    let screen = s.screen.size;
    let top = r.origin.y + r.size.height;
    let tray = bar(s, r);
    let mut x = r.origin.x.min(screen.width - 140.);
    let mut y = (top + 7.).min(screen.height - 32.);
    // A crop against the bottom edge places the controls above it.
    // Keep its dimensions legible, including for very narrow crops.
    if tray.origin.y >= top && x + 140. > tray.origin.x {
        if tray.origin.x >= 146. {
            x = tray.origin.x - 144.;
        } else if r.origin.y >= 38. {
            y = r.origin.y - 34.;
        } else if top >= 38. {
            y = top - 34.;
        } else {
            y = tray.origin.y + 86.;
        }
    }
    rect(x, y, 136., 26.)
}
fn cells(bar: NSRect) -> impl Iterator<Item = (Tool, &'static str, NSRect)> {
    let mut x = bar.origin.x + 6.;
    let step = (bar.size.width - 48.) / BUTTONS.len() as f64;
    BUTTONS.into_iter().map(move |(tool, name)| {
        if separator(tool) {
            x += 9.
        }
        let cell = rect(x, bar.origin.y + 4., step, 32.);
        x += step;
        (tool, name, cell)
    })
}
fn palette(s: &Selection, r: NSRect) -> Option<NSRect> {
    if !matches!(s.tool, Box | Oval | Line | Arrow | Pen | Highlighter | Text) {
        return None;
    }
    let bar = bar(s, r);
    let y = if bar.origin.y >= 45. && bar.origin.y < r.origin.y
        || bar.origin.y + 84. > s.screen.size.height
    {
        bar.origin.y - 40.
    } else {
        bar.origin.y + 46.
    };
    Some(rect(bar.origin.x, y, 185., 34.))
}
pub(super) enum Hit {
    Button(Tool),
    Color(usize),
    Gap,
}
pub(super) fn hit(s: &Selection, r: NSRect, p: NSPoint) -> Option<Hit> {
    let tray = bar(s, r);
    if inside(tray, p) {
        return Some(
            cells(tray)
                .find(|v| inside(v.2, p))
                .map_or(Hit::Gap, |v| Hit::Button(v.0)),
        );
    }
    if let Some(a) = palette(s, r).filter(|a| inside(*a, p)) {
        let index = ((p.x - a.origin.x - 6.) / 29.).floor() as isize;
        return Some(if (0..6).contains(&index) {
            Hit::Color(index as usize)
        } else {
            Hit::Gap
        });
    }
    None
}

fn plate(r: NSRect) {
    NSGraphicsContext::saveGraphicsState_class();
    let shadow = NSShadow::new();
    shadow.setShadowColor(Some(&color(0., 0., 0., 0.24)));
    shadow.setShadowBlurRadius(8.);
    shadow.setShadowOffset(NSSize::new(0., -2.));
    shadow.set();
    pill(r, 9., &color(0.975, 0.978, 0.985, 0.99));
    NSGraphicsContext::restoreGraphicsState_class();
    color(0., 0., 0., 0.12).setStroke();
    let edge = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, 9., 9.);
    edge.setLineWidth(0.6);
    edge.stroke();
}

pub(super) fn draw(s: &Selection, r: NSRect) {
    let tray = bar(s, r);
    plate(tray);
    let mut tip = None;
    for (tool, name, cell) in cells(tray) {
        if separator(tool) {
            color(0.79, 0.80, 0.83, 1.).setFill();
            NSBezierPath::fillRect(rect(cell.origin.x - 5., cell.origin.y + 6., 1., 20.));
        }
        let disabled = match tool {
            Undo => !s.marks.can_undo(),
            Redo => !s.marks.can_redo(),
            _ => false,
        };
        let hovered = s.hover == Some(tool);
        let active = tool == s.tool;
        if hovered {
            tip = Some((name, cell))
        }
        if active || hovered && !disabled {
            let fill = if active {
                color(0.85, 0.91, 1., 1.)
            } else {
                color(0.89, 0.9, 0.93, 1.)
            };
            pill(cell, 6., &fill);
        }
        let tint = if disabled {
            color(0.65, 0.67, 0.71, 1.)
        } else if active || hovered && tool == Pin {
            blue()
        } else if tool == Cancel && hovered {
            ink(0, 1.)
        } else {
            color(0.16, 0.18, 0.21, 1.)
        };
        icon(tool, cell, &tint)
    }
    let swatches = palette(s, r);
    if let Some(a) = swatches {
        plate(a);
        for i in 0..PALETTE.len() {
            let chip = rect(a.origin.x + 12. + i as f64 * 29., a.origin.y + 8., 18., 18.);
            let path = NSBezierPath::bezierPathWithOvalInRect(chip);
            ink(i, 1.).setFill();
            path.fill();
            color(0., 0., 0., 0.18).setStroke();
            path.setLineWidth(0.7);
            path.stroke();
            if i == s.ink() {
                let ring = NSBezierPath::bezierPathWithOvalInRect(rect(
                    chip.origin.x - 3.,
                    chip.origin.y - 3.,
                    24.,
                    24.,
                ));
                blue().setStroke();
                ring.setLineWidth(1.6);
                ring.stroke();
            }
        }
    }
    if let Some((name, cell)) = tip {
        let y = if swatches.is_some_and(|a| a.origin.y > tray.origin.y) {
            if tray.origin.y >= 39. {
                tray.origin.y - 35.
            } else {
                tray.origin.y + 86.
            }
        } else if tray.origin.y + 76. <= s.screen.size.height {
            tray.origin.y + 46.
        } else if swatches.is_some() {
            tray.origin.y - 75.
        } else {
            tray.origin.y - 35.
        };
        let box_rect = rect(
            (cell.origin.x - 50.).clamp(4., s.screen.size.width - 138.),
            y,
            134.,
            28.,
        );
        pill(box_rect, 7., &color(0.09, 0.1, 0.13, 0.95));
        text(name, box_rect, &NSColor::whiteColor())
    }
}

// Original 20 pt line icons. Local icon coordinates run from top to bottom.
fn icon(tool: Tool, cell: NSRect, tint: &NSColor) {
    let (cx, cy) = (cell.origin.x + cell.size.width / 2., cell.origin.y + 16.);
    let point = |x: f64, y: f64| NSPoint::new(cx + x - 10., cy + 10. - y);
    let box_at = |x: f64, y: f64, w: f64, h: f64| NSRect::new(point(x, y + h), NSSize::new(w, h));
    let stroke = |p: &NSBezierPath| {
        tint.setStroke();
        p.setLineWidth(1.65);
        p.setLineCapStyle(NSLineCapStyle::Round);
        p.setLineJoinStyle(NSLineJoinStyle::Round);
        p.stroke()
    };
    let line = |pts: &[(f64, f64)]| {
        let path = NSBezierPath::bezierPath();
        path.moveToPoint(point(pts[0].0, pts[0].1));
        for &(x, y) in &pts[1..] {
            path.lineToPoint(point(x, y))
        }
        stroke(&path);
    };
    let outline = |x, y, w, h| {
        stroke(&NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
            box_at(x, y, w, h),
            1.3,
            1.3,
        ))
    };
    tint.setFill();
    match tool {
        Box => outline(2., 3., 16., 14.),
        Oval => stroke(&NSBezierPath::bezierPathWithOvalInRect(box_at(
            1.5, 3., 17., 14.,
        ))),
        Line => {
            line(&[(3., 17.), (17., 3.)]);
            for (x, y) in [(3., 17.), (17., 3.)] {
                NSBezierPath::bezierPathWithOvalInRect(box_at(x - 1.7, y - 1.7, 3.4, 3.4)).fill()
            }
        }
        Arrow => line(&[(2., 17.), (17., 2.), (10., 2.), (17., 2.), (17., 9.)]),
        Pen => {
            line(&[
                (2., 18.),
                (3., 13.),
                (14., 2.),
                (18., 6.),
                (7., 17.),
                (2., 18.),
            ]);
            line(&[(11.5, 4.5), (15.5, 8.5)])
        }
        Highlighter => {
            line(&[
                (3., 12.),
                (12., 3.),
                (18., 9.),
                (9., 18.),
                (3., 12.),
                (2., 16.),
                (5., 18.),
                (8., 17.),
            ]);
            line(&[(6., 9.), (12., 15.)]);
            ink(1, 1.).setFill();
            NSBezierPath::fillRect(box_at(1., 17., 7., 2.5))
        }
        Mosaic => {
            for y in 0..3 {
                for x in 0..3 {
                    if (y + x) % 2 == 0 {
                        NSBezierPath::fillRect(box_at(
                            2.5 + x as f64 * 5.,
                            2.5 + y as f64 * 5.,
                            5.,
                            5.,
                        ))
                    }
                }
            }
            outline(2.5, 2.5, 15., 15.);
        }
        Text => {
            line(&[(3., 6.), (3., 3.), (17., 3.), (17., 6.)]);
            line(&[(10., 3.), (10., 17.)]);
            line(&[(6.5, 17.), (13.5, 17.)])
        }
        Erase => {
            line(&[
                (7., 17.),
                (2., 12.),
                (12., 2.),
                (18., 8.),
                (9., 17.),
                (18., 17.),
                (7., 17.),
            ]);
            line(&[(6., 8.), (12., 14.)])
        }
        Undo | Redo => {
            let x = |x: f64| if tool == Undo { x } else { 20. - x };
            let path = NSBezierPath::bezierPath();
            path.moveToPoint(point(x(17.), 16.));
            path.curveToPoint_controlPoint1_controlPoint2(
                point(x(10.), 6.5),
                point(x(18.), 9.),
                point(x(15.), 6.5),
            );
            path.lineToPoint(point(x(2.), 6.5));
            stroke(&path);
            line(&[(x(6.5), 2.), (x(2.), 6.5), (x(6.5), 11.)])
        }
        Scroll => {
            outline(3., 1., 14., 18.);
            line(&[(10., 5.), (10., 15.), (6.5, 11.5), (10., 15.), (13.5, 11.5)])
        }
        Gif => {
            outline(1., 3., 18., 14.);
            let p = NSBezierPath::bezierPath();
            p.moveToPoint(point(8., 6.));
            p.lineToPoint(point(14., 10.));
            p.lineToPoint(point(8., 14.));
            p.closePath();
            p.fill()
        }
        Cancel => {
            line(&[(4., 4.), (16., 16.)]);
            line(&[(16., 4.), (4., 16.)])
        }
        Float => {
            outline(1.5, 3., 17., 14.);
            NSBezierPath::fillRect(box_at(9., 9., 7., 5.5))
        }
        Pin => pushpin(cx, cy, tint),
        Save => {
            line(&[
                (2., 2.),
                (14., 2.),
                (18., 6.),
                (18., 18.),
                (2., 18.),
                (2., 2.),
            ]);
            line(&[(6., 2.), (6., 7.), (13., 7.), (13., 2.)]);
            outline(6., 11., 8., 7.)
        }
        Copy => {
            outline(6., 6., 12., 12.);
            line(&[(3., 14.), (2., 14.), (2., 2.), (14., 2.), (14., 3.)])
        }
        Select => {}
    }
}
