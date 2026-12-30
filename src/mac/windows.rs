//! Match the frozen display against a single front-to-back window snapshot.
//! The overlay keeps only local rectangles, never window titles or images.
use super::ui::{inside, rect};
use objc2_core_foundation::{CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_core_graphics::{
    CGDisplayBounds, CGRectMakeWithDictionaryRepresentation, CGWindowListCopyWindowInfo,
    CGWindowListOption, kCGNullWindowID, kCGWindowAlpha, kCGWindowBounds, kCGWindowLayer,
};
use objc2_foundation::{NSPoint, NSRect};

#[derive(Default)]
pub(super) struct Picker {
    frames: Vec<NSRect>,
    preview: Option<NSRect>,
}

type Description = CFDictionary<CFString, CFType>;

pub(super) fn snapshot(display: u32) -> Picker {
    let options =
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let Some(list) = CGWindowListCopyWindowInfo(options, kCGNullWindowID) else {
        return Picker::default();
    };
    // SAFETY: CGWindowListCopyWindowInfo returns CFString-keyed dictionaries
    // of CF objects, ordered front to back. Check each value before using it.
    let list = unsafe { CFRetained::cast_unchecked::<CFArray<Description>>(list) };
    let screen = CGDisplayBounds(display);
    let frames = list
        .iter()
        .filter_map(|info| {
            let number = |key: &CFString| info.get(key)?.downcast_ref::<CFNumber>()?.as_f64();
            let layer = number(unsafe { kCGWindowLayer })?;
            let alpha = number(unsafe { kCGWindowAlpha })?;
            // Normal windows and floating panels, excluding desktop, menus,
            // status items, cursor and transparent helper windows.
            if !(0.0..=4.0).contains(&layer) || alpha <= 0.0 {
                return None;
            }
            let bounds = info.get(unsafe { kCGWindowBounds })?;
            let dict = bounds.downcast_ref::<CFDictionary>()?;
            let mut frame = NSRect::ZERO;
            // SAFETY: kCGWindowBounds uses Quartz's CGRect dictionary representation.
            if !unsafe { CGRectMakeWithDictionaryRepresentation(Some(dict), &mut frame) } {
                return None;
            }
            local_frame(frame, screen)
        })
        .collect();
    Picker {
        frames,
        preview: None,
    }
}

// Quartz and AppKit both measure points, including on Retina. Quartz uses
// global top-left coordinates. AppKit's canvas starts at the display's bottom left.
fn local_frame(frame: NSRect, screen: NSRect) -> Option<NSRect> {
    let left = (frame.origin.x - screen.origin.x).round().max(0.);
    let right = (frame.max().x - screen.origin.x)
        .round()
        .min(screen.size.width);
    let bottom = (screen.max().y - frame.max().y).round().max(0.);
    let top = (screen.max().y - frame.origin.y)
        .round()
        .min(screen.size.height);
    let (w, h) = (right - left, top - bottom);
    (w >= 16. && h >= 16.).then(|| rect(left, bottom, w, h))
}

impl Picker {
    pub fn preview(&self) -> Option<NSRect> {
        self.preview
    }

    pub fn track(&mut self, pointer: NSPoint) -> bool {
        let next = self.frames.iter().copied().find(|&r| inside(r, pointer));
        if self.preview == next {
            return false;
        }
        self.preview = next;
        true
    }

    // Ignore small click jitter. Once dragging starts, never snap back to
    // a window even if the pointer returns to its starting position.
    pub fn still_clicking(&mut self, start: NSPoint, pointer: NSPoint) -> bool {
        if (pointer.x - start.x).abs().max((pointer.y - start.y).abs()) >= 3. {
            self.preview = None;
        }
        self.preview.is_some()
    }

    pub fn take(&mut self) -> Option<NSRect> {
        self.preview.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flips_y_and_clips_to_the_active_display() {
        let display = rect(-1280., -200., 1280., 800.);
        assert_eq!(
            local_frame(rect(-1200., -100., 600., 400.), display),
            Some(rect(80., 300., 600., 400.))
        );
        assert_eq!(
            local_frame(rect(-100., 500., 400., 400.), display),
            Some(rect(1180., 0., 100., 100.))
        );
        assert_eq!(
            local_frame(rect(-1300., -240., 90., 210.), display),
            Some(rect(0., 630., 70., 170.))
        );
        assert_eq!(
            local_frame(display, display),
            Some(rect(0., 0., 1280., 800.))
        );
        assert_eq!(local_frame(rect(0., 0., 800., 600.), display), None);
        assert_eq!(local_frame(rect(-300., 0., 10., 10.), display), None);
    }

    #[test]
    fn previews_the_frontmost_window_without_repainting_on_every_move() {
        let top = rect(40., 40., 70., 60.);
        let back = rect(20., 20., 200., 150.);
        let mut picker = Picker {
            frames: vec![top, back],
            preview: None,
        };
        assert!(picker.track(top.mid()));
        assert_eq!(picker.preview(), Some(top));
        assert!(!picker.track(NSPoint::new(44., 75.)));
        assert!(picker.track(NSPoint::new(110., 70.)));
        assert_eq!(picker.preview(), Some(back));
        assert!(picker.track(NSPoint::new(0., 0.)));
        assert_eq!(picker.preview(), None);
    }

    #[test]
    fn a_click_confirms_but_a_drag_never_snaps_back() {
        let window = rect(10., 10., 120., 80.);
        let mut picker = Picker {
            frames: vec![window],
            preview: None,
        };
        let p = window.mid();
        picker.track(p);
        assert!(picker.still_clicking(p, NSPoint::new(p.x - 2., p.y + 1.)));
        assert_eq!(picker.take(), Some(window));
        assert_eq!(picker.preview(), None);
        picker.track(p);
        assert!(!picker.still_clicking(p, NSPoint::new(p.x, p.y + 3.)));
        assert!(!picker.still_clicking(p, p));
        assert_eq!(picker.take(), None);
        assert!(!Picker::default().track(p));
    }
}
