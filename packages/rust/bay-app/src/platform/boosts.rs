//! Boosts: the CSS and scripts pages get, and a page's live boost style.

#[cfg(target_os = "macos")]
pub(crate) use bay_engine::macos::boosts::*;

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) use chromium::*;

#[cfg(any(target_os = "windows", target_os = "linux"))]
mod chromium {
    use serde_json::{Value, json};

    use crate::platform::page_host::send;
    use crate::platform::shell::PageView;

    pub(crate) fn set_boosts(boosts: &Value) {
        send("BayCEF", "setBoosts", json!([boosts]));
    }

    /// The live style edit while a boost is open; saved boosts still apply through `set_boosts`.
    pub(crate) fn set_boost_style(page: &PageView, css: &str) {
        crate::platform::page_host::send_page(page, "setBoostStyle", json!([css]));
    }
}
