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
    dispatch2::DispatchQueue::main().exec_async(move || super::action((id.1 & 255) as isize));
    0
}

use objc2_foundation::{NSString, NSUserDefaults};
use snaploom::shortcut::{ACTIONS, DEFAULTS, Shortcut};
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
    handles: [Option<Registration>; 4],
    serial: u32,
    ready: bool,
}
thread_local! {static REGISTRY:RefCell<Registry>=RefCell::new(Registry::default());}
fn key(index: usize) -> objc2::rc::Retained<NSString> {
    NSString::from_str(&format!("globalShortcut{index}"))
}
pub fn current() -> [Shortcut; 4] {
    let prefs = NSUserDefaults::standardUserDefaults();
    std::array::from_fn(|i| {
        Shortcut::from_code(prefs.integerForKey(&key(i)) as u32).unwrap_or(DEFAULTS[i])
    })
}
impl Registry {
    fn register(&mut self, index: usize, shortcut: Shortcut) -> Result<Registration, String> {
        if !self.ready {
            return Err("系统快捷键服务不可用".into());
        }
        self.serial = self.serial.wrapping_add(1);
        let id = (self.serial << 8) | (index as u32 + 1);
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
pub fn install() -> Vec<String> {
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
        let mut errors = Vec::new();
        for (i, binding) in current().into_iter().enumerate() {
            match reg.register(i, binding) {
                Ok(h) => reg.handles[i] = Some(h),
                Err(_) => errors.push(binding.label()),
            }
        }
        errors
    })
}
pub fn change(index: usize, new: Shortcut) -> Result<(), String> {
    let previous = current();
    if let Some(i) = previous.iter().position(|value| *value == new)
        && i != index
    {
        return Err(format!("已用于「{}」，请换一个组合键", ACTIONS[i]));
    }
    REGISTRY.with_borrow_mut(|reg| {
        if previous[index] == new && reg.handles[index].is_some() {
            return Ok(());
        }
        // Keep the existing binding live until the system accepts the new one.
        let h = reg.register(index, new)?;
        reg.handles[index] = Some(h);
        NSUserDefaults::standardUserDefaults().setInteger_forKey(new.code() as isize, &key(index));
        Ok(())
    })
}
pub fn reset() -> Result<(), String> {
    REGISTRY.with_borrow_mut(|reg| {
        // A default key may currently be bound to a different Snaploom action.
        reg.handles = Default::default();
        for (i, binding) in DEFAULTS.into_iter().enumerate() {
            match reg.register(i, binding) {
                Ok(h) => reg.handles[i] = Some(h),
                Err(e) => {
                    reg.handles = Default::default();
                    for (i, key) in current().into_iter().enumerate() {
                        reg.handles[i] = reg.register(i, key).ok();
                    }
                    return Err(e);
                }
            }
        }
        for i in 0..4 {
            NSUserDefaults::standardUserDefaults().removeObjectForKey(&key(i))
        }
        Ok(())
    })
}
