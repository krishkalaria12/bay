//! The desktop app's sync (apps/browser/src/sync): what the store holds of each kind of data turned into a chain's
//! records and back (`adapters`), the cycle that writes and reads them (`engine`), and the thread that runs it
//! (`worker`). The chain itself (records, clocks, order keys, sealed files, the relay, pairing) is bay-core's, which the
//! phones run too; its files and this device's own (sync.json, sync-state.nns, sync-journal.nns) are the React Native
//! app's, unchanged.
//!
//! No GPUI and no engine here: the app is the `Host`. The cycle runs on its own thread and reaches the store through the
//! host, a short piece of work at a time; what it read and what it changes are checked against each other, so an edit
//! made meanwhile is never lost (the records wait for the next cycle).

pub mod adapters;
mod doc;
mod engine;
mod folder;
mod host;
mod logins;
mod mirror;
pub mod ui;
mod vault;
mod worker;

pub use adapters::SavedLogin;
pub use bay_secrets::SecretError;
pub use doc::{DataTypes, ProfileLink};
pub use engine::{
    Found, KEYRING_LOCKED, KEYRING_UNAVAILABLE, KeyStore, LOCKED, PhraseOutcome, RESET,
    RemoteProfile, RemoteTab, RemoteTabs, Setup, SyncStatus, SyncUi, SyncedDevice,
};
pub use folder::{FolderInfo, Folders};
pub use host::{BoostsWork, Host, StoreWork, computer_name, is_local_relay, on_store};
pub use logins::{read_logins, safe_storage_key};
pub use vault::{FolderTransport, Vault};
pub use worker::{SyncHandle, start};

pub use bay_core::sync::pairing::{format_code, is_code, normalize_code};

/// How long after an edit the next cycle runs (SYNC_AFTER_EDIT_MS).
pub const AFTER_EDIT_MS: u64 = 3_000;
/// How long between cycles when nothing changes here (SYNC_CYCLE_MS).
pub const CYCLE_MS: u64 = 15_000;

#[cfg(test)]
mod tests;
