//! Carbon's registered shortcuts are app-specific. No keyboard event tap,
//! global input monitoring or accessibility privileges are needed.
use std::ffi::c_void;

type Ref = *mut c_void;
#[repr(C)]
#[derive(Clone, Copy)]
struct Pair(u32, u32);

const KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
const SIGNATURE: u32 = u32::from_be_bytes(*b"Snlm");
const ID_TYPE: u32 = u32::from_be_bytes(*b"hkid");
const DIRECT: u32 = u32::from_be_bytes(*b"----");

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> Ref;
    fn UnregisterEventHotKey(hot_key: Ref) -> i32;
    fn InstallEventHandler(
        target: Ref,
        callback: extern "C" fn(Ref, Ref, Ref) -> i32,
        count: u32,
        events: *const Pair,
        data: Ref,
        handler: *mut Ref,
    ) -> i32;
    fn RegisterEventHotKey(
        code: u32,
        modifiers: u32,
        id: Pair,
        target: Ref,
        options: u32,
        out: *mut Ref,
    ) -> i32;
    fn GetEventParameter(
        event: Ref,
        name: u32,
        ty: u32,
        actual: *mut u32,
        size: u32,
        used: *mut u32,
        out: Ref,
    ) -> i32;
}

extern "C" fn pressed(_: Ref, event: Ref, _: Ref) -> i32 {
    let mut id = Pair(0, 0);
    let result = unsafe {
        GetEventParameter(
            event,
            DIRECT,
            ID_TYPE,
            std::ptr::null_mut(),
            8,
            std::ptr::null_mut(),
            (&mut id as *mut Pair).cast(),
        )
    };
    if result != 0 || id.0 != SIGNATURE {
        return -9874;
    }
    dispatch2::DispatchQueue::main().exec_async(|| super::action(1));
    0
}

use objc2_foundation::{NSString, NSUserDefaults};
use snaploom::shortcut::{DEFAULT, Shortcut};
use std::cell::RefCell;

struct Registration(Ref);
impl Drop for Registration {
    fn drop(&mut self) {
        unsafe {
            UnregisterEventHotKey(self.0);
        }
    }
}

#[derive(Default)]
struct Registry {
    handle: Option<Registration>,
    serial: u32,
    ready: bool,
}
thread_local! {static REGISTRY:RefCell<Registry>=RefCell::new(Registry::default());}
fn key() -> &'static NSString {
    objc2_foundation::ns_string!("globalShortcut0")
}
pub fn current() -> Shortcut {
    let prefs = NSUserDefaults::standardUserDefaults();
    Shortcut::from_code(prefs.integerForKey(key()) as u32).unwrap_or(DEFAULT)
}
impl Registry {
    fn register(&mut self, shortcut: Shortcut) -> Result<Registration, String> {
        if !self.ready {
            return Err("系统快捷键服务不可用".into());
        }
        self.serial = self.serial.wrapping_add(1);
        let id = self.serial;
        let mut handle = std::ptr::null_mut();
        let rc = unsafe {
            RegisterEventHotKey(
                shortcut.0,
                shortcut.1,
                Pair(SIGNATURE, id),
                GetApplicationEventTarget(),
                0,
                &mut handle,
            )
        };
        if rc == 0 {
            Ok(Registration(handle))
        } else {
            Err(format!("{} 无法注册，请换一个组合键", shortcut.label()))
        }
    }
}
pub fn install() -> Result<(), String> {
    REGISTRY.with_borrow_mut(|reg| {
        reg.ready = unsafe {
            InstallEventHandler(
                GetApplicationEventTarget(),
                pressed,
                1,
                &Pair(KEYBOARD, 5),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            ) == 0
        };
        reg.handle = Some(reg.register(current())?);
        Ok(())
    })
}
pub fn change(new: Shortcut) -> Result<(), String> {
    REGISTRY.with_borrow_mut(|reg| {
        if current() != new || reg.handle.is_none() {
            // Don't surrender the old key until registration succeeds.
            reg.handle = Some(reg.register(new)?);
            NSUserDefaults::standardUserDefaults().setInteger_forKey(new.code() as isize, key());
        }
        Ok(())
    })
}
pub fn reset() -> Result<(), String> {
    change(DEFAULT)
}
