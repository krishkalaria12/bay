//! What each platform's secret store calls Bay's items and how it encodes their values, as the apps that already
//! write them do. Pure functions, so every platform's identities are checked on any machine against
//! `packages/sync/fixtures/secret-stores.json`.
//!
//! - macOS: generic passwords (packages/desktop/ios/Keychain.swift, packages/sync/ios/Core/SyncKeyStore.swift), the
//!   raw bytes under service [`CONNECTED_ACCOUNTS`] or [`SYNC_KEY`] and the account name.
//! - Windows: generic credentials (webui/keychain_win.cc, packages/sync/portable/SyncCryptoWindows.cpp), the raw bytes,
//!   persisted on the local machine.
//! - Linux: Secret Service items in the default collection (webui/keychain_linux.cc, packages/sync/linux/
//!   SyncKeyStore.cpp), stored as text through libsecret's password calls, so each also carries `xdg:schema`.
//!
//! Chromium's own Safe Storage key stays apart: "Bay Safe Storage" (macOS Keychain service; Linux label, schema
//! `chrome_libsecret_os_crypt_password_v2`, application `bay`); on Windows it's a DPAPI-wrapped key in Local State,
//! never a credential.

use base64::Engine as _;
use sha2::{Digest, Sha256};

use crate::SecretError;

pub const CONNECTED_ACCOUNTS: &str = "Bay Connected Accounts";
pub const SYNC_KEY: &str = "Bay Sync Key";

/// Which of Bay's secrets an item is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    ConnectedAccount,
    SyncKey,
}

impl Kind {
    /// The macOS Keychain service, and the Linux item label.
    pub fn service(self) -> &'static str {
        match self {
            Self::ConnectedAccount => CONNECTED_ACCOUNTS,
            Self::SyncKey => SYNC_KEY,
        }
    }

    /// The Linux schema name (its items' `xdg:schema` attribute).
    pub fn linux_schema(self) -> &'static str {
        match self {
            Self::ConnectedAccount => "app.bay.ConnectedAccounts",
            Self::SyncKey => "app.bay.SyncKey",
        }
    }
}

/// The Windows credential's target name. A connected account's is `Bay:<account>`; a sync key's hashes the account
/// (SyncCryptoWindows.cpp's target(), outside a test instance): `Bay Sync Key/` and unpadded lowercase base32 of
/// SHA-256 of the account's UTF-8.
pub fn windows_target(kind: Kind, account: &str) -> String {
    match kind {
        Kind::ConnectedAccount => format!("Bay:{account}"),
        Kind::SyncKey => format!(
            "Bay Sync Key/{}",
            base32(&Sha256::digest(account.as_bytes()))
        ),
    }
}

/// The Linux item's attributes besides `xdg:schema`: the account, and for a sync key the profile the engine's sync
/// service names (its configured user-data directory).
pub fn linux_attributes<'a>(
    kind: Kind,
    account: &'a str,
    profile: &'a str,
) -> Vec<(&'static str, &'a str)> {
    match kind {
        Kind::ConnectedAccount => vec![("account", account)],
        Kind::SyncKey => vec![("account", account), ("profile", profile)],
    }
}

/// The text a Linux item holds: a connected account's secret in padded standard base64 (so a NUL survives libsecret's C
/// strings), a sync key in lowercase hex. None for a sync key that isn't 32 bytes, which the engine never stores.
pub fn linux_encode(kind: Kind, secret: &[u8]) -> Option<String> {
    match kind {
        Kind::ConnectedAccount => Some(base64::engine::general_purpose::STANDARD.encode(secret)),
        Kind::SyncKey if secret.len() == 32 => {
            const HEX: &[u8; 16] = b"0123456789abcdef";
            Some(
                secret
                    .iter()
                    .flat_map(|b| [HEX[usize::from(b >> 4)], HEX[usize::from(b & 15)]])
                    .map(char::from)
                    .collect(),
            )
        }
        Kind::SyncKey => None,
    }
}

/// A Linux item's text back to its secret, refusing what the engine wouldn't read: a connected account's must be
/// strict base64 of UTF-8, a sync key's exactly 64 lowercase hex digits.
pub fn linux_decode(kind: Kind, text: &str) -> Result<Vec<u8>, SecretError> {
    match kind {
        Kind::ConnectedAccount => base64::engine::general_purpose::STANDARD
            .decode(text)
            .ok()
            .filter(|bytes| std::str::from_utf8(bytes).is_ok())
            .ok_or(SecretError::Invalid),
        Kind::SyncKey => {
            let digit = |c: u8| match c {
                b'0'..=b'9' => Some(c - b'0'),
                b'a'..=b'f' => Some(c - b'a' + 10),
                _ => None,
            };
            let text = text.as_bytes();
            if text.len() != 64 {
                return Err(SecretError::Invalid);
            }
            text.chunks(2)
                .map(|pair| Some(digit(pair[0])? << 4 | digit(pair[1])?))
                .collect::<Option<Vec<u8>>>()
                .ok_or(SecretError::Invalid)
        }
    }
}

/// Bay's file-id base32 (packages/sync/portable/SyncCrypto.cpp): RFC 4648's alphabet in lowercase, no padding.
fn base32(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let mut out = String::with_capacity(bytes.len().div_ceil(5) * 8);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for &byte in bytes {
        buffer = (buffer << 8) | u32::from(byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(char::from(ALPHABET[((buffer >> bits) & 31) as usize]));
        }
        buffer &= (1 << bits) - 1;
    }
    if bits > 0 {
        out.push(char::from(ALPHABET[((buffer << (5 - bits)) & 31) as usize]));
    }
    out
}
