//! The existing Chromium Boost hooks, outside the service dispatcher.

use std::ffi::{CString, c_char, c_void};

use serde_json::Value;

use super::shell::PageView;

#[cfg(not(bay_engine_stub))]
unsafe extern "C" {
    fn bay_boosts_set_all(json: *const c_char);
    fn bay_boosts_set_style(page: *mut c_void, css: *const c_char);
}

#[cfg(bay_engine_stub)]
unsafe fn bay_boosts_set_all(_: *const c_char) {}
#[cfg(bay_engine_stub)]
unsafe fn bay_boosts_set_style(_: *mut c_void, _: *const c_char) {}

/// Sets all enabled Boost descriptors, as `NNCoreWebView.setBoosts` receives them.
pub fn set_boosts(boosts: &Value) {
    let json = CString::new(boosts.to_string()).unwrap_or_default();
    // SAFETY: main thread; the host copies the string before returning.
    unsafe { bay_boosts_set_all(json.as_ptr()) }
}

/// Updates one live Chromium page's CSS; other engines leave the page unchanged.
pub fn set_boost_style(page: &PageView, css: &str) {
    let css = CString::new(css.replace('\0', "")).unwrap_or_default();
    // SAFETY: the view is live and the host copies CSS before returning, on the main thread.
    unsafe { bay_boosts_set_style(page.view().as_ptr(), css.as_ptr()) }
}
