//! Bay's browser import readers, one copy for every desktop: each takes another browser's profile (or an exported
//! file) and gives the JSON the app's import reads, the same shape on macOS (`packages/import/ios`) and on Windows and
//! Linux. On Windows and Linux, `desktop` also finds the browsers and opens their secrets (DPAPI, Secret Service,
//! KWallet); macOS's Swift host keeps its own, with the Keychain and the macOS-only sources (Safari, Dia). Every reader
//! is checked against the shared fixtures (`packages/import/fixtures/wire`).

mod arc;
pub mod browsers;
mod crypto;
pub mod desktop;
mod discovery;
mod failure;
pub mod ffi;
mod firefox_logins;
mod readers;
mod secrets;
mod sessions;
mod snapshot;

pub use arc::{arc_sidebar, arc_sidebar_from_json};
pub use discovery::{DiscoveryOptions, available, profiles};
pub use failure::Failure;
pub use firefox_logins::{firefox_logins, firefox_logins_from_json, firefox_master_key};
pub use readers::{
    Cancel, HistoryOptions, chromium_bookmarks, chromium_time, extensions, firefox_bookmarks,
    history, parse_netscape_bookmarks, parse_passwords_csv,
};
pub use secrets::{
    Opener, Plain, Secrets, Sink, Unlock, chromium_autofill, chromium_cookies, chromium_logins,
    firefox_cookies,
};
pub use sessions::{
    chromium_tabs, firefox_tabs, firefox_tabs_from_json, zen_spaces, zen_spaces_from_json,
};
pub use snapshot::Snapshot;

/// Wipes what a value held (primary passwords, saved passwords, card numbers, cookies).
pub fn wipe(value: &mut serde_json::Value) {
    use zeroize::Zeroize;
    match value {
        serde_json::Value::String(text) => text.zeroize(),
        serde_json::Value::Array(items) => items.iter_mut().for_each(wipe),
        serde_json::Value::Object(fields) => fields.values_mut().for_each(wipe),
        _ => {}
    }
}
