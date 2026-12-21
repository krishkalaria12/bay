//! A profile's saved passwords, read from Chrome's files as the Mac app reads them (SyncModule.swift readPasswords).

use std::path::Path;
use std::sync::atomic::AtomicBool;

use bay_import::{Cancel, Plain, Unlock, chromium_logins};
use serde::Deserialize;
use sha1::Sha1;
use zeroize::Zeroizing;

use crate::adapters::SavedLogin;

/// Chrome's key for `v10` values on macOS: PBKDF2-SHA1 of the Safe Storage secret, "saltysalt", 1003 rounds, 16 bytes.
pub fn safe_storage_key(secret: &[u8]) -> Plain {
    let mut key = Zeroizing::new(vec![0; 16]);
    pbkdf2::pbkdf2_hmac::<Sha1>(secret, b"saltysalt", 1003, &mut key);
    key
}

#[derive(Deserialize)]
struct RawAnswer {
    #[serde(default)]
    blocked: u64,
    #[serde(default)]
    credentials: Vec<RawCred>,
}

#[derive(Deserialize)]
struct RawCred {
    realm: Option<String>,
    url: Option<String>,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    created: f64,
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
        Ok(answer) => serde_json::from_value::<RawAnswer>(answer).ok()?,
        Err(failure) if failure.code == "notFound" => return Some(Vec::new()),
        Err(_) => return None,
    };
    if answer.blocked > 0 {
        eprintln!("[sync] some saved passwords didn't decrypt; not syncing passwords now");
        return None;
    }
    Some(
        answer
            .credentials
            .into_iter()
            .map(|c| SavedLogin {
                origin: c.realm.or(c.url).unwrap_or_default(),
                username: c.username,
                password: c.password,
                created: c.created as i64,
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_safe_storage_key_is_chromes() {
        let hex: String = safe_storage_key(b"mock_password")
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(hex, "af0f762aaf6d7d11581b7aa8ce7218de");
    }
}
