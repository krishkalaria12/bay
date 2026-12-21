//! What the app reads from macOS beyond the windows (src/macos/system.mm): Calendar access, the calendars and their
//! events (packages/desktop/macos/Calendar.swift), and the app's icon (settings/panes/app_icon.rs). Main thread only.

use std::ffi::{CString, c_char, c_void};

use super::ffi::{BoolReply, bool_reply, box_reply, c, extern_or_stub, owned};

pub use crate::host::CalendarAccess;

extern_or_stub! {
    fn bay_system_key_code(key: *const c_char) -> i32 = -1;
    fn bay_system_calendar_status() -> i32;
    fn bay_system_calendars() -> *mut c_char;
    fn bay_system_calendar_request(context: *mut c_void, done: BoolReply) = unsafe { done(context, false) };
    fn bay_system_calendar_events(start: f64, end: f64, ids: *const c_char) -> *mut c_char;
    fn bay_system_calendar_changed() -> bool;
    fn bay_system_set_app_icon(bytes: *const u8, length: usize);
    fn bay_system_default_string(key: *const c_char) -> *mut c_char;
    fn bay_system_set_default_string(key: *const c_char, value: *const c_char);
    fn bay_system_open_url(address: *const c_char) -> bool;
    fn bay_system_choose_folder(prompt: *const c_char, message: *const c_char) -> *mut c_char;
}

pub fn calendar_access() -> CalendarAccess {
    match unsafe { bay_system_calendar_status() } {
        1 => CalendarAccess::Full,
        2 => CalendarAccess::WriteOnly,
        3 => CalendarAccess::Denied,
        4 => CalendarAccess::Restricted,
        _ => CalendarAccess::NotAsked,
    }
}

/// The calendars, each `{id, title, color, account, owned}`; none without full access.
pub fn calendars() -> Vec<serde_json::Value> {
    owned(unsafe { bay_system_calendars() })
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

/// The events from `start` to `end` (ms since 1970) in the calendars named (all when none are), as JSON
/// (Calendar.swift's events); none without full access. It never asks for access.
pub fn calendar_events(start: f64, end: f64, ids: &[String]) -> String {
    let ids = c(&serde_json::json!(ids).to_string());
    owned(unsafe { bay_system_calendar_events(start, end, ids.as_ptr()) })
        .unwrap_or_else(|| "[]".to_owned())
}

/// Whether the calendar changed since the last ask (EKEventStoreChanged, watched once events were read).
pub fn calendar_changed() -> bool {
    unsafe { bay_system_calendar_changed() }
}

/// Asks the person for Calendar access (macOS shows its prompt); `done` hears whether it was given.
pub fn request_calendar_access(done: impl FnOnce(bool) + 'static) {
    unsafe { bay_system_calendar_request(box_reply(done), bool_reply) }
}

/// Shows `png` as the app's icon in the Dock and the app switcher (None: the bundle's own). This process only.
pub fn set_app_icon(png: Option<&[u8]>) {
    let (pointer, length) = png.map_or((std::ptr::null(), 0), |b| (b.as_ptr(), b.len()));
    unsafe { bay_system_set_app_icon(pointer, length) }
}

/// A string from this app's own defaults (its bundle id's domain).
pub fn default_string(key: &str) -> Option<String> {
    let key = c(key);
    owned(unsafe { bay_system_default_string(key.as_ptr()) })
}

/// Writes a string to this app's own defaults.
pub fn set_default_string(key: &str, value: &str) {
    let (key, value) = (c(key), c(value));
    unsafe { bay_system_set_default_string(key.as_ptr(), value.as_ptr()) }
}

/// Opens `address` in the app that handles it (System Settings' Privacy pane); whether it opened.
pub fn open_url(address: &str) -> bool {
    let address = c(address);
    unsafe { bay_system_open_url(address.as_ptr()) }
}

/// A folder the person picks in an open panel that says `message` (None when they cancel).
pub fn choose_folder(prompt: &str, message: &str) -> Option<String> {
    let (prompt, message) = (c(prompt), c(message));
    owned(unsafe { bay_system_choose_folder(prompt.as_ptr(), message.as_ptr()) })
}

/// A character's virtual key in the current keyboard layout, for a global shortcut.
pub fn key_code(key: &str) -> Option<u16> {
    let key = CString::new(key).ok()?;
    u16::try_from(unsafe { bay_system_key_code(key.as_ptr()) }).ok()
}
