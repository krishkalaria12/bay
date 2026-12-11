//! WebKit pages (macOS only): their downloads, permissions, external apps, site settings and cookies.

#[cfg(target_os = "macos")]
pub use bay_engine::macos::webkit::*;

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub use unsupported::*;

/// Windows and Linux have Chromium pages only (capabilities::webkit_pages): no id is WebKit's, nothing is reported,
/// and every request answers as WebKit's stand-in does (null, or nothing to change).
#[cfg(any(target_os = "windows", target_os = "linux"))]
mod unsupported {
    use serde_json::Value;

    pub use bay_engine::host::WebKitEvent as Event;

    pub fn is_download(_id: &str) -> bool {
        false
    }
    pub fn start(_handler: impl Fn(Event) + 'static) {}
    pub fn download_command(_action: &str, _id: &str) {}
    pub fn end_private_session(_profile: &str) {}
    pub fn site_settings(_profile: &str, _origin: &str) -> Value {
        Value::Null
    }
    pub fn set_site_setting(_profile: &str, _origin: &str, _kind: &str, _value: &str) {}
    pub fn set_fraud_warnings(_on: bool) {}
    pub fn set_zoom(_profile: &str, _host: &str, _zoom: f64) {}
    pub fn passkey_access() -> Value {
        Value::Null
    }
    pub fn request_passkey_access(done: impl FnOnce(Value) + 'static) {
        done(Value::Null);
    }
    pub fn site_cookies(
        _engine: &str,
        _profile: &str,
        _site: &str,
        done: impl FnOnce(Value) + 'static,
    ) {
        done(Value::Null);
    }
    pub fn apply_site_cookies(
        _engine: &str,
        _profile: &str,
        _set: Value,
        _remove: Value,
        done: impl FnOnce(Value) + 'static,
    ) {
        done(Value::Null);
    }
}
