//! A profile's saved passwords, read from Chrome's files as the Mac app reads them (SyncModule.swift readPasswords):
//! sync reads them every half minute, without asking the person to unlock them.

use std::path::Path;
use std::sync::atomic::AtomicBool;

use bay_import::{Cancel, Plain, Unlock, chromium_logins};
use serde_json::Value;
use sha1::Sha1;
use zeroize::Zeroizing;

use crate::adapters::SavedLogin;

/// Chrome's key for `v10` values on macOS: PBKDF2-SHA1 of the Safe Storage secret, "saltysalt", 1003 rounds, 16 bytes.
pub fn safe_storage_key(secret: &[u8]) -> Plain {
    let mut key = Zeroizing::new(vec![0; 16]);
    pbkdf2::pbkdf2_hmac::<Sha1>(secret, b"saltysalt", 1003, &mut key);
    key
}

/// The profile folder's logins; empty when it has none, None when some didn't open (then none sync for now).
pub fn read_logins(profile: &Path, secret: &[u8]) -> Option<Vec<SavedLogin>> {
    let cancel = AtomicBool::new(false);
    let mut unlock = Unlock {
        key: Some(safe_storage_key(secret)),
        unsealed_is_plain: true,
        opener: None,
    };
    let answer = match chromium_logins(profile, &mut unlock, Cancel(&cancel)) {
        Ok(answer) => answer,
        Err(failure) if failure.code == "notFound" => return Some(Vec::new()),
        Err(_) => return None,
    };
    if answer["blocked"].as_u64().unwrap_or(0) > 0 {
        eprintln!("[sync] some saved passwords didn't decrypt; not syncing passwords now");
        return None;
    }
    let text = |c: &Value, key: &str| c.get(key).and_then(Value::as_str).map(str::to_owned);
    Some(
        answer["credentials"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| SavedLogin {
                origin: text(c, "realm")
                    .or_else(|| text(c, "url"))
                    .unwrap_or_default(),
                username: text(c, "username").unwrap_or_default(),
                password: text(c, "password").unwrap_or_default(),
                created: c.get("created").and_then(Value::as_f64).unwrap_or(0.0) as i64,
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_safe_storage_key_is_chromes() {
        // PBKDF2-HMAC-SHA1("mock_password", "saltysalt", 1003, 16): a test instance's key, as Chrome makes it.
        let hex: String = safe_storage_key(b"mock_password")
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(hex, "af0f762aaf6d7d11581b7aa8ce7218de");
    }

    #[test]
    fn a_profile_without_a_login_file_has_no_logins() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_logins(dir.path(), b"mock_password"), Some(Vec::new()));
    }
}
