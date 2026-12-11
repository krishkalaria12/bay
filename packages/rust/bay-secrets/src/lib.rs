//! Secrets, where Bay's other apps on the same machine keep them, so the GPUI app reads and writes the same items (D6):
//! - connected accounts, one item per account;
//! - the sync key, one item per device id.
//!
//! macOS keeps them in the login Keychain as the Mac app does; Windows in Credential Manager and Linux in the Secret Service as the
//! Chromium engine's WebUI and sync service do. [`names`] has each platform's names and encodings.
//!
//! A test instance (`BAY_DATA_DIR` set) keeps them in its data folder instead, never in its owner's store:
//! `Connected Accounts.json` (account → secret) and `sync-key-<account>`.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

#[cfg(windows)]
mod credentials;
#[cfg(target_os = "macos")]
mod keychain;
#[cfg(target_os = "macos")]
pub use keychain::browser_safe_storage as keychain_safe_storage;
pub mod names;
#[cfg(target_os = "linux")]
mod secret_service;
#[cfg(target_os = "linux")]
pub use secret_service::browser_safe_storage;
#[cfg(any(target_os = "linux", test))]
mod session;

use names::Kind;
pub use names::{CONNECTED_ACCOUNTS, SYNC_KEY};

/// Why the store couldn't answer, where its API tells "locked" or "broken" apart from "not there".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretError {
    /// The store is there but locked, and stayed so: a dismissed unlock prompt, a locked keyring or Keychain.
    Locked,
    /// No store answered, or it failed: no Secret Service or libsecret, no Credential Manager for this logon, the
    /// Linux sync-key namespace not handed in yet.
    Unavailable,
    /// The name can't be stored, or the item holds what Bay never writes.
    Invalid,
}

impl std::fmt::Display for SecretError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Locked => "the secret store is locked",
            Self::Unavailable => "the secret store is unavailable",
            Self::Invalid => "the saved secret is invalid",
        })
    }
}

impl std::error::Error for SecretError {}

static SYNC_KEY_NAMESPACE: Mutex<Option<String>> = Mutex::new(None);

/// The namespace the host hands in for sync keys, which Linux's engine stores per user-data folder: the Chromium
/// user-data directory (`chrome::DIR_USER_DATA`). Until it's set, Linux
/// sync keys answer [`SecretError::Unavailable`] rather than miss the engine's items. Other platforms ignore it.
pub fn set_sync_key_namespace(namespace: impl Into<String>) {
    *SYNC_KEY_NAMESPACE
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(namespace.into()).filter(|n| !n.is_empty());
}

/// Overwrites a secret's bytes before they're freed, as the engine's backends do.
#[cfg(any(windows, target_os = "linux", test))]
fn wipe(bytes: &mut [u8]) {
    for byte in bytes.iter_mut() {
        // SAFETY: a valid, aligned byte of the slice.
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

#[cfg(target_os = "linux")]
fn sync_key_namespace() -> Option<String> {
    SYNC_KEY_NAMESPACE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// Where secrets go: the platform's store (the login Keychain, Credential Manager, the Secret Service), or a test
/// instance's data folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Secrets {
    Keychain,
    Folder(PathBuf),
}

impl Secrets {
    /// The process's: a test instance's folder when `BAY_DATA_DIR` names one (relative to the working directory if it
    /// isn't absolute), else the platform's store.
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

    /// A connected account's secret; None when it's missing or the store couldn't answer.
    pub fn account(&self, account: &str) -> Option<String> {
        self.try_account(account).ok().flatten()
    }

    /// A connected account's secret, telling a locked or unavailable store apart from a missing secret.
    pub fn try_account(&self, account: &str) -> Result<Option<String>, SecretError> {
        match self {
            Self::Folder(dir) => Ok(Self::load_accounts(dir)
                .ok_or(SecretError::Invalid)?
                .get(account)
                .cloned()),
            Self::Keychain => match store_get(Kind::ConnectedAccount, account)? {
                Some(d) => String::from_utf8(d)
                    .map(Some)
                    .map_err(|_| SecretError::Invalid),
                None => Ok(None),
            },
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
                Some(s) => store_set(Kind::ConnectedAccount, account, s.as_bytes()),
                None => store_delete(Kind::ConnectedAccount, account),
            },
        }
    }

    /// A device's sync key; None when it's missing or the store couldn't answer.
    pub fn sync_key(&self, account: &str) -> Option<Vec<u8>> {
        self.try_sync_key(account).ok().flatten()
    }

    /// A device's sync key, telling a locked or unavailable store apart from a missing key.
    pub fn try_sync_key(&self, account: &str) -> Result<Option<Vec<u8>>, SecretError> {
        match self {
            Self::Folder(dir) => match std::fs::read(Self::sync_key_file(dir, account)) {
                Ok(key) => Ok(Some(key)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(_) => Err(SecretError::Unavailable),
            },
            Self::Keychain => store_get(Kind::SyncKey, account),
        }
    }

    pub fn save_sync_key(&self, account: &str, secret: &[u8]) -> bool {
        match self {
            Self::Folder(dir) => Self::write_private(&Self::sync_key_file(dir, account), secret),
            Self::Keychain => store_set(Kind::SyncKey, account, secret),
        }
    }

    pub fn delete_sync_key(&self, account: &str) {
        match self {
            Self::Folder(dir) => {
                let _ = std::fs::remove_file(Self::sync_key_file(dir, account));
            }
            Self::Keychain => {
                store_delete(Kind::SyncKey, account);
            }
        }
    }
}

#[cfg(target_os = "macos")]
use keychain::{delete as store_delete, get as store_get, set as store_set};

#[cfg(windows)]
use credentials::{delete as store_delete, get as store_get, set as store_set};

#[cfg(target_os = "linux")]
use secret_service::{delete as store_delete, get as store_get, set as store_set};

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
fn store_get(_: Kind, _: &str) -> Result<Option<Vec<u8>>, SecretError> {
    Err(SecretError::Unavailable)
}
#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
fn store_set(_: Kind, _: &str, _: &[u8]) -> bool {
    false
}
#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
fn store_delete(_: Kind, _: &str) -> bool {
    false
}
