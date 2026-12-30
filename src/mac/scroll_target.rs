//! Read the accessibility tree of the foreground app. The only writable
//! element is its vertical scrollbar. No HID, cursor or wheel events.
use objc2::rc::autoreleasepool;
use objc2_app_kit::NSWorkspace;
use objc2_core_foundation::{
    CFBoolean, CFDictionary, CFGetTypeID, CFNumber, CFRetained, CFString, CFType,
};
use objc2_foundation::NSPoint;
use snaploom::auto_scroll::advance;
use std::{
    ptr::{self, NonNull},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender, TrySendError},
    },
};

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    static kAXTrustedCheckOptionPrompt: &'static CFString;
    fn AXIsProcessTrustedWithOptions(options: &CFDictionary<CFString, CFBoolean>) -> u8;
    fn AXUIElementGetTypeID() -> usize;
    fn AXUIElementCreateApplication(pid: i32) -> *mut CFType;
    fn AXUIElementGetPid(element: &CFType, pid: &mut i32) -> i32;
    fn AXUIElementSetMessagingTimeout(element: &CFType, timeout: f32) -> i32;
    fn AXUIElementCopyElementAtPosition(app: &CFType, x: f32, y: f32, out: &mut *mut CFType)
    -> i32;
    fn AXUIElementCopyAttributeValue(
        element: &CFType,
        name: &CFString,
        out: &mut *mut CFType,
    ) -> i32;
    fn AXUIElementIsAttributeSettable(element: &CFType, name: &CFString, settable: &mut u8) -> i32;
    fn AXUIElementSetAttributeValue(element: &CFType, name: &CFString, value: &CFType) -> i32;
    fn AXUIElementPerformAction(element: &CFType, action: &CFString) -> i32;
}

pub fn request_access() -> bool {
    // Called only on an explicit click on Auto Scroll.
    let options = CFDictionary::from_slices(
        &[unsafe { kAXTrustedCheckOptionPrompt }],
        &[CFBoolean::new(true)],
    );
    unsafe { AXIsProcessTrustedWithOptions(&options) != 0 }
}

fn front() -> Option<i32> {
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .map(|app| app.processIdentifier())
        .filter(|&pid| pid > 0 && pid != std::process::id() as i32)
}

struct Element(CFRetained<CFType>);
impl Element {
    fn checked(value: CFRetained<CFType>) -> Option<Self> {
        (CFGetTypeID(Some(&value)) == unsafe { AXUIElementGetTypeID() }).then_some(Self(value))
    }
    fn attr(&self, key: &'static str) -> Option<CFRetained<CFType>> {
        let mut value = ptr::null_mut();
        // SAFETY: checked AX element; Copy returns a +1 CoreFoundation object.
        unsafe {
            if AXUIElementCopyAttributeValue(&self.0, &CFString::from_static_str(key), &mut value)
                != 0
            {
                return None;
            }
            Some(CFRetained::from_raw(NonNull::new(value)?))
        }
    }
    fn number(&self, key: &'static str) -> Option<f64> {
        self.attr(key)?.downcast_ref::<CFNumber>()?.as_f64()
    }
    fn scrollbar(&self, point: NSPoint, owner: i32) -> Option<Self> {
        let mut hit = ptr::null_mut();
        // Use app-scoped hit testing, so Snaploom's own overlay cannot be targeted.
        let mut element = unsafe {
            if AXUIElementCopyElementAtPosition(&self.0, point.x as f32, point.y as f32, &mut hit)
                != 0
            {
                return None;
            }
            Self::checked(CFRetained::from_raw(NonNull::new(hit)?))?
        };
        for _ in 0..32 {
            if let Some(value) = element.attr("AXVerticalScrollBar") {
                let bar = Self::checked(value)?;
                let mut pid = 0;
                let role = bar.attr("AXRole")?;
                if unsafe { AXUIElementGetPid(&bar.0, &mut pid) } == 0
                    && pid == owner
                    && role.downcast_ref::<CFString>()?
                        == &*CFString::from_static_str("AXScrollBar")
                {
                    return Some(bar);
                }
                return None;
            }
            element = Self::checked(element.attr("AXParent")?)?;
        }
        None
    }

    fn step(&self, fraction: f64, active: impl Fn() -> bool) -> bool {
        let key = CFString::from_static_str("AXValue");
        let mut writable = 0;
        if unsafe { AXUIElementIsAttributeSettable(&self.0, &key, &mut writable) } == 0
            && writable != 0
            && let Some(value) = self.number("AXValue")
        {
            let min = self.number("AXMinValue").unwrap_or(0.);
            let max = self.number("AXMaxValue").unwrap_or(1.);
            let Some(next) = advance(value, min, max, fraction) else {
                // At the bottom let the normal no-growth timer finish.
                return value == max && max.is_finite() && min < max;
            };
            if !active() {
                return false;
            }
            return unsafe {
                AXUIElementSetAttributeValue(&self.0, &key, &CFNumber::new_f64(next)) == 0
            };
        }
        active()
            && unsafe {
                AXUIElementPerformAction(&self.0, &CFString::from_static_str("AXIncrement")) == 0
            }
    }
}

// Remote accessibility IPC can stall. Never block AppKit and never enqueue
// multiple movements. Pausing invalidates a lookup already in progress.
pub struct Session {
    owner: i32,
    point: NSPoint,
    active: Arc<AtomicBool>,
    steps: SyncSender<f64>,
}

impl Session {
    pub fn start(point: NSPoint) -> Option<Self> {
        let owner = front()?;
        let active = Arc::new(AtomicBool::new(true));
        let running = active.clone();
        let (steps, rx) = mpsc::sync_channel(0);
        std::thread::spawn(move || {
            // SAFETY: Create result is owned by this worker for its whole lifetime.
            let Some(raw) = NonNull::new(unsafe { AXUIElementCreateApplication(owner) }) else {
                return;
            };
            let Some(app) = Element::checked(unsafe { CFRetained::from_raw(raw) }) else {
                return;
            };
            unsafe { AXUIElementSetMessagingTimeout(&app.0, 0.12) };
            let Some(bar) = app.scrollbar(point, owner) else {
                return;
            };
            let valid = || running.load(Ordering::Acquire) && front() == Some(owner);
            while let Ok(fraction) = rx.recv() {
                let moved = autoreleasepool(|_| {
                    valid()
                        && app
                            .scrollbar(point, owner)
                            .is_some_and(|current| current.0 == bar.0)
                        && bar.step(fraction, valid)
                });
                if !moved {
                    break;
                }
            }
        });
        Some(Self {
            owner,
            point,
            active,
            steps,
        })
    }
    pub fn valid(&self, point: NSPoint) -> bool {
        self.point == point && front() == Some(self.owner)
    }
    pub fn send(&self, fraction: f64) -> bool {
        !matches!(
            self.steps.try_send(fraction),
            Err(TrySendError::Disconnected(_))
        )
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Release)
    }
}
