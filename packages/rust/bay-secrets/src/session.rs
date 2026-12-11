//! Process-local session-only fallback for Linux sync keys when Secret Service / libsecret is unavailable.
//!
//! Kept in a platform-neutral module so its state machine is unit-tested on macOS too. Rules:
//! - If the host has not supplied a sync-key namespace yet (`None` or empty), never fall back: return
//!   [`SecretError::Unavailable`] on reads and fail writes/deletes.
//! - If Secret Service reports [`SecretError::Locked`], never fall back: hiding a locked keyring behind an
//!   in-memory store would mask an existing key.
//! - Only when the namespace is set and Secret Service itself is [`SecretError::Unavailable`] do sync keys
//!   live in process memory for the current session, wiped with [`crate::wipe`] on overwrite, delete or drop.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use crate::{SecretError, wipe};

/// The underlying Secret Service operations for a validated `(namespace, account)` sync key.
pub(crate) trait SyncKeyBackend {
    fn get(&self, namespace: &str, account: &str) -> Result<Option<Vec<u8>>, SecretError>;
    fn set(&self, namespace: &str, account: &str, secret: &[u8]) -> Result<(), SecretError>;
    fn delete(&self, namespace: &str, account: &str) -> Result<(), SecretError>;
}

struct SessionSecret(Vec<u8>);

impl Drop for SessionSecret {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

/// Process-local in-memory sync-key store keyed by `(namespace, account)`.
pub(crate) struct SessionSyncKeys {
    entries: Mutex<BTreeMap<(String, String), SessionSecret>>,
}

impl SessionSyncKeys {
    pub(crate) const fn new() -> Self {
        Self {
            entries: Mutex::new(BTreeMap::new()),
        }
    }

    fn validate<'a>(namespace: Option<&'a str>, account: &str) -> Result<&'a str, SecretError> {
        let namespace = namespace
            .filter(|n| !n.is_empty())
            .ok_or(SecretError::Unavailable)?;
        if namespace.contains('\0') || account.contains('\0') {
            return Err(SecretError::Invalid);
        }
        Ok(namespace)
    }

    fn load_session(&self, namespace: &str, account: &str) -> Option<Vec<u8>> {
        let entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        entries
            .get(&(namespace.to_owned(), account.to_owned()))
            .map(|secret| secret.0.clone())
    }

    fn save_session(&self, namespace: &str, account: &str, secret: &[u8]) {
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(mut previous) = entries.insert(
            (namespace.to_owned(), account.to_owned()),
            SessionSecret(secret.to_vec()),
        ) {
            wipe(&mut previous.0);
        }
    }

    fn remove_session(&self, namespace: &str, account: &str) {
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(mut previous) = entries.remove(&(namespace.to_owned(), account.to_owned())) {
            wipe(&mut previous.0);
        }
    }

    pub(crate) fn get(
        &self,
        namespace: Option<&str>,
        account: &str,
        backend: &impl SyncKeyBackend,
    ) -> Result<Option<Vec<u8>>, SecretError> {
        let namespace = Self::validate(namespace, account)?;
        match backend.get(namespace, account) {
            Err(SecretError::Unavailable) => Ok(self.load_session(namespace, account)),
            other => other,
        }
    }

    pub(crate) fn set(
        &self,
        namespace: Option<&str>,
        account: &str,
        secret: &[u8],
        backend: &impl SyncKeyBackend,
    ) -> bool {
        let Ok(namespace) = Self::validate(namespace, account) else {
            return false;
        };
        if secret.len() != 32 {
            return false;
        }
        match backend.set(namespace, account, secret) {
            Ok(()) => {
                // Keep no stale copy in session memory once Secret Service stores the key.
                self.remove_session(namespace, account);
                true
            }
            Err(SecretError::Unavailable) => {
                self.save_session(namespace, account, secret);
                true
            }
            Err(SecretError::Locked | SecretError::Invalid) => false,
        }
    }

    pub(crate) fn delete(
        &self,
        namespace: Option<&str>,
        account: &str,
        backend: &impl SyncKeyBackend,
    ) -> bool {
        let Ok(namespace) = Self::validate(namespace, account) else {
            return false;
        };
        match backend.delete(namespace, account) {
            Ok(()) | Err(SecretError::Unavailable) => {
                self.remove_session(namespace, account);
                true
            }
            Err(SecretError::Locked | SecretError::Invalid) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    enum Mode {
        Available(Mutex<BTreeMap<(String, String), Vec<u8>>>),
        Locked,
        Unavailable,
        Invalid,
    }

    struct MockBackend {
        mode: Mode,
        calls: AtomicUsize,
    }

    impl MockBackend {
        fn new(mode: Mode) -> Self {
            Self {
                mode,
                calls: AtomicUsize::new(0),
            }
        }

        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    impl SyncKeyBackend for MockBackend {
        fn get(&self, namespace: &str, account: &str) -> Result<Option<Vec<u8>>, SecretError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            match &self.mode {
                Mode::Available(map) => Ok(map
                    .lock()
                    .unwrap()
                    .get(&(namespace.to_owned(), account.to_owned()))
                    .cloned()),
                Mode::Locked => Err(SecretError::Locked),
                Mode::Unavailable => Err(SecretError::Unavailable),
                Mode::Invalid => Err(SecretError::Invalid),
            }
        }

        fn set(&self, namespace: &str, account: &str, secret: &[u8]) -> Result<(), SecretError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            match &self.mode {
                Mode::Available(map) => {
                    map.lock()
                        .unwrap()
                        .insert((namespace.to_owned(), account.to_owned()), secret.to_vec());
                    Ok(())
                }
                Mode::Locked => Err(SecretError::Locked),
                Mode::Unavailable => Err(SecretError::Unavailable),
                Mode::Invalid => Err(SecretError::Invalid),
            }
        }

        fn delete(&self, namespace: &str, account: &str) -> Result<(), SecretError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            match &self.mode {
                Mode::Available(map) => {
                    map.lock()
                        .unwrap()
                        .remove(&(namespace.to_owned(), account.to_owned()));
                    Ok(())
                }
                Mode::Locked => Err(SecretError::Locked),
                Mode::Unavailable => Err(SecretError::Unavailable),
                Mode::Invalid => Err(SecretError::Invalid),
            }
        }
    }

    #[test]
    fn unset_namespace_is_unavailable_and_never_falls_back_to_session_memory() {
        let session = SessionSyncKeys::new();
        let backend = MockBackend::new(Mode::Unavailable);
        let key = [0x11; 32];

        for ns in [None, Some("")] {
            assert_eq!(
                session.get(ns, "device-1", &backend),
                Err(SecretError::Unavailable)
            );
            assert!(!session.set(ns, "device-1", &key, &backend));
            assert!(!session.delete(ns, "device-1", &backend));
        }
        assert_eq!(backend.calls(), 0, "backend must not run without namespace");
        assert!(session.entries.lock().unwrap().is_empty());
    }

    #[test]
    fn locked_secret_service_never_falls_back_to_session_memory() {
        let session = SessionSyncKeys::new();
        let unavailable = MockBackend::new(Mode::Unavailable);
        let locked = MockBackend::new(Mode::Locked);
        let key = [0x22; 32];
        let other = [0x33; 32];

        // Even if session memory held a key earlier, a locked keyring must surface Locked.
        assert!(session.set(Some("/profile"), "device-1", &key, &unavailable));
        assert_eq!(
            session.get(Some("/profile"), "device-1", &locked),
            Err(SecretError::Locked)
        );
        assert!(!session.set(Some("/profile"), "device-1", &other, &locked));
        assert!(!session.delete(Some("/profile"), "device-1", &locked));
        // Session memory was not mutated by failed locked writes/deletes.
        assert_eq!(
            session.get(Some("/profile"), "device-1", &unavailable),
            Ok(Some(key.to_vec()))
        );
    }

    #[test]
    fn unavailable_secret_service_uses_session_memory_with_overwrite_and_delete() {
        let session = SessionSyncKeys::new();
        let backend = MockBackend::new(Mode::Unavailable);
        let first = [0x44; 32];
        let second = [0x55; 32];

        assert_eq!(
            session.get(Some("/profile"), "device-1", &backend),
            Ok(None)
        );
        assert!(session.set(Some("/profile"), "device-1", &first, &backend));
        assert_eq!(
            session.get(Some("/profile"), "device-1", &backend),
            Ok(Some(first.to_vec()))
        );
        assert!(session.set(Some("/profile"), "device-1", &second, &backend));
        assert_eq!(
            session.get(Some("/profile"), "device-1", &backend),
            Ok(Some(second.to_vec()))
        );
        assert!(session.delete(Some("/profile"), "device-1", &backend));
        assert_eq!(
            session.get(Some("/profile"), "device-1", &backend),
            Ok(None)
        );
        assert!(session.entries.lock().unwrap().is_empty());
    }

    #[test]
    fn session_memory_isolates_namespaces_and_rejects_invalid_inputs() {
        let session = SessionSyncKeys::new();
        let backend = MockBackend::new(Mode::Unavailable);
        let key_a = [0x66; 32];
        let key_b = [0x77; 32];

        assert!(session.set(Some("/profile-a"), "device", &key_a, &backend));
        assert_eq!(
            session.get(Some("/profile-b"), "device", &backend),
            Ok(None)
        );
        assert!(session.set(Some("/profile-b"), "device", &key_b, &backend));
        assert_eq!(
            session.get(Some("/profile-a"), "device", &backend),
            Ok(Some(key_a.to_vec()))
        );
        assert_eq!(
            session.get(Some("/profile-b"), "device", &backend),
            Ok(Some(key_b.to_vec()))
        );

        // Non-32-byte keys and NUL bytes are rejected even on fallback.
        assert!(!session.set(Some("/profile-a"), "device", &[0x88; 31], &backend));
        assert!(!session.set(Some("/profile-a"), "device", &[0x88; 33], &backend));
        assert_eq!(
            session.get(Some("/profile-a"), "bad\0account", &backend),
            Err(SecretError::Invalid)
        );
        assert_eq!(
            session.get(Some("/bad\0ns"), "device", &backend),
            Err(SecretError::Invalid)
        );
        assert!(!session.set(Some("/profile-a"), "bad\0account", &key_a, &backend));
        assert!(!session.delete(Some("/profile-a"), "bad\0account", &backend));
    }

    #[test]
    fn available_backend_takes_precedence_and_clears_stale_session_entries() {
        let session = SessionSyncKeys::new();
        let unavailable = MockBackend::new(Mode::Unavailable);
        let available = MockBackend::new(Mode::Available(Mutex::new(BTreeMap::new())));
        let invalid = MockBackend::new(Mode::Invalid);
        let stale = [0xaa; 32];
        let persisted = [0xbb; 32];

        assert!(session.set(Some("/profile"), "device", &stale, &unavailable));
        assert_eq!(
            session.get(Some("/profile"), "device", &available),
            Ok(None)
        );
        assert_eq!(
            session.get(Some("/profile"), "device", &invalid),
            Err(SecretError::Invalid)
        );
        assert!(session.set(Some("/profile"), "device", &persisted, &available));
        assert!(session.entries.lock().unwrap().is_empty());
        assert_eq!(
            session.get(Some("/profile"), "device", &available),
            Ok(Some(persisted.to_vec()))
        );
        assert!(session.delete(Some("/profile"), "device", &available));
        assert_eq!(
            session.get(Some("/profile"), "device", &available),
            Ok(None)
        );
    }

    #[test]
    fn wipe_zeroes_secret_bytes() {
        let mut bytes = vec![0xab; 32];
        wipe(&mut bytes);
        assert!(bytes.iter().all(|&b| b == 0));
    }
}
