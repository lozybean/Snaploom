//! Only the user's explicit switch can register or remove the main app.
//! Never mirror this state in defaults. System Settings may change it.
use objc2_core_services::{keyAELaunchedAsLogInItem, keyAEPropData};
use objc2_foundation::NSAppleEventManager;
use objc2_service_management::{SMAppService, SMAppServiceStatus as Status};
use snaploom::Result;

pub fn launched_at_login() -> bool {
    // AERegistry.h: keyAEPropData and keyAELaunchedAsLogInItem.
    let event = NSAppleEventManager::sharedAppleEventManager().currentAppleEvent();
    match event {
        Some(event) => event
            .paramDescriptorForKeyword(keyAEPropData)
            .is_some_and(|d| d.enumCodeValue() == keyAELaunchedAsLogInItem),
        // The login service can start an agent without an Open Application
        // event. A subsequent manual reopen still shows Preferences.
        None => status() == Status::Enabled,
    }
}

pub fn status() -> Status {
    // SAFETY: available since macOS 13. The caller is the signed main bundle.
    unsafe { SMAppService::mainAppService().status() }
}

pub fn manage() {
    unsafe { SMAppService::openSystemSettingsLoginItems() }
}

pub fn set_enabled(enabled: bool) -> Result<()> {
    let service = unsafe { SMAppService::mainAppService() };
    let current = unsafe { service.status() };
    if enabled && current == Status::RequiresApproval {
        manage();
        return Ok(());
    }
    if (enabled && current == Status::Enabled) || (!enabled && current == Status::NotRegistered) {
        return Ok(());
    }
    let result = unsafe {
        if enabled {
            service.registerAndReturnError()
        } else {
            service.unregisterAndReturnError()
        }
    };
    let actual = unsafe { service.status() };
    if enabled && actual == Status::RequiresApproval {
        manage();
        return Ok(());
    }
    if actual
        == (if enabled {
            Status::Enabled
        } else {
            Status::NotRegistered
        })
    {
        return Ok(());
    }
    result.map_err(|e| {
        format!(
            "无法更改登录项。{}\n请从「应用程序」打开 Snaploom，再检查系统的登录项设置。",
            e.localizedDescription()
        )
    })
}
