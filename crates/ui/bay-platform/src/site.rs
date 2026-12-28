//! Site controls the host draws: the share sheet and the search engine's name.

#[cfg(target_os = "macos")]
pub use bay_engine::macos::site::*;

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub use chromium::*;

#[cfg(any(target_os = "windows", target_os = "linux"))]
mod chromium {
    use serde_json::json;

    use crate::page_host::{page_unsupported, send};
    use crate::shell::PageView;

    /// Query or change the pause through this page's lease. Older hosts return no status.
    pub fn blocking_repair(
        page: &PageView,
        origin: &str,
        pause: Option<bool>,
        done: impl FnOnce(Option<bool>) + 'static,
    ) {
        page.call("blockingRepair", &json!([origin, pause]), move |reply| {
            done(reply.ok().and_then(|v| v.as_bool()));
        });
    }

    /// No system share sheet here (capabilities::share_sheet): the Share control is hidden.
    pub fn share(_page: &PageView, _url: &str, _title: &str) {
        page_unsupported("site::share");
    }

    pub fn set_search_engine_name(name: &str) {
        send("BayCEF", "setSearchEngineName", json!([name]));
    }
}
