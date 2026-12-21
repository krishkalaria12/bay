//! The page's prompts (src/macos/prompts.mm): the host glue's events (permission requests and their dismissals, device
//! choosers, and the rest NNCoreHost's eventHandler and chromeUIHandler send) as name and JSON, and the answers to
//! them. Main thread only.

use std::cell::RefCell;
use std::ffi::{c_char, c_long, c_void};

use super::ffi::{
    PairHandler, TextSink, as_ptr, c, dispatch_sink, extern_or_stub, owned_json, text,
};
use super::shell::PageView;

extern_or_stub! {
    fn bay_prompts_set_handler(handler: PairHandler);
    fn bay_prompts_resolve_permission(id: *const c_char, result: *const c_char, remember: bool);
    fn bay_prompts_resolve_external_app(id: *const c_char, open: bool, remember: bool);
    fn bay_prompts_chooser_select(id: i32, index: i32);
    fn bay_prompts_chooser_action(id: i32, action: *const c_char);
    fn bay_prompts_show_autofill_suggestions(browser_id: i32, passwords: bool) -> bool;
    fn bay_prompts_page_resolve_password(page: *mut c_void, action: *const c_char, username: *const c_char);
    fn bay_prompts_page_resolve_autofill(page: *mut c_void, id: c_long, action: *const c_char);
    fn bay_prompts_page_open_blocked_popup(page: *mut c_void, id: *const c_char, always: bool);
    fn bay_prompts_page_make_active(page: *mut c_void) -> bool;
    fn bay_prompts_dev_bluetooth_chooser(browser_id: i32, unauthorized: bool) -> bool;
    fn bay_prompts_dev_records() -> *mut c_char;
}

thread_local! {
    static HOST_SINK: TextSink = const { RefCell::new(None) };
}

unsafe extern "C" fn host_event(name: *const c_char, json: *const c_char) {
    let (name, json) = (text(name), text(json));
    dispatch_sink(&HOST_SINK, |sink| sink(&name, &json));
}

/// The host glue's events go to `handler` from now on: "permission", "permissionDismissed", "deviceChooser",
/// "contentBlocker", "castDialog", "castRoutes", "sidePanel", with their JSON payloads. A handler mustn't answer
/// synchronously (the glue can report from inside an answer), so the app queues what it hears.
pub fn on_host_event(handler: impl Fn(&str, &str) + 'static) {
    HOST_SINK.with_borrow_mut(|sink| *sink = Some(Box::new(handler)));
    unsafe { bay_prompts_set_handler(host_event) };
}

/// A permission request answered: "accept", "deny" or "dismiss"; `remember` keeps it for the site.
pub fn resolve_permission(id: &str, result: &str, remember: bool) {
    if super::webkit::is_permission(id) {
        return super::webkit::resolve_permission(id, result, remember);
    }
    let (id, result) = (c(id), c(result));
    unsafe { bay_prompts_resolve_permission(id.as_ptr(), result.as_ptr(), remember) }
}

/// An open-app prompt answered: Open or not, and whether to allow the site's links of that kind from now on.
pub fn resolve_external_app(id: &str, open: bool, remember: bool) {
    if super::webkit::is_external_app(id) {
        return super::webkit::resolve_external_app(id, open, remember);
    }
    let id = c(id);
    unsafe { bay_prompts_resolve_external_app(id.as_ptr(), open, remember) }
}

/// A device chooser's option chosen (-1: a scanning prompt's OK).
pub fn chooser_select(id: i64, index: i32) {
    unsafe { bay_prompts_chooser_select(id as i32, index) }
}

/// A device chooser's "cancel", "refresh" (Scan Again) or "settings" (Open Bluetooth Settings).
pub fn chooser_action(id: i64, action: &str) {
    let action = c(action);
    unsafe { bay_prompts_chooser_action(id as i32, action.as_ptr()) }
}

/// Chrome's autofill suggestions under the page's focused field (passwords, or its addresses and cards): false when
/// it has none to show there.
pub fn show_autofill_suggestions(browser_id: i64, passwords: bool) -> bool {
    unsafe { bay_prompts_show_autofill_suggestions(browser_id as i32, passwords) }
}

/// The page's password offer answered ("save", "update", "never", "nope", "dismiss"), with the username to save.
pub fn resolve_password(page: &PageView, action: &str, username: Option<&str>) {
    let (action, username) = (c(action), username.map(c));
    unsafe {
        bay_prompts_page_resolve_password(page.view().as_ptr(), action.as_ptr(), as_ptr(&username))
    }
}

/// The page's address or card offer `id` answered: "accept", "decline" or "dismiss".
pub fn resolve_autofill(page: &PageView, id: i64, action: &str) {
    let action = c(action);
    unsafe {
        bay_prompts_page_resolve_autofill(page.view().as_ptr(), id as c_long, action.as_ptr())
    }
}

/// A blocked pop-up opened; `always` allows the site's pop-ups from now on.
pub fn open_blocked_popup(page: &PageView, id: &str, always: bool) {
    let id = c(id);
    unsafe { bay_prompts_page_open_blocked_popup(page.view().as_ptr(), id.as_ptr(), always) }
}

/// The page's tab made the active one of its Chrome window, so Chrome opens its bubbles (save password) for it. False
/// before the page has a tab.
pub fn make_active(page: &PageView) -> bool {
    unsafe { bay_prompts_page_make_active(page.view().as_ptr()) }
}

/// Tests (--bay-test-bluetooth-chooser): Chrome's Bluetooth chooser for the tab, no adapter behind it.
pub fn dev_bluetooth_chooser(browser_id: i64, unauthorized: bool) -> bool {
    unsafe { bay_prompts_dev_bluetooth_chooser(browser_id as i32, unauthorized) }
}

/// Tests: `{chooser: [what the test chooser told the page], launches: [app links recorded, not opened]}`.
pub fn dev_records() -> serde_json::Value {
    owned_json(unsafe { bay_prompts_dev_records() }).unwrap_or_default()
}
