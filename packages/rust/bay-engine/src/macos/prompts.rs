//! The page's prompts (src/macos/prompts.mm): the host glue's events (permission requests and their dismissals, device
//! choosers, and the rest NNCoreHost's eventHandler and chromeUIHandler send) as name and JSON, and the answers to
//! them. Main thread only.

use std::cell::RefCell;
#[cfg(not(bay_engine_stub))]
use std::ffi::c_void;
use std::ffi::{CStr, CString, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};

use super::shell::PageView;

type HostHandler = unsafe extern "C" fn(*const c_char, *const c_char);

#[cfg(not(bay_engine_stub))]
unsafe extern "C" {
    fn bay_prompts_set_handler(handler: HostHandler);
    fn bay_prompts_resolve_permission(id: *const c_char, result: *const c_char, remember: bool);
    fn bay_prompts_resolve_external_app(id: *const c_char, open: bool, remember: bool);
    fn bay_prompts_chooser_select(id: i32, index: i32);
    fn bay_prompts_chooser_action(id: i32, action: *const c_char);
    fn bay_prompts_show_autofill_suggestions(browser_id: i32, passwords: bool) -> bool;
    fn bay_prompts_page_resolve_password(
        page: *mut c_void,
        action: *const c_char,
        username: *const c_char,
    );
    fn bay_prompts_page_resolve_autofill(
        page: *mut c_void,
        id: std::ffi::c_long,
        action: *const c_char,
    );
    fn bay_prompts_page_open_blocked_popup(page: *mut c_void, id: *const c_char, always: bool);
    fn bay_prompts_page_make_active(page: *mut c_void) -> bool;
    fn bay_prompts_dev_bluetooth_chooser(browser_id: i32, unauthorized: bool) -> bool;
    fn bay_prompts_dev_records() -> *mut c_char;
    fn free(pointer: *mut c_void);
}

#[cfg(bay_engine_stub)]
use stub::*;

/// Without the engine framework nothing asks and answers go nowhere.
#[cfg(bay_engine_stub)]
mod stub {
    use std::ffi::{c_char, c_long, c_void};
    use std::ptr;

    pub(super) unsafe fn bay_prompts_set_handler(_: super::HostHandler) {}
    pub(super) unsafe fn bay_prompts_resolve_permission(
        _: *const c_char,
        _: *const c_char,
        _: bool,
    ) {
    }
    pub(super) unsafe fn bay_prompts_resolve_external_app(_: *const c_char, _: bool, _: bool) {}
    pub(super) unsafe fn bay_prompts_chooser_select(_: i32, _: i32) {}
    pub(super) unsafe fn bay_prompts_chooser_action(_: i32, _: *const c_char) {}
    pub(super) unsafe fn bay_prompts_show_autofill_suggestions(_: i32, _: bool) -> bool {
        false
    }
    pub(super) unsafe fn bay_prompts_page_resolve_password(
        _: *mut c_void,
        _: *const c_char,
        _: *const c_char,
    ) {
    }
    pub(super) unsafe fn bay_prompts_page_resolve_autofill(
        _: *mut c_void,
        _: c_long,
        _: *const c_char,
    ) {
    }
    pub(super) unsafe fn bay_prompts_page_open_blocked_popup(
        _: *mut c_void,
        _: *const c_char,
        _: bool,
    ) {
    }
    pub(super) unsafe fn bay_prompts_page_make_active(_: *mut c_void) -> bool {
        false
    }
    pub(super) unsafe fn bay_prompts_dev_bluetooth_chooser(_: i32, _: bool) -> bool {
        false
    }
    pub(super) unsafe fn bay_prompts_dev_records() -> *mut c_char {
        ptr::null_mut()
    }
    pub(super) unsafe fn free(_: *mut c_void) {}
}

type HostSink = Box<dyn Fn(&str, &str)>;

thread_local! {
    static HOST_SINK: RefCell<Option<HostSink>> = const { RefCell::new(None) };
}

fn c(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

fn text(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    // SAFETY: the glue passes NUL-terminated UTF-8 valid for the call.
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

unsafe extern "C" fn host_event(name: *const c_char, json: *const c_char) {
    let (name, json) = (text(name), text(json));
    HOST_SINK.with(|sink| {
        if let Ok(sink) = sink.try_borrow()
            && let Some(sink) = sink.as_ref()
        {
            let _ = catch_unwind(AssertUnwindSafe(|| sink(&name, &json)));
        }
    });
}

/// The host glue's events go to `handler` from now on: "permission", "permissionDismissed", "deviceChooser",
/// "contentBlocker", "castDialog", "castRoutes", "sidePanel", with their JSON payloads. A handler mustn't answer
/// synchronously (the glue can report from inside an answer), so the app queues what it hears.
pub fn on_host_event(handler: impl Fn(&str, &str) + 'static) {
    HOST_SINK.with_borrow_mut(|sink| *sink = Some(Box::new(handler)));
    // SAFETY: `host_event` reads the sink this thread keeps.
    unsafe { bay_prompts_set_handler(host_event) };
}

/// A permission request answered: "accept", "deny" or "dismiss"; `remember` keeps it for the site.
pub fn resolve_permission(id: &str, result: &str, remember: bool) {
    if super::webkit::is_permission(id) {
        return super::webkit::resolve_permission(id, result, remember);
    }
    let (id, result) = (c(id), c(result));
    // SAFETY: main thread; the strings live through the call.
    unsafe { bay_prompts_resolve_permission(id.as_ptr(), result.as_ptr(), remember) }
}

/// An open-app prompt answered: Open or not, and whether to allow the site's links of that kind from now on.
pub fn resolve_external_app(id: &str, open: bool, remember: bool) {
    if super::webkit::is_external_app(id) {
        return super::webkit::resolve_external_app(id, open, remember);
    }
    let id = c(id);
    // SAFETY: as resolve_permission.
    unsafe { bay_prompts_resolve_external_app(id.as_ptr(), open, remember) }
}

/// A device chooser's option chosen (-1: a scanning prompt's OK).
pub fn chooser_select(id: i64, index: i32) {
    // SAFETY: main thread.
    unsafe { bay_prompts_chooser_select(id as i32, index) }
}

/// A device chooser's "cancel", "refresh" (Scan Again) or "settings" (Open Bluetooth Settings).
pub fn chooser_action(id: i64, action: &str) {
    let action = c(action);
    // SAFETY: as resolve_permission.
    unsafe { bay_prompts_chooser_action(id as i32, action.as_ptr()) }
}

/// Chrome's autofill suggestions under the page's focused field (passwords, or its addresses and cards): false when
/// it has none to show there.
pub fn show_autofill_suggestions(browser_id: i64, passwords: bool) -> bool {
    // SAFETY: main thread.
    unsafe { bay_prompts_show_autofill_suggestions(browser_id as i32, passwords) }
}

/// The page's password offer answered ("save", "update", "never", "nope", "dismiss"), with the username to save.
pub fn resolve_password(page: &PageView, action: &str, username: Option<&str>) {
    let action = c(action);
    let username = username.map(c);
    let username = username.as_ref().map_or(std::ptr::null(), |u| u.as_ptr());
    // SAFETY: a live view, main thread; the strings live through the call.
    unsafe { bay_prompts_page_resolve_password(page.view().as_ptr(), action.as_ptr(), username) }
}

/// The page's address or card offer `id` answered: "accept", "decline" or "dismiss".
pub fn resolve_autofill(page: &PageView, id: i64, action: &str) {
    let action = c(action);
    // SAFETY: as resolve_password.
    unsafe {
        bay_prompts_page_resolve_autofill(
            page.view().as_ptr(),
            id as std::ffi::c_long,
            action.as_ptr(),
        )
    }
}

/// A blocked pop-up opened; `always` allows the site's pop-ups from now on.
pub fn open_blocked_popup(page: &PageView, id: &str, always: bool) {
    let id = c(id);
    // SAFETY: as resolve_password.
    unsafe { bay_prompts_page_open_blocked_popup(page.view().as_ptr(), id.as_ptr(), always) }
}

/// The page's tab made the active one of its Chrome window, so Chrome opens its bubbles (save password) for it. False
/// before the page has a tab.
pub fn make_active(page: &PageView) -> bool {
    // SAFETY: as resolve_password.
    unsafe { bay_prompts_page_make_active(page.view().as_ptr()) }
}

/// Tests (--bay-test-bluetooth-chooser): Chrome's Bluetooth chooser for the tab, no adapter behind it.
pub fn dev_bluetooth_chooser(browser_id: i64, unauthorized: bool) -> bool {
    // SAFETY: main thread.
    unsafe { bay_prompts_dev_bluetooth_chooser(browser_id as i32, unauthorized) }
}

/// Tests: `{chooser: [what the test chooser told the page], launches: [app links recorded, not opened]}`.
pub fn dev_records() -> serde_json::Value {
    // SAFETY: main thread; a malloc'd string or null comes back, freed once here.
    let raw = unsafe { bay_prompts_dev_records() };
    if raw.is_null() {
        return serde_json::Value::Null;
    }
    let json = text(raw);
    // SAFETY: as above.
    unsafe { free(raw.cast()) };
    serde_json::from_str(&json).unwrap_or_default()
}
