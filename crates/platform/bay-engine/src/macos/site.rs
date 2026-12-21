//! What the page's chrome asks of macOS and the host glue (src/macos/site.mm): the share sheet and the search engine a
//! page's menu names. Main thread only.

use std::ffi::{c_char, c_void};

use super::ffi::{c, extern_or_stub};
use super::shell::PageView;

extern_or_stub! {
    fn bay_site_share(page: *mut c_void, address: *const c_char, title: *const c_char);
    fn bay_site_set_search_engine_name(name: *const c_char);
}

/// The share sheet for an address, in the page's window (SharePicker).
pub fn share(page: &PageView, url: &str, title: &str) {
    let (url, title) = (c(url), c(title));
    unsafe { bay_site_share(page.view().as_ptr(), url.as_ptr(), title.as_ptr()) }
}

/// The engine a page's "Search … for" menu item names (setSearchEngineName).
pub fn set_search_engine_name(name: &str) {
    let name = c(name);
    unsafe { bay_site_set_search_engine_name(name.as_ptr()) }
}
