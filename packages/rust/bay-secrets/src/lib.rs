//! Secrets, where the Mac app keeps them (packages/desktop/ios/Keychain.swift, packages/sync/ios/Core/SyncKeyStore.swift),
//! so both apps share them on one Mac (D6):
//! - connected accounts: generic passwords of the service "Bay Connected Accounts", one per account;
//! - the sync key: a generic password of the service "Bay Sync Key", this device only, available after first unlock.
//!
//! A test instance (`BAY_DATA_DIR` set) keeps them in its data folder instead, never in its owner's login Keychain:
//! `Connected Accounts.json` (account → secret) and `sync-key-<account>`.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

#[cfg(target_os = "macos")]
mod keychain;

pub const CONNECTED_ACCOUNTS: &str = "Bay Connected Accounts";
pub const SYNC_KEY: &str = "Bay Sync Key";

/// Where secrets go: the login Keychain, or a test instance's data folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Secrets {
    Keychain,
    Folder(PathBuf),
}

impl Secrets {
    /// The process's: a test instance's folder when `BAY_DATA_DIR` names one (relative to the working directory if it
    /// isn't absolute), else the Keychain.
    pub fn for_process() -> Self {
        match std::env::var_os("BAY_DATA_DIR").filter(|d| !d.is_empty()) {
            Some(dir) => {
                let dir = PathBuf::from(dir);
                let dir = if dir.is_absolute() {
                    dir
                } else {
                    std::env::current_dir().unwrap_or_default().join(dir)
                };
                Self::Folder(dir)
            }
            None => Self::Keychain,
        }
    }

    fn sync_key_file(dir: &Path, account: &str) -> PathBuf {
        dir.join(format!("sync-key-{account}"))
    }

    fn accounts_file(dir: &Path) -> PathBuf {
        dir.join("Connected Accounts.json")
    }

    /// Nil when the file is there but unreadable, so a write then fails instead of dropping the other accounts.
    fn load_accounts(dir: &Path) -> Option<BTreeMap<String, String>> {
        let file = Self::accounts_file(dir);
        if !file.exists() {
            return Some(BTreeMap::new());
        }
        serde_json::from_slice(&std::fs::read(file).ok()?).ok()
    }

    fn write_private(path: &Path, bytes: &[u8]) -> bool {
        let Some(dir) = path.parent() else {
            return false;
        };
        let written = std::fs::create_dir_all(dir).is_ok()
            && tempfile::NamedTempFile::new_in(dir)
                .and_then(|mut f| {
                    f.write_all(bytes)?;
                    f.as_file().sync_all()?;
                    f.persist(path).map_err(|e| e.error)?;
                    Ok(())
                })
                .is_ok();
        #[cfg(unix)]
        if written {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        written
    }

    /// A connected account's secret.
    pub fn account(&self, account: &str) -> Option<String> {
        match self {
            Self::Folder(dir) => Self::load_accounts(dir)?.get(account).cloned(),
            Self::Keychain => {
                keychain_get(CONNECTED_ACCOUNTS, account).and_then(|d| String::from_utf8(d).ok())
            }
        }
    }

    /// Saves (or, with None, deletes) a connected account's secret; whether it took.
    pub fn set_account(&self, account: &str, secret: Option<&str>) -> bool {
        match self {
            Self::Folder(dir) => {
                let Some(mut accounts) = Self::load_accounts(dir) else {
                    return false;
                };
                match secret {
                    Some(s) => accounts.insert(account.to_owned(), s.to_owned()),
                    None => accounts.remove(account),
                };
                let json = serde_json::to_vec(&accounts).unwrap_or_default();
                Self::write_private(&Self::accounts_file(dir), &json)
            }
            Self::Keychain => match secret {
                Some(s) => keychain_set(CONNECTED_ACCOUNTS, account, s.as_bytes()),
                None => keychain_delete(CONNECTED_ACCOUNTS, account),
            },
        }
    }

    pub fn sync_key(&self, account: &str) -> Option<Vec<u8>> {
        match self {
            Self::Folder(dir) => std::fs::read(Self::sync_key_file(dir, account)).ok(),
            Self::Keychain => keychain_get(SYNC_KEY, account),
        }
    }

    pub fn save_sync_key(&self, account: &str, secret: &[u8]) -> bool {
        match self {
            Self::Folder(dir) => Self::write_private(&Self::sync_key_file(dir, account), secret),
            Self::Keychain => keychain_set(SYNC_KEY, account, secret),
        }
    }

    pub fn delete_sync_key(&self, account: &str) {
        match self {
            Self::Folder(dir) => {
                let _ = std::fs::remove_file(Self::sync_key_file(dir, account));
            }
            Self::Keychain => {
                keychain_delete(SYNC_KEY, account);
            }
        }
    }
}

#[cfg(target_os = "macos")]
use keychain::{delete as keychain_delete, get as keychain_get, set as keychain_set};

#[cfg(not(target_os = "macos"))]
fn keychain_get(_: &str, _: &str) -> Option<Vec<u8>> {
    None
}
#[cfg(not(target_os = "macos"))]
fn keychain_set(_: &str, _: &str, _: &[u8]) -> bool {
    false
}
#[cfg(not(target_os = "macos"))]
fn keychain_delete(_: &str, _: &str) -> bool {
    false
}
