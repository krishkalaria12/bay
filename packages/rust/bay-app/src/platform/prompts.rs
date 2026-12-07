//! Page prompts the engine raises: permissions, external apps, device choosers, passwords, autofill and popups.

#[cfg(target_os = "macos")]
pub(crate) use bay_engine::macos::prompts::*;

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) use chromium::*;

#[cfg(any(target_os = "windows", target_os = "linux"))]
mod chromium {
    use std::rc::Rc;

    use bay_engine::chromium::services as host;
    use serde_json::{Value, json};

    use crate::platform::page_host::send;
    use crate::platform::shell::PageView;

    /// Prompt events raised by HostSession: permissions (BayCEF) and device choosers (BayChromeUI).
    pub(crate) fn on_host_event(handler: impl Fn(&str, &str) + 'static) {
        let handler = Rc::new(handler);
        let cef = handler.clone();
        host::subscribe("BayCEF", move |event, payload| match event {
            "onPermission" => cef("permission", &payload.to_string()),
            "onPermissionDismissed" => cef("permissionDismissed", &payload.to_string()),
            _ => {}
        });
        host::subscribe("BayChromeUI", move |event, payload| {
            if event == "onDeviceChooser" {
                handler("deviceChooser", &payload.to_string());
            }
        });
    }

    pub(crate) fn resolve_permission(id: &str, result: &str, remember: bool) {
        send("BayCEF", "resolvePermission", json!([id, result, remember]));
    }

    pub(crate) fn resolve_external_app(id: &str, open: bool, remember: bool) {
        send("BayCEF", "resolveExternalApp", json!([id, open, remember]));
    }

    pub(crate) fn chooser_select(id: i64, index: i32) {
        send("BayChromeUI", "selectDevice", json!([id, index]));
    }

    /// "cancel", "refresh" (Scan Again) or "settings" (Bluetooth settings).
    pub(crate) fn chooser_action(id: i64, action: &str) {
        let method = match action {
            "cancel" => "cancelDeviceChooser",
            "refresh" => "refreshDeviceChooser",
            "settings" => "openBluetoothSettings",
            _ => return,
        };
        send("BayChromeUI", method, json!([id]));
    }

    /// Whether the host showed suggestions; false unless it answers at once.
    pub(crate) fn show_autofill_suggestions(browser_id: i64, passwords: bool) -> bool {
        host::ask(
            "BayChromeUI",
            "showAutofillSuggestions",
            &json!([browser_id, passwords]),
        )
        .is_ok_and(|shown| shown == true)
    }

    pub(crate) fn resolve_password(page: &PageView, action: &str, username: Option<&str>) {
        crate::platform::page_host::send_page(
            page,
            "resolvePasswordPrompt",
            json!([action, username, null]),
        );
    }

    pub(crate) fn resolve_autofill(page: &PageView, id: i64, action: &str) {
        crate::platform::page_host::send_page(page, "resolveAutofillPrompt", json!([id, action]));
    }

    pub(crate) fn open_blocked_popup(page: &PageView, id: &str, always: bool) {
        crate::platform::page_host::send_page(page, "openBlockedPopup", json!([id, always]));
    }

    pub(crate) fn make_active(_page: &PageView) -> bool {
        // TODO(root): call `page.activate()` once exposed on `bay_engine::chromium::shell::PageView`.
        false
    }

    pub(crate) fn dev_bluetooth_chooser(_browser_id: i64, _unauthorized: bool) -> bool {
        false
    }

    pub(crate) fn dev_records() -> Value {
        Value::Null
    }
}
