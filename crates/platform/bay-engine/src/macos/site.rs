//! What the page's chrome asks of macOS and the host glue (src/macos/site.mm): the share sheet and the search engine a
//! page's menu names. Main thread only.

use std::ffi::{CString, c_char, c_void};

use super::shell::PageView;

#[cfg(not(bay_engine_stub))]
unsafe extern "C" {
    fn bay_site_blocking_repair(page: *mut c_void, origin: *const c_char, pause: i32) -> i32;
    fn bay_site_share(page: *mut c_void, address: *const c_char, title: *const c_char);
    fn bay_site_set_search_engine_name(name: *const c_char);
}

// Builds without the engine's framework (tests of the crates above) ask nothing.
#[cfg(bay_engine_stub)]
unsafe fn bay_site_blocking_repair(_: *mut c_void, _: *const c_char, _: i32) -> i32 {
    -1
}
#[cfg(bay_engine_stub)]
unsafe fn bay_site_share(_: *mut c_void, _: *const c_char, _: *const c_char) {}
#[cfg(bay_engine_stub)]
unsafe fn bay_site_set_search_engine_name(_: *const c_char) {}

fn c(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

/// Query or change this live tab's pause. Older NNCore and WebKit return None.
pub fn blocking_repair(
    page: &PageView,
    origin: &str,
    pause: Option<bool>,
    done: impl FnOnce(Option<bool>) + 'static,
) {
    let origin = c(origin);
    // SAFETY: main thread, the bridge reads the string synchronously.
    let status = unsafe {
        bay_site_blocking_repair(
            page.view().as_ptr(),
            origin.as_ptr(),
            pause.map_or(-1, i32::from),
        )
    };
    done(match status {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    });
}

/// The share sheet for an address, in the page's window (SharePicker).
pub fn share(page: &PageView, url: &str, title: &str) {
    let (url, title) = (c(url), c(title));
    // SAFETY: a live view, main thread; the bridge copies the strings.
    unsafe { bay_site_share(page.view().as_ptr(), url.as_ptr(), title.as_ptr()) }
}

/// The engine a page's "Search … for" menu item names (setSearchEngineName).
pub fn set_search_engine_name(name: &str) {
    let name = c(name);
    // SAFETY: main thread; the bridge copies the string.
    unsafe { bay_site_set_search_engine_name(name.as_ptr()) }
}
