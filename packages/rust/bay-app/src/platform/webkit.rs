//! WebKit pages (macOS only): their downloads, permissions, external apps, site settings and cookies.

#[cfg(target_os = "macos")]
pub(crate) use bay_engine::macos::webkit::*;

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) use unsupported::*;

/// Windows and Linux have Chromium pages only (capabilities::webkit_pages): no id is WebKit's, nothing is reported,
/// and every request answers as WebKit's stand-in does (null, or nothing to change).
#[cfg(any(target_os = "windows", target_os = "linux"))]
#[allow(dead_code)]
mod unsupported {
    use serde_json::Value;

    pub(crate) use bay_engine::host::WebKitEvent as Event;

    pub(crate) fn is_download(_id: &str) -> bool {
        false
    }
    pub(crate) fn is_permission(_id: &str) -> bool {
        false
    }
    pub(crate) fn is_external_app(_id: &str) -> bool {
        false
    }
    pub(crate) fn start(_handler: impl Fn(Event) + 'static) {}
    pub(crate) fn resolve_permission(_id: &str, _result: &str, _remember: bool) {}
    pub(crate) fn resolve_external_app(_id: &str, _open: bool, _remember: bool) {}
    pub(crate) fn download_command(_action: &str, _id: &str) {}
    pub(crate) fn external_app_allowances(_profile: &str) -> Value {
        Value::Null
    }
    pub(crate) fn remove_external_app_allowance(_profile: &str, _origin: &str, _scheme: &str) {}
    pub(crate) fn end_private_session(_profile: &str) {}
    pub(crate) fn site_settings(_profile: &str, _origin: &str) -> Value {
        Value::Null
    }
    pub(crate) fn set_site_setting(_profile: &str, _origin: &str, _kind: &str, _value: &str) {}
    pub(crate) fn clear_browsing_data(
        _profile: &str,
        _types: Value,
        _since: Option<f64>,
        done: impl FnOnce() + 'static,
    ) {
        done();
    }
    pub(crate) fn set_fraud_warnings(_on: bool) {}
    pub(crate) fn set_zoom(_profile: &str, _host: &str, _zoom: f64) {}
    pub(crate) fn passkey_access() -> Value {
        Value::Null
    }
    pub(crate) fn request_passkey_access(done: impl FnOnce(Value) + 'static) {
        done(Value::Null);
    }
    pub(crate) fn site_cookies(
        _engine: &str,
        _profile: &str,
        _site: &str,
        done: impl FnOnce(Value) + 'static,
    ) {
        done(Value::Null);
    }
    pub(crate) fn apply_site_cookies(
        _engine: &str,
        _profile: &str,
        _set: Value,
        _remove: Value,
        done: impl FnOnce(Value) + 'static,
    ) {
        done(Value::Null);
    }
}
