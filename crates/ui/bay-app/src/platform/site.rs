//! Site controls the host draws: the share sheet and the search engine's name.

#[cfg(target_os = "macos")]
pub(crate) use bay_engine::macos::site::*;

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) use chromium::*;

#[cfg(any(target_os = "windows", target_os = "linux"))]
mod chromium {
    use serde_json::json;

    use crate::platform::page_host::{page_unsupported, send};
    use crate::platform::shell::PageView;

    /// No system share sheet here (capabilities::share_sheet): the Share control is hidden.
    pub(crate) fn share(_page: &PageView, _url: &str, _title: &str) {
        page_unsupported("site::share");
    }

    pub(crate) fn set_search_engine_name(name: &str) {
        send("BayCEF", "setSearchEngineName", json!([name]));
    }
}
