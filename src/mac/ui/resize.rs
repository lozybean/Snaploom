//! AppKit coordinates have their origin at the lower left. Use the same
//! positions for the blue dots, cursor feedback and dragging.
use super::*;
use NSCursorFrameResizePosition::{self as Handle, *};
use block2::RcBlock;
use objc2::{ClassType, runtime::Bool, sel};
use std::cell::OnceCell;

const HIT_RADIUS: f64 = 7.;
const MIN_SIDE: f64 = 3.;

pub(super) fn handles(r: NSRect) -> [(Handle, NSPoint); 8] {
    let (lo, mid, hi) = (r.origin, r.mid(), r.max());
    [
        (BottomLeft, lo),
        (Bottom, NSPoint::new(mid.x, lo.y)),
        (BottomRight, NSPoint::new(hi.x, lo.y)),
        (Left, NSPoint::new(lo.x, mid.y)),
        (Right, NSPoint::new(hi.x, mid.y)),
        (TopLeft, NSPoint::new(lo.x, hi.y)),
        (Top, NSPoint::new(mid.x, hi.y)),
        (TopRight, hi),
    ]
}

pub(super) fn hit(r: NSRect, p: NSPoint) -> Option<Handle> {
    let mut best = None;
    let mut limit = HIT_RADIUS * HIT_RADIUS;
    for (handle, center) in handles(r) {
        let distance = (center.x - p.x).powi(2) + (center.y - p.y).powi(2);
        if distance <= limit {
            best = Some(handle);
            limit = distance;
        }
    }
    best
}

#[derive(Clone, Copy)]
pub(super) struct Drag {
    pub handle: Handle,
    initial: NSRect,
    start: NSPoint,
}

impl Drag {
    pub fn new(handle: Handle, initial: NSRect, start: NSPoint) -> Self {
        Self {
            handle,
            initial,
            start,
        }
    }

    pub fn update(self, pointer: NSPoint, bounds: NSRect) -> NSRect {
        // Preserve where the pointer grabbed the dot. A click without motion
        // shouldn't move the edge to the outer edge of the hit area.
        let dx = (pointer.x - self.start.x).round();
        let dy = (pointer.y - self.start.y).round();
        let (mut lo, mut hi) = (self.initial.origin, self.initial.max());
        match self.handle {
            Left | TopLeft | BottomLeft => {
                lo.x = (lo.x + dx).clamp(bounds.origin.x, hi.x - MIN_SIDE)
            }
            Right | TopRight | BottomRight => {
                hi.x = (hi.x + dx).clamp(lo.x + MIN_SIDE, bounds.max().x)
            }
            _ => {}
        }
        match self.handle {
            Bottom | BottomLeft | BottomRight => {
                lo.y = (lo.y + dy).clamp(bounds.origin.y, hi.y - MIN_SIDE)
            }
            Top | TopLeft | TopRight => hi.y = (hi.y + dy).clamp(lo.y + MIN_SIDE, bounds.max().y),
            _ => {}
        }
        rect(lo.x, lo.y, hi.x - lo.x, hi.y - lo.y)
    }
}

#[allow(deprecated)] // macOS 14 has only horizontal and vertical resize cursors.
pub(super) fn set_cursor(handle: Handle) {
    if NSCursor::class()
        .class_method(sel!(frameResizeCursorFromPosition:inDirections:))
        .is_some()
    {
        NSCursor::frameResizeCursorFromPosition_inDirections(
            handle,
            NSCursorFrameResizeDirections::All,
        )
        .set();
        return;
    }
    thread_local! {
        static RISING: OnceCell<Retained<NSCursor>> = const { OnceCell::new() };
        static FALLING: OnceCell<Retained<NSCursor>> = const { OnceCell::new() };
    }
    match handle {
        Left | Right => NSCursor::resizeLeftRightCursor().set(),
        Top | Bottom => NSCursor::resizeUpDownCursor().set(),
        TopRight | BottomLeft => RISING.with(|c| c.get_or_init(|| diagonal(1.)).set()),
        TopLeft | BottomRight => FALLING.with(|c| c.get_or_init(|| diagonal(-1.)).set()),
    }
}

// A high-contrast, resolution-independent fallback for the two diagonals.
fn diagonal(slope: f64) -> Retained<NSCursor> {
    let draw = RcBlock::new(move |_: NSRect| {
        let point = |x: f64, y: f64| NSPoint::new(12. + x, 12. + slope * y);
        let path = NSBezierPath::bezierPath();
        path.setLineCapStyle(NSLineCapStyle::Round);
        path.setLineJoinStyle(NSLineJoinStyle::Round);
        path.moveToPoint(point(-7., -7.));
        path.lineToPoint(point(7., 7.));
        for end in [-7.0_f64, 7.] {
            path.moveToPoint(point(end.signum(), end));
            path.lineToPoint(point(end, end));
            path.lineToPoint(point(end, end.signum()));
        }
        for (color, width) in [(NSColor::whiteColor(), 4.), (NSColor::blackColor(), 2.)] {
            color.setStroke();
            path.setLineWidth(width);
            path.stroke();
        }
        Bool::YES
    });
    let image = NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(24., 24.), false, &draw);
    NSCursor::initWithImage_hotSpot(NSCursor::alloc(), &image, NSPoint::new(12., 12.))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_dot_wins_even_for_tiny_crops() {
        for r in [rect(20., 40., 100., 60.), rect(20., 40., 3., 3.)] {
            for (handle, p) in handles(r) {
                assert_eq!(hit(r, p), Some(handle));
            }
        }
        let r = rect(20., 40., 100., 60.);
        assert_eq!(hit(r, NSPoint::new(24., 104.)), Some(TopLeft));
        assert_eq!(hit(r, NSPoint::new(120., 70.)), Some(Right));
        assert_eq!(hit(r, NSPoint::new(70., 108.)), None);
        assert_eq!(hit(r, r.mid()), None);
    }

    #[test]
    fn each_handle_only_moves_its_own_edges() {
        let bounds = rect(0., 0., 200., 200.);
        let r = rect(20., 40., 100., 60.);
        for (h, p) in handles(r) {
            let start = NSPoint::new(p.x + 2., p.y - 1.);
            let drag = Drag::new(h, r, start);
            assert_eq!(drag.update(start, bounds), r);
            let out = drag.update(NSPoint::new(start.x + 10., start.y + 8.), bounds);
            assert_eq!(out.origin.x, if p.x == 20. { 30. } else { 20. });
            assert_eq!(out.max().x, if p.x == 120. { 130. } else { 120. });
            assert_eq!(out.origin.y, if p.y == 40. { 48. } else { 40. });
            assert_eq!(out.max().y, if p.y == 100. { 108. } else { 100. });
        }
    }

    #[test]
    fn corner_drag_respects_screen_and_minimum_size() {
        let bounds = rect(0., 0., 200., 200.);
        let r = rect(20., 40., 100., 60.);
        let drag = Drag::new(TopLeft, r, NSPoint::new(20., 100.));
        assert_eq!(
            drag.update(NSPoint::new(-50., 300.), bounds),
            rect(0., 40., 120., 160.)
        );
        assert_eq!(
            drag.update(NSPoint::new(210., -10.), bounds),
            rect(117., 40., 3., 3.)
        );
    }
}
