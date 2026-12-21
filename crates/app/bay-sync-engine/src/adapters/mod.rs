//! The store's data as a chain's records and back (sync/adapters.ts and its siblings), one adapter a kind.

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

use bay_core::sync::order::assign_positions;
use bay_core::sync::scope::Extraction;
use bay_state::Browser;
use indexmap::IndexMap;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::host::{Host, on_store};

pub use bookmarks::BookmarksAdapter;
pub use boosts::{BoostsAdapter, normalize_boost};
pub use devices::{DeviceAdapter, DeviceTabsAdapter, device_tabs};
pub(crate) use devices::{DeviceRecord, TabsRecord};
pub use history::{HISTORY_WINDOW_MS, HistoryAdapter, history_expired};
pub use link_rules::{LinkRulesAdapter, resolve_link_rule_spaces};
pub use local_files::LocalFilesAdapter;
pub use passwords::{PasswordsAdapter, PasswordsState, SavedLogin};
pub use pinned::PinnedAdapter;
pub use settings::{SYNCED_SETTINGS, SettingsAdapter};
pub use spaces::{ProfileRecord, SpacesAdapter};

/// Each local space's profile id on the chain, as it is now.
pub type Links = Arc<dyn Fn() -> IndexMap<String, String> + Send + Sync>;

pub(crate) fn from_val<T: DeserializeOwned>(value: &Value) -> Option<T> {
    serde_json::from_value(value.clone()).ok()
}

pub(crate) fn extraction(values: IndexMap<String, Value>) -> Extraction {
    Extraction {
        values,
        ignore: None,
    }
}

/// Whether a place can be ordered against others (order.ts writes no other): one that can't is given a new one.
pub(crate) fn valid_position(position: &str) -> bool {
    !position.is_empty()
        && position.bytes().all(|b| b.is_ascii_alphanumeric())
        && !position.ends_with('0')
}

/// Assigns fractional positions for `items`, keeping any valid previous position `prev` returns.
pub(crate) fn positions_for<T>(items: &[T], prev: impl Fn(&T) -> Option<String>) -> Vec<String> {
    let known: Vec<Option<String>> = items
        .iter()
        .map(|i| prev(i).filter(|p| valid_position(p)))
        .collect();
    assign_positions(&known)
}

/// Runs `commit` on the store only if `snapshot(b)` still equals `expected`.
pub(crate) fn apply_if_unchanged<S: PartialEq + Send + 'static>(
    host: &Arc<dyn Host>,
    expected: Option<S>,
    snapshot: impl Fn(&Browser) -> S + Send + 'static,
    commit: impl FnOnce(&mut Browser) -> bool + Send + 'static,
) -> bool {
    let Some(expected) = expected else {
        return false;
    };
    on_store(host, move |b| snapshot(b) == expected && commit(b)).unwrap_or(false)
}
