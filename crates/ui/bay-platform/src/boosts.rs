//! Boosts: the CSS and scripts pages get, and a page's live boost style.

#[cfg(target_os = "macos")]
pub use bay_engine::macos::boosts::*;

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub use chromium::*;

#[cfg(any(target_os = "windows", target_os = "linux"))]
mod chromium {
    use serde_json::{Value, json};

    use crate::page_host::send;
    use crate::shell::PageView;

    pub fn set_boosts(boosts: &Value) {
        send("BayCEF", "setBoosts", json!([boosts]));
    }

    /// The live style edit while a boost is open; saved boosts still apply through `set_boosts`.
    pub fn set_boost_style(page: &PageView, css: &str) {
        crate::page_host::send_page(page, "setBoostStyle", json!([css]));
    }
}

/// Whether the page at `url` can have a Boost.
pub fn available(url: &str) -> bool {
    bay_runtime::boosts::for_url(url).is_some() && crate::data_dir().is_some()
}
