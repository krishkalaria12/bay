//! The Mac's ties that reach a page (mac.mm): what the user did with a page's notification. Main thread only.

use std::ffi::{CString, c_char, c_void};

use super::shell::PageView;

#[cfg(not(bay_engine_stub))]
unsafe extern "C" {
    fn bay_mac_page_notification_action(
        page: *mut c_void,
        id: *const c_char,
        action: *const c_char,
    );
}

// Builds without the engine's framework have no pages to tell.
#[cfg(bay_engine_stub)]
unsafe fn bay_mac_page_notification_action(_: *mut c_void, _: *const c_char, _: *const c_char) {}

fn c(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

/// The page hears that the user clicked ("click") or closed ("close") its notification `id`.
pub fn notification_action(page: &PageView, id: &str, action: &str) {
    let (id, action) = (c(id), c(action));
    // SAFETY: a live view, main thread; the strings live through the call.
    unsafe { bay_mac_page_notification_action(page.view().as_ptr(), id.as_ptr(), action.as_ptr()) }
}
