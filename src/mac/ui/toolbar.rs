use super::*;
use crate::mac::video::Resolution;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Box,
    Oval,
    Line,
    Arrow,
    Pen,
    Highlighter,
    Text,
    Erase,
    Mosaic,
    Spotlight,
    Watermark,
    Ocr,
    Qr,
    Scroll,
    Gif,
    Video,
    Undo,
    Redo,
    Pin,
    Save,
    Cancel,
    Copy,
}
use Tool::*;
const BUTTONS: [(Tool, &str); 22] = [
    (Box, "矩形"),
    (Oval, "椭圆"),
    (Line, "直线"),
    (Arrow, "箭头"),
    (Pen, "画笔"),
    (Highlighter, "荧光笔"),
    (Text, "文字"),
    (Erase, "橡皮擦"),
    (Mosaic, "马赛克与模糊"),
    (Spotlight, "高亮"),
    (Watermark, "水印"),
    (Ocr, "识别文字"),
    (Qr, "识别二维码"),
    (Scroll, "滚动长截图"),
    (Gif, "录制 GIF"),
    (Video, "录屏 · MP4"),
    (Undo, "撤销  ⌘Z"),
    (Redo, "重做  ⇧⌘Z"),
    (Pin, "固定到屏幕"),
    (Save, "另存为…  ⌘S"),
    (Cancel, "取消  Esc"),
    (Copy, "复制  ↩"),
];
const PALETTE: [[u8; 3]; 7] = [
    [247, 68, 65],
    [255, 194, 16],
    [46, 187, 78],
    [48, 109, 252],
    [12, 13, 15],
    [140, 149, 162],
    [255, 255, 255],
];
pub(super) fn ink(index: usize, alpha: f64) -> Retained<NSColor> {
    let [r, g, b] = PALETTE[index];
    color(r as f64 / 255., g as f64 / 255., b as f64 / 255., alpha)
}
pub(super) fn blue() -> Retained<NSColor> {
    color(0.12, 0.36, 1., 1.)
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Style {
    pub ink: usize,
    pub size: usize,
    pub variant: usize,
    pub percent: u8,
    pub brush: bool,
}
impl Style {
    pub fn defaults() -> [Self; BUTTONS.len() + 1] {
        let mut all = [Self {
            ink: 0,
            size: 1,
            variant: 0,
            percent: 100,
            brush: false,
        }; BUTTONS.len() + 1];
        let marker = &mut all[Highlighter as usize];
        marker.ink = 1;
        marker.percent = 40;
        let spot = &mut all[Spotlight as usize];
        spot.percent = 50;
        spot.variant = 2;
        let stamp = &mut all[Watermark as usize];
        stamp.ink = 5;
        stamp.percent = 30;
        all[Mosaic as usize].percent = 65;
        all
    }
    pub fn alpha(self) -> f64 {
        self.percent as f64 / 100.
    }
    pub fn font_size(self) -> f64 {
        [14., 19., 26.][self.size]
    }
    pub fn width(self, tool: Tool) -> f64 {
        (match tool {
            Highlighter => [9., 16., 24.],
            Mosaic => [18., 32., 52.],
            _ => [1.6, 3., 5.5],
        })[self.size]
    }
}

// Keep the action row and its hit targets in the same order as the wide bar.
// The shape depends on the crop, not on the selected tool or its submenu.
const TOOLS: usize = Watermark as usize;
const OUTPUTS: usize = BUTTONS.len() + 1 - Pin as usize;
const SINGLE: f64 = 44.;
const DOUBLE: f64 = 82.;
const STEP: f64 = 38.;
const GRIP: f64 = 26.;
const PAD: f64 = 7.;
const DIVIDER: f64 = 9.;
const WIDE: f64 = STEP * BUTTONS.len() as f64 + GRIP + PAD + 4. * DIVIDER;
const NARROW: f64 = STEP * TOOLS as f64 + GRIP + PAD + DIVIDER;

fn separator(tool: Tool, stacked: bool) -> bool {
    matches!(tool, Mosaic | Undo | Pin) || (!stacked && tool == Ocr)
}

fn bar(s: &Selection, r: NSRect) -> NSRect {
    let screen = s.screen.size;
    let available = (screen.width - 12.).max(1.);
    let stacked = r.size.width.min(available) < WIDE;
    let (width, height) = if stacked {
        (NARROW.min(available), DOUBLE)
    } else {
        (WIDE, SINGLE)
    };
    let below = r.origin.y;
    let above = screen.height - r.max().y;
    // Allow a parameter row to unfold without moving the toolbar.
    let needed = height + 16.;
    let y = if below >= needed + 54. || (below >= needed && above < needed + 54.) {
        below - height - 10.
    } else if above >= needed {
        r.max().y + 10.
    } else if above > below {
        screen.height - height - 8.
    } else {
        8.
    };
    let x = if r.size.width < width {
        r.mid().x - width / 2.
    } else {
        r.max().x - width
    };
    let p = s.bar_pos.unwrap_or(NSPoint::new(x.round(), y));
    rect(
        p.x.clamp(6., (screen.width - 6. - width).max(6.)),
        p.y.clamp(6., (screen.height - 6. - height).max(6.)),
        width,
        height,
    )
}

fn cells(bar: NSRect) -> impl Iterator<Item = (Tool, &'static str, NSRect)> {
    let stacked = bar.size.height == DOUBLE;
    let width = bar.size.width - GRIP - PAD;
    let mut x = bar.origin.x + GRIP;
    let mut y = bar.max().y - 38.;
    // Pin, save, cancel and copy keep the same offsets from the right edge
    // across both layouts. Share any extra room among the other actions.
    let output_step = STEP * bar.size.width.min(NARROW) / NARROW;
    let mut step = if stacked {
        (width - DIVIDER) / TOOLS as f64
    } else {
        STEP
    };
    BUTTONS
        .into_iter()
        .enumerate()
        .map(move |(i, (tool, name))| {
            if stacked && i == TOOLS {
                x = bar.origin.x + GRIP;
                y = bar.origin.y + 6.;
                step = (width - 2. * DIVIDER - output_step * OUTPUTS as f64)
                    / (BUTTONS.len() - TOOLS - OUTPUTS) as f64;
            } else if stacked && tool == Pin {
                step = output_step;
            }
            if separator(tool, stacked) {
                x += DIVIDER;
            }
            let cell = rect(x.round(), y, (x + step).round() - x.round(), 32.);
            x += step;
            (tool, name, cell)
        })
}

#[derive(Clone, Copy)]
pub(super) enum OptionItem {
    Size(usize),
    Color(usize),
    Variant(usize, &'static str),
    Brush(bool),
    Slider(&'static str),
    Field,
    Divider,
    Video(VideoItem),
}
#[derive(Clone, Copy)]
pub(super) enum VideoItem {
    Resolution(Resolution),
    Fps(i32),
    SystemAudio,
    Microphone,
    Cursor,
    Start,
}
impl OptionItem {
    fn width(self) -> f64 {
        match self {
            Self::Size(_) => 30.,
            Self::Color(_) => 29.,
            Self::Variant(_, _) | Self::Brush(_) => 44.,
            Self::Slider(_) => 206.,
            Self::Field => 164.,
            Self::Divider => 14.,
            Self::Video(_) => unreachable!("video controls have a separate layout"),
        }
    }
}

struct Submenu {
    frame: NSRect,
    anchor: Option<f64>,
    below: bool,
    items: Vec<(OptionItem, NSRect)>,
}
fn submenu(s: &Selection, r: NSRect) -> Option<Submenu> {
    if s.tool == Tool::Video {
        return video_menu(bar(s, r), r, s.screen.size, s.bar_pos.is_some());
    }
    use OptionItem::*;
    let mut options = vec![];
    let mut variants = |names: &[&'static str]| {
        options.extend(names.iter().enumerate().map(|(i, name)| Variant(i, name)));
        options.push(Divider);
    };
    let t = s.tool;
    match t {
        Box | Oval => variants(&["描边", "虚线", "填充"]),
        Line => variants(&["实线", "虚线"]),
        Arrow => variants(&["单向", "双向"]),
        Text => variants(&["常规", "粗体"]),
        Mosaic => {
            variants(&["色块", "模糊"]);
            options.extend([Brush(false), Brush(true), Divider]);
        }
        Spotlight => variants(&["矩形", "椭圆", "圆角"]),
        Watermark => options.extend([Field, Divider]),
        Pen | Highlighter => {}
        _ => return None,
    }
    if !matches!(t, Spotlight | Watermark) && (t != Mosaic || s.style().brush) {
        options.extend([Size(0), Size(1), Size(2), Divider]);
    }
    if matches!(t, Mosaic | Spotlight | Highlighter | Watermark) {
        options.push(Slider(if t == Mosaic {
            "模糊强度"
        } else {
            "不透明度"
        }));
        if matches!(t, Highlighter | Watermark) {
            options.push(Divider)
        }
    }
    if !matches!(t, Mosaic | Spotlight) {
        options.extend((0..PALETTE.len()).map(Color))
    }
    let tray = bar(s, r);
    let anchor = cells(tray).find(|v| v.0 == t)?.2.mid().x;
    let below = tray.origin.y >= 60.
        && (tray.origin.y < r.origin.y
            || tray.max().y + 60. > s.screen.size.height
            || s.bar_pos.is_some());
    let y = if below {
        tray.origin.y - 54.
    } else {
        tray.max().y + 10.
    };
    let ideal = options.iter().map(|i| i.width()).sum::<f64>();
    let w = (ideal + 16.).min(s.screen.size.width - 12.);
    let left = (anchor - w / 2.).clamp(6., (s.screen.size.width - w - 6.).max(6.));
    let frame = rect(left, y, w, 44.);
    let mut x = left + 8.;
    let items = options
        .into_iter()
        .map(|i| {
            let width = i.width() * (w - 16.) / ideal;
            let cell = rect(x, y + 6., width, 32.);
            x += width;
            (i, cell)
        })
        .collect();
    Some(Submenu {
        frame,
        // In two rows the lower edge belongs to actions, not annotations.
        anchor: (!below || tray.size.height == SINGLE).then_some(anchor),
        below,
        items,
    })
}

// Keep the panel attached to the camera, including on the two-row toolbar.
// The same cells are used for drawing and hit testing.
fn video_menu(tray: NSRect, crop: NSRect, screen: NSSize, dragged: bool) -> Option<Submenu> {
    let anchor = cells(tray).find(|v| v.0 == Video)?.2.mid().x;
    let w = 352_f64.min(screen.width - 12.);
    let h = 174.;
    let left = (anchor - w / 2.)
        .clamp(6., (screen.width - w - 6.).max(6.))
        .round();
    let below = tray.origin.y >= h + 16.
        && (tray.origin.y < crop.origin.y || tray.max().y + h + 16. > screen.height || dragged);
    let y = if below {
        tray.origin.y - h - 10.
    } else {
        tray.max().y + 10.
    };
    let frame = rect(left, y, w, h);
    let mut items = Vec::new();
    let mut add = |item, x, y, width| {
        items.push((
            OptionItem::Video(item),
            rect(left + x, frame.origin.y + y, width, 32.),
        ));
    };
    let step = (w - 84.) / 3.;
    for (i, res) in [Resolution::Hd, Resolution::FullHd, Resolution::Native]
        .into_iter()
        .enumerate()
    {
        let x = 72. + i as f64 * step;
        add(VideoItem::Resolution(res), x, 132., step);
        add(VideoItem::Fps([24, 30, 60][i]), x, 94., step);
    }
    let step = (w - 20.) / 3.;
    for (i, item) in [
        VideoItem::SystemAudio,
        VideoItem::Microphone,
        VideoItem::Cursor,
    ]
    .into_iter()
    .enumerate()
    {
        add(item, 10. + i as f64 * step, 55., step);
    }
    add(VideoItem::Start, w - 122., 10., 110.);
    Some(Submenu {
        frame,
        anchor: (below || tray.size.height == SINGLE).then_some(anchor),
        below,
        items,
    })
}
pub(super) fn field_rect(s: &Selection) -> Option<NSRect> {
    if s.tool != Watermark {
        return None;
    }
    let m = submenu(s, s.selected?)?;
    let cell = m.items.first()?.1;
    Some(rect(
        cell.origin.x,
        cell.origin.y + 3.,
        cell.size.width,
        26.,
    ))
}
pub(super) enum Hit {
    Button(Tool),
    Choice(OptionItem),
    Gap,
    Grip(NSPoint),
    Slider(NSRect),
}
fn track(cell: NSRect) -> NSRect {
    rect(
        cell.origin.x + cell.size.width * 0.35,
        cell.mid().y - 1.,
        cell.size.width * 0.42,
        2.,
    )
}
pub(super) fn hit(s: &Selection, r: NSRect, p: NSPoint) -> Option<Hit> {
    let tray = bar(s, r);
    if inside(tray, p) {
        if p.x < tray.origin.x + GRIP {
            return Some(Hit::Grip(NSPoint::new(
                p.x - tray.origin.x,
                p.y - tray.origin.y,
            )));
        }
        return Some(
            cells(tray)
                .find(|v| inside(v.2, p))
                .map_or(Hit::Gap, |v| Hit::Button(v.0)),
        );
    }
    let m = submenu(s, r)?;
    if !inside(m.frame, p) {
        return None;
    }
    for (i, cell) in m.items {
        if inside(cell, p) {
            return Some(if matches!(i, OptionItem::Slider(_)) {
                let rail = track(cell);
                if p.x >= rail.origin.x - 7. && p.x <= rail.max().x + 7. {
                    Hit::Slider(rail)
                } else {
                    Hit::Gap
                }
            } else {
                Hit::Choice(i)
            });
        }
    }
    Some(Hit::Gap)
}

fn dot(x: f64, y: f64, d: f64, tint: &NSColor) {
    tint.setFill();
    NSBezierPath::bezierPathWithOvalInRect(rect(x - d / 2., y - d / 2., d, d)).fill()
}
fn draw_options(m: &Submenu, s: &Selection) {
    use OptionItem::*;
    let style = s.style();
    plate(m.frame);
    if let Some(anchor) = m.anchor {
        let y = if m.below {
            m.frame.max().y - 1.
        } else {
            m.frame.origin.y + 1.
        };
        let x = anchor.clamp(m.frame.origin.x + 14., m.frame.max().x - 14.);
        let arrow = NSBezierPath::bezierPath();
        arrow.moveToPoint(NSPoint::new(x - 8., y));
        arrow.lineToPoint(NSPoint::new(x, y + if m.below { 7. } else { -7. }));
        arrow.lineToPoint(NSPoint::new(x + 8., y));
        NSColor::whiteColor().setFill();
        arrow.fill();
    }
    let dark = color(0.13, 0.15, 0.19, 1.);
    let muted = ink(5, 1.);
    let blue = blue();
    if s.tool == Tool::Video {
        let f = m.frame;
        let (x, y) = (f.origin.x, f.origin.y);
        text("分辨率", rect(x + 9., y + 132., 56., 32.), &dark);
        text("帧率", rect(x + 9., y + 94., 56., 32.), &dark);
        color(0.88, 0.89, 0.92, 1.).setFill();
        NSBezierPath::fillRect(rect(x + 14., y + 48., f.size.width - 28., 1.));
        if let Some(crop) = s.selected {
            let (w, h) = s.video.dimensions(Region {
                rect: crop,
                ..s.area
            });
            text(
                &format!("MP4   ·   {w} × {h} px"),
                rect(x + 8., y + 10., f.size.width - 138., 32.),
                &dark,
            );
        }
    }
    for &(option, cell) in &m.items {
        let NSPoint { x, y } = cell.mid();
        match option {
            Size(i) => {
                let tint = if style.size == i { &blue } else { &muted };
                if s.tool == Text {
                    text(["14", "19", "26"][i], cell, tint)
                } else {
                    dot(x, y, [6., 9., 13.][i], tint)
                }
            }
            Color(i) => {
                let chip = rect(x - 9., y - 9., 18., 18.);
                pill(chip, 2.5, &ink(i, 1.));
                if i == 6 {
                    color(0.79, 0.81, 0.84, 1.).setStroke();
                    let border =
                        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(chip, 2.5, 2.5);
                    border.setLineWidth(0.9);
                    border.stroke();
                }
                if style.ink == i {
                    let line = NSBezierPath::bezierPath();
                    line.moveToPoint(NSPoint::new(x - 5., y));
                    line.lineToPoint(NSPoint::new(x - 1., y - 4.));
                    line.lineToPoint(NSPoint::new(x + 6., y + 4.));
                    if i == 6 || i == 1 {
                        dark.setStroke()
                    } else {
                        NSColor::whiteColor().setStroke()
                    }
                    line.setLineWidth(1.7);
                    line.stroke()
                }
            }
            Divider => {
                color(0.84, 0.85, 0.88, 1.).setFill();
                NSBezierPath::fillRect(rect(x, y - 10., 1., 20.))
            }
            Variant(..) | Brush(_) => {
                let (selected, label) = match option {
                    Variant(i, label) => (style.variant == i, label),
                    Brush(v) => (style.brush == v, if v { "涂抹" } else { "框选" }),
                    _ => unreachable!(),
                };
                if selected {
                    pill(
                        rect(cell.origin.x + 2., y - 14., cell.size.width - 4., 28.),
                        6.,
                        &color(0.9, 0.93, 1., 1.),
                    )
                }
                text(label, cell, if selected { &blue } else { &dark });
            }
            Slider(label) => {
                let line = track(cell);
                text(
                    label,
                    rect(cell.origin.x, y - 12., cell.size.width * 0.31, 24.),
                    &dark,
                );
                pill(line, 1., &color(0.89, 0.90, 0.92, 1.));
                let len = line.size.width * style.alpha();
                pill(rect(line.origin.x, y - 1., len, 2.), 1., &blue);
                dot(line.origin.x + len, y, 10., &blue);
                dot(line.origin.x + len, y, 6., &NSColor::whiteColor());
                text(
                    &format!("{}%", style.percent),
                    rect(line.max().x + 3., y - 12., cell.size.width * 0.22, 24.),
                    &dark,
                );
            }
            Field => {}
            OptionItem::Video(item) => {
                let v = s.video;
                let (label, active) = match item {
                    VideoItem::Resolution(res) => (
                        match res {
                            Resolution::Hd => "720p",
                            Resolution::FullHd => "1080p",
                            Resolution::Native => "原始",
                        },
                        res == v.resolution,
                    ),
                    VideoItem::Fps(fps) => (
                        match fps {
                            24 => "24 fps",
                            60 => "60 fps",
                            _ => "30 fps",
                        },
                        fps == v.fps,
                    ),
                    VideoItem::SystemAudio => ("系统声音", v.system_audio),
                    VideoItem::Microphone => ("麦克风", v.microphone),
                    VideoItem::Cursor => ("显示鼠标", v.cursor),
                    VideoItem::Start => {
                        pill(cell, 7., &color(0.88, 0.18, 0.19, 1.));
                        dot(x - 35., y, 9., &NSColor::whiteColor());
                        text(
                            "开始录制",
                            rect(x - 24., y - 16., 68., 32.),
                            &NSColor::whiteColor(),
                        );
                        continue;
                    }
                };
                let background = if active {
                    color(0.89, 0.93, 1., 1.)
                } else {
                    color(0.95, 0.96, 0.97, 1.)
                };
                pill(
                    rect(cell.origin.x + 3., y - 15., cell.size.width - 6., 30.),
                    6.,
                    &background,
                );
                let toggle = matches!(
                    item,
                    VideoItem::SystemAudio | VideoItem::Microphone | VideoItem::Cursor
                );
                let tint = if active { &blue } else { &dark };
                if toggle {
                    let fill = if active { &blue } else { &muted };
                    pill(rect(x + 17., y - 7., 24., 14.), 7., fill);
                    dot(
                        x + if active { 34. } else { 24. },
                        y,
                        10.,
                        &NSColor::whiteColor(),
                    );
                    text(label, rect(x - 44., y - 16., 58., 32.), tint);
                } else {
                    text(label, cell, tint);
                }
            }
        }
    }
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
            y = (tray.max().y + 8.).min(screen.height - 32.);
        }
    }
    rect(x, y, 136., 26.)
}
fn plate(r: NSRect) {
    NSGraphicsContext::saveGraphicsState_class();
    let shadow = NSShadow::new();
    shadow.setShadowColor(Some(&color(0., 0., 0., 0.24)));
    shadow.setShadowBlurRadius(8.);
    shadow.setShadowOffset(NSSize::new(0., -2.));
    shadow.set();
    pill(r, 9., &color(1., 1., 1., 1.));
    NSGraphicsContext::restoreGraphicsState_class();
    color(0., 0., 0., 0.12).setStroke();
    let edge = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, 9., 9.);
    edge.setLineWidth(0.6);
    edge.stroke();
}

pub(super) fn draw(s: &Selection, r: NSRect) {
    let tray = bar(s, r);
    plate(tray);
    let stacked = tray.size.height == DOUBLE;
    if stacked {
        color(0.88, 0.89, 0.91, 1.).setFill();
        NSBezierPath::fillRect(rect(
            tray.origin.x + GRIP,
            tray.mid().y - 0.5,
            tray.size.width - GRIP - PAD,
            1.,
        ));
    }
    for x in [11., 16.] {
        for y in [-5., 0., 5.] {
            dot(tray.origin.x + x, tray.mid().y + y, 2.2, &ink(5, 1.));
        }
    }
    let mut tip = None;
    for (tool, name, cell) in cells(tray) {
        if separator(tool, stacked) {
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
            pill(
                rect(cell.mid().x - 14., cell.mid().y - 14., 28., 28.),
                6.,
                &fill,
            );
        }
        let tint = if disabled {
            color(0.65, 0.67, 0.71, 1.)
        } else if active || hovered && tool == Pin {
            blue()
        } else if tool == Cancel {
            ink(0, 1.)
        } else if tool == Copy {
            ink(2, 1.)
        } else {
            color(0.16, 0.18, 0.21, 1.)
        };
        icon(tool, cell, &tint)
    }
    let menu = submenu(s, r);
    if let Some(m) = &menu {
        draw_options(m, s)
    }
    if let Some((name, cell)) = tip {
        let top = menu
            .as_ref()
            .filter(|m| !m.below)
            .map_or(tray.max().y, |m| m.frame.max().y);
        let bottom = menu
            .as_ref()
            .filter(|m| m.below)
            .map_or(tray.origin.y, |m| m.frame.origin.y);
        let y = if top + 36. < s.screen.size.height
            && (menu.as_ref().is_none_or(|m| m.below) || bottom < 36.)
        {
            top + 7.
        } else if bottom >= 36. {
            bottom - 35.
        } else {
            return;
        };
        let bx = rect(
            (cell.mid().x - 58.).clamp(4., s.screen.size.width - 120.),
            y,
            116.,
            28.,
        );
        pill(bx, 7., &color(0.09, 0.1, 0.13, 0.96));
        text(name, bx, &NSColor::whiteColor())
    }
}
// Original 20 pt line icons. Local icon coordinates run from top to bottom.
pub(super) fn icon(tool: Tool, cell: NSRect, tint: &NSColor) {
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
        Ocr => {
            for (x, y, dx, dy) in [
                (2., 2., 1., 1.),
                (18., 2., -1., 1.),
                (2., 18., 1., -1.),
                (18., 18., -1., -1.),
            ] {
                line(&[(x + 3.5 * dx, y), (x, y), (x, y + 3.5 * dy)]);
            }
            for (y, end) in [(6., 14.5), (10., 14.5), (14., 11.)] {
                line(&[(5.5, y), (end, y)]);
            }
        }
        Qr => {
            for (x, y) in [(2., 2.), (12., 2.), (2., 12.)] {
                outline(x, y, 6., 6.);
                NSBezierPath::fillRect(box_at(x + 2., y + 2., 2., 2.));
            }
            line(&[(12., 12.), (15., 12.), (15., 15.), (18., 15.), (18., 18.)]);
            line(&[(12., 15.), (12., 18.), (15., 18.)]);
            NSBezierPath::fillRect(box_at(17., 11., 2., 2.));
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
        Video => {
            outline(1., 4., 12., 12.);
            line(&[(13., 8.), (19., 4.5), (19., 15.5), (13., 12.)]);
            dot(cx - 3., cy, 5., &ink(0, 1.));
        }
        Cancel => {
            line(&[(4., 4.), (16., 16.)]);
            line(&[(16., 4.), (4., 16.)])
        }
        Spotlight => {
            outline(2., 2., 16., 16.);
            stroke(&NSBezierPath::bezierPathWithOvalInRect(box_at(
                5.5, 5.5, 9., 9.,
            )));
            for (x, y) in [(5.9, 10.9), (7., 13.), (9.1, 14.1)] {
                let hatch = NSBezierPath::bezierPath();
                hatch.moveToPoint(point(x, y));
                hatch.lineToPoint(point(y, x));
                hatch.setLineWidth(0.95);
                hatch.stroke();
            }
        }
        Watermark => {
            for (x, y, endx, endy) in [
                (2., 9., 9., 2.),
                (2., 16., 16., 2.),
                (6., 19., 19., 6.),
                (13., 19., 19., 13.),
            ] {
                line(&[(x, y), (endx, endy)])
            }
        }
        Pin => pushpin(cx, cy, tint),
        Save => {
            line(&[(10., 2.), (10., 13.), (5., 8.), (10., 13.), (15., 8.)]);
            line(&[(2., 14.), (2., 17.5), (18., 17.5), (18., 14.)]);
        }
        Copy => line(&[(2., 10.), (8., 16.), (18., 4.)]),
        Select => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn movie_panel_fits_above_and_below_both_layouts() {
        let screen = NSSize::new(1090., 720.);
        let crop = rect(50., 220., 960., 280.);
        for (w, h) in [(NARROW, DOUBLE), (WIDE, SINGLE)] {
            for (x, y) in [(6., 6.), (screen.width - w - 6., screen.height - h - 6.)] {
                let tray = rect(x, y, w, h);
                let controls: Vec<_> = cells(tray).map(|item| item.0).collect();
                assert!(controls.windows(2).any(|pair| pair == [Gif, Video]));
                let menu = video_menu(tray, crop, screen, true).unwrap();
                assert!(menu.frame.origin.x >= 6. && menu.frame.max().x <= screen.width - 6.);
                assert!(menu.frame.origin.y >= 6. && menu.frame.max().y <= screen.height - 6.);
                assert!(menu.frame.max().y < y || menu.frame.origin.y > tray.max().y);
                assert_eq!(menu.items.len(), 10);
                for (_, cell) in &menu.items {
                    assert!(inside(menu.frame, cell.mid()));
                    assert_eq!(
                        menu.items
                            .iter()
                            .filter(|(_, r)| inside(*r, cell.mid()))
                            .count(),
                        1
                    );
                }
            }
        }
    }

    #[test]
    fn output_buttons_stay_in_the_same_place_from_the_bottom_right() {
        for (w, h) in [(NARROW, DOUBLE), (WIDE, SINGLE)] {
            let tray = rect(16., 80., w, h);
            let buttons = cells(tray).collect::<Vec<_>>();
            for (i, tool) in [Copy, Cancel, Save, Pin].into_iter().enumerate() {
                let (actual, _, cell) = buttons[buttons.len() - i - 1];
                assert_eq!(actual, tool);
                assert_eq!(tray.max().x - cell.max().x, PAD + STEP * i as f64);
                assert_eq!(cell.origin.y - tray.origin.y, 6.);
                assert_eq!(cell.size.width, STEP);
            }
        }
    }
}
