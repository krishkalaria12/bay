//! The store's data as a chain's records and back (sync/adapters.ts and its siblings), one adapter a kind. Each reads
//! the store in one short piece of work and makes the records of it on sync's thread; applying records checks, in the
//! piece that changes the store, that it still holds what was read, and leaves them for the next cycle when it doesn't.

mod bookmarks;
mod boosts;
mod devices;
mod history;
mod link_rules;
mod local_files;
mod passwords;
mod pinned;
mod settings;
mod spaces;

#[cfg(test)]
mod apply_tests;

use std::sync::Arc;

use bay_state::JsNumber;
use indexmap::IndexMap;
use serde_json::{Value, json};

pub use bookmarks::{BookmarksAdapter, BookmarksSyncState};
pub use boosts::{BoostsAdapter, normalize_boost};
pub use devices::{DeviceAdapter, DeviceTabsAdapter, device_tabs};
pub use history::{HISTORY_WINDOW_MS, HistoryAdapter, HistorySyncState, history_expired};
pub use link_rules::{LinkRulesAdapter, resolve_link_rule_spaces};
pub use local_files::{LocalFilesAdapter, LocalFilesSyncState};
pub use passwords::{PasswordsAdapter, PasswordsState, SavedLogin};
pub use pinned::{PinnedAdapter, PinnedSyncState};
pub use settings::{SYNCED_SETTINGS, SettingsAdapter};
pub use spaces::{ProfileRecord, SpacesAdapter};

/// Each local space's profile id on the chain, as it is now.
pub type Links = Arc<dyn Fn() -> IndexMap<String, String> + Send + Sync>;

/// A record's value under a key, when it's text.
fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

/// A number as JavaScript writes it: whole ones without a fraction.
fn number(value: f64) -> Value {
    json!(JsNumber(value))
}

/// Whether a place can be ordered against others (order.ts writes no other): one that can't is given a new one.
fn valid_position(position: &str) -> bool {
    !position.is_empty()
        && position.bytes().all(|b| b.is_ascii_alphanumeric())
        && !position.ends_with('0')
}
