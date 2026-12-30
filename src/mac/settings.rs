use super::{STATE, hotkey, login, main_thread, ui::rect};
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, rc::Retained, sel};
use objc2_app_kit::*;
use objc2_foundation::*;
use objc2_service_management::SMAppServiceStatus as LoginStatus;
use snaploom::shortcut::{ALT, CMD, CTRL, SHIFT, Shortcut};
use std::cell::{Cell, OnceCell};

const HELP: &str = "点击快捷键后按下新组合，Esc 取消。支持单独使用 F1–F20。";
thread_local! {static WINDOW:OnceCell<Retained<Preferences>>=const{OnceCell::new()};}
pub fn hidden() -> bool {
    NSUserDefaults::standardUserDefaults().boolForKey(ns_string!("hideStatusIcon"))
}
pub fn refresh_menu() {
    let Some(item) = STATE.with_borrow(|s| s.status.clone()) else {
        return;
    };
    item.setVisible(!hidden());
    if let Some(entry) = item
        .menu(main_thread())
        .and_then(|menu| menu.itemWithTag(1))
    {
        entry.setTitle(&NSString::from_str(&format!(
            "截图      {}",
            hotkey::current().label()
        )));
    }
}
pub fn show() {
    WINDOW.with(|slot| {
        let window = slot.get_or_init(Preferences::create);
        window.update(false, HELP);
        window.refresh_login();
        NSApplication::sharedApplication(main_thread()).activate();
        window.center();
        window.makeKeyAndOrderFront(None);
        window.orderFrontRegardless();
    })
}
pub fn intercept() -> bool {
    WINDOW.with(|slot| {
        let Some(w) = slot.get() else { return false };
        if !w.isKeyWindow() || !w.ivars().editing.get() {
            return false;
        }
        w.accept(hotkey::current());
        true
    })
}

struct Elements {
    button: Retained<NSButton>,
    info: Retained<NSTextField>,
    login: Retained<NSButton>,
    login_hint: Retained<NSTextField>,
}
#[derive(Default)]
struct State {
    editing: Cell<bool>,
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
        fn choose(&self,_:&NSButton){
            self.update(true,"请按新的组合键，或按 Esc 取消");
        }
        #[unsafe(method(resetKeys:))]
        fn reset(&self,_:&NSButton){
            match hotkey::reset(){
                Ok(())=>self.update(false,"已恢复默认快捷键"),
                Err(e)=>self.update(false,&e),
            }
        }
        #[unsafe(method(toggleIcon:))]
        fn toggle_icon(&self,b:&NSButton){
            NSUserDefaults::standardUserDefaults().setBool_forKey(b.state()!=NSControlStateValueOn,ns_string!("hideStatusIcon"));
            self.update(false,HELP);
        }
        #[unsafe(method(becomeKeyWindow))]
        fn became_key(&self) {
            unsafe { let _: () = msg_send![super(self), becomeKeyWindow]; }
            self.refresh_login();
        }
        #[unsafe(method(toggleLogin:))]
        fn toggle_login(&self,b:&NSButton) {
            self.update(false,HELP);
            let result = login::set_enabled(b.state() == NSControlStateValueOn);
            self.refresh_login();
            if let Err(e) = result { super::message(&e) }
        }
        #[unsafe(method(manageLogin:))]
        fn manage_login(&self,_:&NSButton) {
            self.update(false,HELP);
            login::manage();
        }
        #[unsafe(method(quitNow:))]
        fn quit(&self,_:&NSButton){super::action(9)}
        #[unsafe(method(sendEvent:))]
        fn send(&self,e:&NSEvent){
            if self.ivars().editing.get() && e.r#type()==NSEventType::KeyDown{
                if e.keyCode()==53 {self.update(false,HELP);return}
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
    fn refresh_login(&self) {
        let Some(v) = self.ivars().views.get() else {
            return;
        };
        let status = login::status();
        v.login.setState(if status == LoginStatus::Enabled {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
        let hint = match status {
            LoginStatus::Enabled => "登录后在后台运行，退出应用不会关闭此设置。",
            LoginStatus::NotRegistered => "开启后，登录这台 Mac 时自动在后台运行。",
            LoginStatus::RequiresApproval => "需要系统批准，请在「登录项」中允许 Snaploom。",
            _ => "登录项不可用，请从「应用程序」打开 Snaploom。",
        };
        v.login_hint.setStringValue(&NSString::from_str(hint));
    }
    fn update(&self, editing: bool, message: &str) {
        self.ivars().editing.set(editing);
        let Some(v) = self.ivars().views.get() else {
            return;
        };
        let title = if editing {
            "等待按键…".into()
        } else {
            hotkey::current().label()
        };
        v.button.setTitle(&NSString::from_str(&title));
        v.info.setStringValue(&NSString::from_str(message));
        refresh_menu();
    }
    fn accept(&self, key: Shortcut) {
        if !self.ivars().editing.get() {
            return;
        }
        match hotkey::change(key) {
            Ok(()) => self.update(false, "快捷键已保存，立即生效"),
            Err(e) => self.update(true, &e),
        }
    }

    fn create() -> Retained<Self> {
        let mtm = main_thread();
        let this = Self::alloc(mtm).set_ivars(State::default());
        let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable;
        let window: Retained<Self> = unsafe {
            msg_send![super(this),initWithContentRect:rect(0.,0.,442.,358.),styleMask:style,backing:NSBackingStoreType::Buffered,defer:false]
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
        label("截图快捷键", 24., 313., 16., true);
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
        label("唤起截图", 25., 269., 14., false);
        let trigger = button("", sel!(chooseKey:), rect(222., 265., 196., 32.));
        let info = label(HELP, 25., 229., 12., false);
        info.setTextColor(Some(&NSColor::secondaryLabelColor()));
        let show = unsafe {
            NSButton::checkboxWithTitle_target_action(
                ns_string!("在菜单栏显示 Snaploom 图标"),
                Some(&window),
                Some(sel!(toggleIcon:)),
                mtm,
            )
        };
        show.setFrame(rect(24., 187., 390., 26.));
        show.setState(if hidden() { 0 } else { 1 });
        content.addSubview(&show);
        let hint = label(
            "隐藏后，仍可用快捷键截图。重新打开应用即可进入设置。",
            25.,
            160.,
            12.,
            false,
        );
        hint.setTextColor(Some(&NSColor::secondaryLabelColor()));
        let login = unsafe {
            NSButton::checkboxWithTitle_target_action(
                ns_string!("登录时自动启动 Snaploom"),
                Some(&window),
                Some(sel!(toggleLogin:)),
                mtm,
            )
        };
        login.setFrame(rect(24., 111., 244., 26.));
        content.addSubview(&login);
        button(
            "管理登录项…",
            sel!(manageLogin:),
            rect(282., 108., 136., 32.),
        );
        let login_hint = label("", 25., 84., 12., false);
        login_hint.setTextColor(Some(&NSColor::secondaryLabelColor()));
        button(
            "恢复默认快捷键",
            sel!(resetKeys:),
            rect(20., 22., 150., 32.),
        );
        button("退出 Snaploom", sel!(quitNow:), rect(275., 22., 145., 32.));
        let _ = window.ivars().views.set(Elements {
            button: trigger,
            info,
            login,
            login_hint,
        });
        window
    }
}
