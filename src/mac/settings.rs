use super::{STATE, hotkey, main_thread, ui::rect};
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, rc::Retained, sel};
use objc2_app_kit::*;
use objc2_foundation::*;
use snaploom::shortcut::{ACTIONS, ALT, CMD, CTRL, SHIFT, Shortcut};
use std::cell::{Cell, OnceCell};

const HELP: &str = "点击快捷键后按下新组合，Esc 取消。支持单独使用 F1–F20。";
thread_local! {static WINDOW:OnceCell<Retained<Preferences>>=const{OnceCell::new()};}
pub fn hidden() -> bool {
    NSUserDefaults::standardUserDefaults().boolForKey(ns_string!("hideStatusIcon"))
}
pub fn refresh_menu() {
    let (item, recording) = STATE.with_borrow(|s| (s.status.clone(), s.recording.is_some()));
    let Some(item) = item else { return };
    item.setVisible(!hidden() || recording);
    if let Some(menu) = item.menu(main_thread()) {
        for (i, key) in hotkey::current().into_iter().enumerate() {
            if let Some(entry) = menu.itemWithTag(i as isize + 1) {
                entry.setTitle(&NSString::from_str(&format!(
                    "{}      {}",
                    ACTIONS[i],
                    key.label()
                )));
            }
        }
    }
}
pub fn show() {
    WINDOW.with(|slot| {
        let window = slot.get_or_init(Preferences::create);
        window.update(None, HELP);
        NSApplication::sharedApplication(main_thread()).activate();
        window.center();
        window.makeKeyAndOrderFront(None);
        window.orderFrontRegardless();
    })
}
pub fn intercept(id: isize) -> bool {
    WINDOW.with(|slot| {
        let Some(w) = slot.get() else { return false };
        if !w.isKeyWindow() || w.ivars().editing.get().is_none() {
            return false;
        }
        w.accept(hotkey::current()[id as usize - 1]);
        true
    })
}

struct Elements {
    buttons: Vec<Retained<NSButton>>,
    info: Retained<NSTextField>,
}
#[derive(Default)]
struct State {
    editing: Cell<Option<usize>>,
    views: OnceCell<Elements>,
}
define_class!(
    #[unsafe(super=NSWindow)]
    #[thread_kind=MainThreadOnly]
    #[name="SnaploomPreferences"]
    #[ivars=State]
    struct Preferences;
    impl Preferences{
        #[unsafe(method(chooseKey:))]
        fn choose(&self,b:&NSButton){
            self.update(Some(b.tag() as usize),"请按新的组合键，或按 Esc 取消");
        }
        #[unsafe(method(resetKeys:))]
        fn reset(&self,_:&NSButton){
            match hotkey::reset(){
                Ok(())=>self.update(None,"已恢复默认快捷键"),
                Err(e)=>self.update(None,&e),
            }
        }
        #[unsafe(method(toggleIcon:))]
        fn toggle_icon(&self,b:&NSButton){
            NSUserDefaults::standardUserDefaults().setBool_forKey(b.state()!=NSControlStateValueOn,ns_string!("hideStatusIcon"));
            self.update(None,HELP);
        }
        #[unsafe(method(quitNow:))]
        fn quit(&self,_:&NSButton){super::action(9)}
        #[unsafe(method(sendEvent:))]
        fn send(&self,e:&NSEvent){
            if self.ivars().editing.get().is_some() && e.r#type()==NSEventType::KeyDown{
                if e.keyCode()==53 {self.update(None,HELP);return}
                let mut code=e.keyCode() as u32;
                for (flag,mask) in [(NSEventModifierFlags::Command,CMD),(NSEventModifierFlags::Shift,SHIFT),
                    (NSEventModifierFlags::Option,ALT),(NSEventModifierFlags::Control,CTRL)]{
                    if e.modifierFlags().contains(flag){code|=mask}
                }
                match Shortcut::from_code(code){
                    Some(key)=>self.accept(key),
                    None=>self.update(self.ivars().editing.get(),"请搭配 ⌘、⌃ 或 ⌥ 使用，或选择功能键"),
                }
                return
            }
            unsafe{let _:()=msg_send![super(self),sendEvent:e];}
        }
    }
);
impl Preferences {
    fn update(&self, editing: Option<usize>, message: &str) {
        self.ivars().editing.set(editing);
        let Some(v) = self.ivars().views.get() else {
            return;
        };
        for (i, shortcut) in hotkey::current().into_iter().enumerate() {
            let label = if Some(i) == editing {
                "等待按键…".to_owned()
            } else {
                shortcut.label()
            };
            v.buttons[i].setTitle(&NSString::from_str(&label));
        }
        v.info.setStringValue(&NSString::from_str(message));
        refresh_menu();
    }
    fn accept(&self, key: Shortcut) {
        let Some(i) = self.ivars().editing.get() else {
            return;
        };
        match hotkey::change(i, key) {
            Ok(()) => self.update(None, "快捷键已保存，立即生效"),
            Err(e) => self.update(Some(i), &e),
        }
    }

    fn create() -> Retained<Self> {
        let mtm = main_thread();
        let this = Self::alloc(mtm).set_ivars(State::default());
        let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable;
        let window: Retained<Self> = unsafe {
            msg_send![super(this),initWithContentRect:rect(0.,0.,442.,402.),styleMask:style,backing:NSBackingStoreType::Buffered,defer:false]
        };
        unsafe { window.setReleasedWhenClosed(false) }
        window.setTitle(ns_string!("Snaploom 设置"));
        let content = window.contentView().unwrap();
        let label = |title: &str, x: f64, y: f64, size: f64, bold: bool| {
            let field = NSTextField::labelWithString(&NSString::from_str(title), mtm);
            let font = if bold {
                NSFont::boldSystemFontOfSize(size)
            } else {
                NSFont::systemFontOfSize(size)
            };
            field.setFont(Some(&font));
            field.setFrame(rect(
                x,
                y,
                if size == 14. && !bold { 165. } else { 395. },
                22.,
            ));
            content.addSubview(&field);
            field
        };
        label("全局快捷键", 24., 357., 16., true);
        let button = |title: &str, selector, frame| {
            let b = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &NSString::from_str(title),
                    Some(&window),
                    Some(selector),
                    mtm,
                )
            };
            b.setFrame(frame);
            content.addSubview(&b);
            b
        };
        let mut buttons = Vec::new();
        for (i, action) in ACTIONS.iter().enumerate() {
            let y = 309. - i as f64 * 40.;
            label(action, 25., y + 4., 14., false);
            let b = button("", sel!(chooseKey:), rect(222., y, 196., 32.));
            b.setTag(i as isize);
            buttons.push(b);
        }
        let info = label(HELP, 25., 153., 12., false);
        info.setTextColor(Some(&NSColor::secondaryLabelColor()));
        let show = unsafe {
            NSButton::checkboxWithTitle_target_action(
                ns_string!("在菜单栏显示 Snaploom 图标"),
                Some(&window),
                Some(sel!(toggleIcon:)),
                mtm,
            )
        };
        show.setFrame(rect(24., 111., 390., 26.));
        show.setState(if hidden() { 0 } else { 1 });
        content.addSubview(&show);
        let hint = label(
            "隐藏后，重新打开应用可进入设置。录制期间会显示状态。",
            25.,
            84.,
            12.,
            false,
        );
        hint.setTextColor(Some(&NSColor::secondaryLabelColor()));
        button(
            "恢复默认快捷键",
            sel!(resetKeys:),
            rect(20., 22., 150., 32.),
        );
        button("退出 Snaploom", sel!(quitNow:), rect(275., 22., 145., 32.));
        let _ = window.ivars().views.set(Elements { buttons, info });
        window
    }
}
