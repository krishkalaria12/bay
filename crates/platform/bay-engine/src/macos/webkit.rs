//! WebKit's side outside a page (swift/WebKitServices.swift): its downloads, permissions, links to other apps, cookies,
//! private sessions and passkeys (packages/chromium/src/webkit.ts, siteCookies.ts). Its requests' ids say they're
//! WebKit's. Main thread only.

use std::rc::Rc;

use bay_engine_api::verbs::{self, Verb};
use serde_json::{Value, json};

use super::swift::{ask, call, subscribe};

pub use crate::host::WebKitEvent as Event;

pub fn is_download(id: &str) -> bool {
    id.starts_with("wk-download-")
}

pub fn is_permission(id: &str) -> bool {
    id.starts_with("wk-permission-")
}

pub fn is_external_app(id: &str) -> bool {
    id.starts_with("wk-external-")
}

/// Starts WebKit's side for the app's life: its reports come to `handler`, and its pages get the ad blocker's rules.
pub fn start(handler: impl Fn(Event) + 'static) {
    let handler = Rc::new(handler);
    let hear = |sent, event: fn(Value) -> Event| {
        let handler = handler.clone();
        subscribe(sent, move |payload| handler(event(payload)));
    };
    hear(verbs::Event::WebkitOnDownload, Event::Download);
    hear(verbs::Event::WebkitOnPermission, Event::Permission);
    hear(
        verbs::Event::WebkitOnPermissionDismissed,
        Event::PermissionDismissed,
    );
    ask(Verb::WebkitStart, &json!({}));
}

pub fn resolve_permission(id: &str, result: &str, remember: bool) {
    let args = json!({ "id": id, "result": result, "remember": remember });
    ask(Verb::WebkitResolvePermission, &args);
}

pub fn resolve_external_app(id: &str, open: bool, remember: bool) {
    let args = json!({ "id": id, "open": open, "remember": remember });
    ask(Verb::WebkitResolveExternalApp, &args);
}

/// "pause", "resume" or "cancel".
pub fn download_command(action: &str, id: &str) {
    let args = json!({ "action": action, "id": id });
    ask(Verb::WebkitDownloadCommand, &args);
}

/// The links a profile's WebKit pages may always open in an app, as `[{origin, scheme, app, icon}]`.
pub fn external_app_allowances(profile: &str) -> Value {
    ask(
        Verb::WebkitExternalAppAllowances,
        &json!({ "profile": profile }),
    )
}

pub fn remove_external_app_allowance(profile: &str, origin: &str, scheme: &str) {
    let args = json!({ "profile": profile, "origin": origin, "scheme": scheme });
    ask(Verb::WebkitRemoveExternalAppAllowance, &args);
}

/// A private window closed: its WebKit pages' data, kept in memory, goes.
pub fn end_private_session(profile: &str) {
    ask(
        Verb::WebkitEndPrivateSession,
        &json!({ "session": profile }),
    );
}

/// The camera's and microphone's answers for a site, as the engine's site settings have theirs.
pub fn site_settings(profile: &str, origin: &str) -> Value {
    let args = json!({ "profile": profile, "origin": origin });
    ask(Verb::WebkitSitePermissions, &args)
}

pub fn set_site_setting(profile: &str, origin: &str, kind: &str, value: &str) {
    let args = json!({ "profile": profile, "origin": origin, "kind": kind, "value": value });
    ask(Verb::WebkitSetSitePermission, &args);
}

pub fn clear_browsing_data(
    profile: &str,
    types: Value,
    since: Option<f64>,
    done: impl FnOnce() + 'static,
) {
    let args = json!({ "profile": profile, "types": types, "since": since.unwrap_or(0.) });
    call(Verb::WebkitClearBrowsingData, &args, move |_| done());
}

/// Warn about deceptive sites, for new pages and the open ones.
pub fn set_fraud_warnings(on: bool) {
    ask(Verb::WebkitSetFraudWarnings, &json!({ "on": on }));
}

/// The zoom a host's WebKit pages of a profile open at.
pub fn set_zoom(profile: &str, host: &str, zoom: f64) {
    let args = json!({ "profile": profile, "host": host, "zoom": zoom });
    ask(Verb::WebkitSetZoom, &args);
}

/// Whether pages can use the Mac's passkeys: `{entitled, status}`, null without WebKit.
pub fn passkey_access() -> Value {
    ask(Verb::WebkitPasskeyAccess, &json!({}))
}

/// Asks macOS for the person's permission to use them.
pub fn request_passkey_access(done: impl FnOnce(Value) + 'static) {
    call(Verb::WebkitRequestPasskeyAccess, &json!({}), done);
}

/// A site's cookies in one engine's store ("chromium" or "webkit") for a profile; null when they can't be read.
pub fn site_cookies(engine: &str, profile: &str, site: &str, done: impl FnOnce(Value) + 'static) {
    let args = json!({ "engine": engine, "profile": profile, "site": site });
    call(Verb::WebkitSiteCookies, &args, done);
}

/// Writes `set` and removes `remove` in one engine's store; the answer has the counts, or is null or an error.
pub fn apply_site_cookies(
    engine: &str,
    profile: &str,
    set: Value,
    remove: Value,
    done: impl FnOnce(Value) + 'static,
) {
    let args = json!({ "engine": engine, "profile": profile, "set": set, "remove": remove });
    call(Verb::WebkitApplySiteCookies, &args, done);
}
