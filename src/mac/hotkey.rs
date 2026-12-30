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
    dispatch2::DispatchQueue::main().exec_async(move || super::action(id.1 as isize));
    0
}

pub fn install() -> Vec<&'static str> {
    let mut failed = Vec::new();
    let null = std::ptr::null_mut();
    // Application event target and registrations live until process exit.
    unsafe {
        let target = GetApplicationEventTarget();
        if InstallEventHandler(
            target,
            pressed,
            1,
            &Pair(KEYBOARD, 5),
            null,
            std::ptr::null_mut(),
        ) != 0
        {
            return vec!["全部快捷键"];
        }
        for (code, id, name) in [(0, 1, "⌃⌥A"), (1, 2, "⌃⌥S"), (5, 3, "⌃⌥G"), (35, 4, "⌃⌥P")]
        {
            let mut handle = null;
            if RegisterEventHotKey(
                code,
                (1 << 12) | (1 << 11),
                Pair(SIGNATURE, id),
                target,
                0,
                &mut handle,
            ) != 0
            {
                failed.push(name);
            }
        }
    }
    failed
}
