//! Page capture: screenshots, image copies, portraits, markup and quote cards.

#[cfg(target_os = "macos")]
pub(crate) use bay_engine::macos::capture::{
    MarkupPreview, PreparedMarkupPreview, backing_scale, markup, page_image, page_screenshot,
    portrait, quote_card,
};

#[cfg(target_os = "macos")]
pub(crate) fn copy_image(path: &str, done: impl FnOnce(bool) + 'static) {
    done(bay_engine::macos::capture::copy_image(path));
}
#[cfg(target_os = "macos")]
pub(crate) fn copy_png(data: &str, done: impl FnOnce(bool) + 'static) {
    done(bay_engine::macos::capture::copy_png(data));
}
#[cfg(target_os = "macos")]
pub(crate) fn copy_quote(path: &str, url: &str, done: impl FnOnce(bool) + 'static) {
    done(bay_engine::macos::capture::copy_quote(path, url));
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) use chromium::*;

/// Portraits, markup and quote cards are drawn by Core Graphics on the Mac; Windows/Linux have no renderer for them
/// yet, so they answer None and the capture UI reports that it couldn't make the image.
#[cfg(any(target_os = "windows", target_os = "linux"))]
mod chromium {
    use serde_json::{Value, json};

    use crate::platform::shell::PageView;

    pub(crate) fn page_image(
        page: &PageView,
        options: &Value,
        done: impl FnOnce(Option<Value>) + 'static,
    ) {
        page.call("captureImage", &json!([options]), move |answer| {
            done(answer.ok().filter(|v| !v.is_null()))
        });
    }

    pub(crate) fn page_screenshot(page: &PageView, done: impl FnOnce(Option<String>) + 'static) {
        page.call("captureScreenshot", &json!([]), move |answer| {
            done(answer.ok().and_then(|v| v.as_str().map(str::to_owned)))
        });
    }

    pub(crate) fn backing_scale(page: &PageView) -> f64 {
        page.backing_scale()
    }

    fn file_base64(path: &str) -> Option<String> {
        use base64::Engine as _;
        let bytes = std::fs::read(path).ok()?;
        Some(base64::engine::general_purpose::STANDARD.encode(bytes))
    }

    pub(crate) fn copy_image(path: &str, done: impl FnOnce(bool) + 'static) {
        match file_base64(path) {
            Some(data) => copy_png(&data, done),
            None => done(false),
        }
    }

    pub(crate) fn copy_png(base64: &str, done: impl FnOnce(bool) + 'static) {
        if base64.is_empty() {
            return done(false);
        }
        bay_engine::chromium::services::call(
            "BayShell",
            "copyImage",
            &json!([base64]),
            move |answer| done(answer.is_ok_and(|v| v != false)),
        );
    }

    pub(crate) fn portrait(_path: &str, _colors: &[String], _dark: bool) -> Option<Value> {
        None
    }

    pub(crate) fn markup(_path: &str, _marks: &str, _pixels_per_point: f64) -> Option<Value> {
        None
    }

    pub(crate) struct PreparedMarkupPreview;

    impl PreparedMarkupPreview {
        pub(crate) fn new(
            _source: &[u8],
            _source_size: (u32, u32),
            _size: (u32, u32),
        ) -> Option<Self> {
            None
        }
    }

    pub(crate) struct MarkupPreview;

    impl MarkupPreview {
        pub(crate) fn new(_prepared: PreparedMarkupPreview) -> Option<Self> {
            None
        }

        pub(crate) fn draw(&mut self, _marks: &str, _pixels_per_point: f64) -> Option<Vec<u8>> {
            None
        }
    }

    pub(crate) fn quote_card(
        _text: &str,
        _title: &str,
        _url: &str,
        _colors: &[String],
        _dark: bool,
    ) -> Option<Value> {
        None
    }

    pub(crate) fn copy_quote(path: &str, url: &str, done: impl FnOnce(bool) + 'static) {
        let Some(data) = file_base64(path) else {
            return done(false);
        };
        bay_engine::chromium::services::call(
            "BayShell",
            "copyImage",
            &json!([data, url]),
            move |answer| done(answer.is_ok_and(|v| v != false)),
        );
    }
}
