//! What the app reads from macOS beyond the windows (src/macos/system.mm): Calendar access, the calendars and their
//! events (packages/desktop/ios/Calendar.swift), and the app's icon (AppIcon.swift). Main thread only.

use std::ffi::{CStr, CString, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};

type Granted = unsafe extern "C" fn(*mut c_void, bool);

#[cfg(not(bay_engine_stub))]
unsafe extern "C" {
    fn bay_system_key_code(key: *const c_char) -> i32;
    fn bay_system_calendar_status() -> i32;
    fn bay_system_calendars() -> *mut c_char;
    fn bay_system_calendar_request(context: *mut c_void, done: Granted);
    fn bay_system_calendar_events(start: f64, end: f64, ids: *const c_char) -> *mut c_char;
    fn bay_system_calendar_changed() -> bool;
    fn bay_system_set_app_icon(bytes: *const u8, length: usize);
    fn bay_system_default_string(key: *const c_char) -> *mut c_char;
    fn bay_system_set_default_string(key: *const c_char, value: *const c_char);
    fn bay_system_open_url(address: *const c_char) -> bool;
    fn bay_system_choose_folder(prompt: *const c_char, message: *const c_char) -> *mut c_char;
    fn free(pointer: *mut c_void);
}

#[cfg(bay_engine_stub)]
use stub::*;

/// Without the engine framework there's no Calendar access and the icon stays.
#[cfg(bay_engine_stub)]
mod stub {
    use std::ffi::{c_char, c_void};
    use std::ptr;

    pub(super) unsafe fn bay_system_key_code(_: *const c_char) -> i32 {
        -1
    }
    pub(super) unsafe fn bay_system_calendar_status() -> i32 {
        0
    }
    pub(super) unsafe fn bay_system_calendars() -> *mut c_char {
        ptr::null_mut()
    }
    pub(super) unsafe fn bay_system_calendar_request(context: *mut c_void, done: super::Granted) {
        // SAFETY: the context is the reply the caller boxed; answering takes it back.
        unsafe { done(context, false) }
    }
    pub(super) unsafe fn bay_system_calendar_events(
        _: f64,
        _: f64,
        _: *const c_char,
    ) -> *mut c_char {
        ptr::null_mut()
    }
    pub(super) unsafe fn bay_system_calendar_changed() -> bool {
        false
    }
    pub(super) unsafe fn bay_system_set_app_icon(_: *const u8, _: usize) {}
    pub(super) unsafe fn bay_system_default_string(_: *const c_char) -> *mut c_char {
        ptr::null_mut()
    }
    pub(super) unsafe fn bay_system_set_default_string(_: *const c_char, _: *const c_char) {}
    pub(super) unsafe fn bay_system_open_url(_: *const c_char) -> bool {
        false
    }
    pub(super) unsafe fn bay_system_choose_folder(
        _: *const c_char,
        _: *const c_char,
    ) -> *mut c_char {
        ptr::null_mut()
    }
    pub(super) unsafe fn free(_: *mut c_void) {}
}

/// Whether the app may read the person's calendars (EKAuthorizationStatus), asked without a prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalendarAccess {
    NotAsked,
    Full,
    WriteOnly,
    Denied,
    Restricted,
}

pub fn calendar_access() -> CalendarAccess {
    // SAFETY: main thread; reads the status only.
    match unsafe { bay_system_calendar_status() } {
        1 => CalendarAccess::Full,
        2 => CalendarAccess::WriteOnly,
        3 => CalendarAccess::Denied,
        4 => CalendarAccess::Restricted,
        _ => CalendarAccess::NotAsked,
    }
}

fn owned_text(raw: *mut c_char) -> Option<String> {
    if raw.is_null() {
        return None;
    }
    // SAFETY: a strdup'd NUL-terminated string from system.mm, freed once here.
    let text = unsafe { CStr::from_ptr(raw) }
        .to_string_lossy()
        .into_owned();
    // SAFETY: as above.
    unsafe { free(raw.cast()) };
    Some(text)
}

/// The calendars, each `{id, title, color, account, owned}`; none without full access.
pub fn calendars() -> Vec<serde_json::Value> {
    // SAFETY: main thread.
    owned_text(unsafe { bay_system_calendars() })
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

/// The events from `start` to `end` (ms since 1970) in the calendars named (all when none are), as JSON
/// (Calendar.swift's events); none without full access. It never asks for access.
pub fn calendar_events(start: f64, end: f64, ids: &[String]) -> String {
    let ids = c(&serde_json::json!(ids).to_string());
    // SAFETY: main thread; the string lives through the call.
    owned_text(unsafe { bay_system_calendar_events(start, end, ids.as_ptr()) })
        .unwrap_or_else(|| "[]".to_owned())
}

/// Whether the calendar changed since the last ask (EKEventStoreChanged, watched once events were read).
pub fn calendar_changed() -> bool {
    // SAFETY: reads and clears a flag.
    unsafe { bay_system_calendar_changed() }
}

unsafe extern "C" fn granted(context: *mut c_void, answer: bool) {
    // SAFETY: the context `request_calendar_access` boxed, given back once.
    let done = unsafe { Box::from_raw(context as *mut Box<dyn FnOnce(bool)>) };
    let _ = catch_unwind(AssertUnwindSafe(move || done(answer)));
}

/// Asks the person for Calendar access (macOS shows its prompt); `done` hears whether it was given.
pub fn request_calendar_access(done: impl FnOnce(bool) + 'static) {
    let done: Box<dyn FnOnce(bool)> = Box::new(done);
    let context = Box::into_raw(Box::new(done)) as *mut c_void;
    // SAFETY: main thread; `granted` takes the context back once.
    unsafe { bay_system_calendar_request(context, granted) }
}

/// Shows `png` as the app's icon in the Dock and the app switcher (None: the bundle's own). This process only.
pub fn set_app_icon(png: Option<&[u8]>) {
    let (pointer, length) = png.map_or((std::ptr::null(), 0), |b| (b.as_ptr(), b.len()));
    // SAFETY: main thread; the bytes are read during the call.
    unsafe { bay_system_set_app_icon(pointer, length) }
}

fn c(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

/// A string from this app's own defaults (its bundle id's domain).
pub fn default_string(key: &str) -> Option<String> {
    let key = c(key);
    // SAFETY: main thread; a strdup'd string or null comes back.
    owned_text(unsafe { bay_system_default_string(key.as_ptr()) })
}

/// Writes a string to this app's own defaults.
pub fn set_default_string(key: &str, value: &str) {
    let (key, value) = (c(key), c(value));
    // SAFETY: main thread; both strings live through the call.
    unsafe { bay_system_set_default_string(key.as_ptr(), value.as_ptr()) }
}

/// Opens `address` in the app that handles it (System Settings' Privacy pane); whether it opened.
pub fn open_url(address: &str) -> bool {
    let address = c(address);
    // SAFETY: main thread; the string lives through the call.
    unsafe { bay_system_open_url(address.as_ptr()) }
}

/// A folder the person picks in an open panel that says `message` (None when they cancel).
pub fn choose_folder(prompt: &str, message: &str) -> Option<String> {
    let (prompt, message) = (c(prompt), c(message));
    // SAFETY: main thread; a strdup'd path or null comes back.
    owned_text(unsafe { bay_system_choose_folder(prompt.as_ptr(), message.as_ptr()) })
}

/// A character's virtual key in the current keyboard layout, for a global shortcut.
pub fn key_code(key: &str) -> Option<u16> {
    let key = CString::new(key).ok()?;
    // SAFETY: a live nul-terminated string, read synchronously on the main thread.
    u16::try_from(unsafe { bay_system_key_code(key.as_ptr()) }).ok()
}
