//! The relay's wire format kept apart from the Workers API: names, secrets, digests, base64, request bodies and where
//! a path points. None of it needs the runtime, so it is tested by `cargo test` on any machine.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use sha2::{Digest, Sha256};

/// A chain's, a scope's or a file's name: 26 characters of lowercase base32 (16 bytes), as Bay's sync writes them.
pub const TAG_LEN: usize = 26;

/// At most this many names in one read or removal.
pub const MAX_IDS: usize = 500;

/// The pairing code's stretch: 64 hexadecimal characters.
const BOX_LEN: usize = 64;
pub const MAX_PUB: usize = 200;
pub const MAX_ENVELOPE: usize = 4096;

// JSON may spell each allowed byte as a six-byte Unicode escape, plus field names and whitespace.
pub const MAX_WAIT_BODY: usize = 4 * 1024;
pub const MAX_ENVELOPE_BODY: usize = 32 * 1024;
pub const MAX_IDS_BODY: usize = 128 * 1024;

pub fn is_box(value: &str) -> bool {
    value.len() == BOX_LEN
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

pub fn is_tag(name: &str) -> bool {
    name.len() == TAG_LEN
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || (b'2'..=b'7').contains(&byte))
}

/// The chain key's relay secret: base64url of 32 bytes, so 43 characters.
pub fn is_secret(secret: &str) -> bool {
    secret.len() == 43
        && secret
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// The secret in `Authorization: Bearer <secret>`, if that is what it is.
pub fn bearer(header: Option<&str>) -> Option<&str> {
    let value = header?;
    let (scheme, rest) = value.split_at_checked("Bearer".len())?;

    if !scheme.eq_ignore_ascii_case("Bearer")
        || !rest.starts_with(|char: char| char.is_ascii_whitespace())
    {
        return None;
    }

    let token = rest.trim_start_matches(|char: char| char.is_ascii_whitespace());

    (!token.is_empty() && !token.contains(|char: char| char.is_ascii_whitespace())).then_some(token)
}

pub fn sha256_hex(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());

    digest
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            use std::fmt::Write as _;

            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

/// Compares two digests without saying where they differ.
pub fn same_digest(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }

    a.bytes()
        .zip(b.bytes())
        .fold(0u8, |diff, (a, b)| diff | (a ^ b))
        == 0
}

pub fn base64(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

/// The chain a `/v1/chains/{chain}…` path names.
pub fn chain_of(path: &str) -> Option<&str> {
    let rest = path.strip_prefix("/v1/chains/")?;
    let end = rest.find('/').unwrap_or(rest.len());

    (!rest[..end].is_empty()).then(|| &rest[..end])
}

/// A read's or a removal's names.
#[derive(Deserialize)]
pub struct Ids {
    pub ids: Vec<String>,
}

impl Ids {
    pub fn valid(&self) -> bool {
        self.ids.len() <= MAX_IDS && self.ids.iter().all(|id| is_tag(id))
    }
}

/// A new device waiting under its code: the box and its one-time key.
#[derive(Deserialize)]
pub struct Wait {
    #[serde(rename = "box")]
    pub at: String,
    #[serde(rename = "pub")]
    pub key: String,
}

impl Wait {
    pub fn valid(&self) -> bool {
        is_box(&self.at) && text(&self.key, MAX_PUB)
    }
}

/// The chain's key, sealed to the waiting key.
#[derive(Deserialize)]
pub struct Envelope {
    pub envelope: String,
}

impl Envelope {
    pub fn valid(&self) -> bool {
        text(&self.envelope, MAX_ENVELOPE)
    }
}

/// A non-empty string no longer than `max`.
fn text(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_byte_caps_allow_fully_escaped_valid_values() {
        let wait =
            serde_json::json!({"box":"f".repeat(64), "pub":"\0".repeat(MAX_PUB)}).to_string();
        assert!(wait.len() <= MAX_WAIT_BODY);
        assert!(serde_json::from_str::<Wait>(&wait).unwrap().valid());
        let envelope = serde_json::json!({"envelope":"\0".repeat(MAX_ENVELOPE)}).to_string();
        assert!(envelope.len() <= MAX_ENVELOPE_BODY);
        assert!(serde_json::from_str::<Envelope>(&envelope).unwrap().valid());
        let escaped = format!("\"{}\"", r"\u0061".repeat(TAG_LEN));
        let ids = format!("{{\"ids\":[{}]}}", vec![escaped; MAX_IDS].join(","));
        assert!(ids.len() <= MAX_IDS_BODY);
        assert!(serde_json::from_str::<Ids>(&ids).unwrap().valid());
    }

    #[test]
    fn a_tag_is_twenty_six_characters_of_lowercase_base32() {
        assert!(is_tag("scopescopescopescopescope2"));
        assert!(is_tag(&"a".repeat(26)));
        assert!(!is_tag("short"));
        assert!(!is_tag(&"a".repeat(25)));
        assert!(!is_tag(&"a".repeat(27)));
        assert!(!is_tag(&"1".repeat(26)));
        assert!(!is_tag(&"A".repeat(26)));
    }

    #[test]
    fn a_chain_is_named_after_chains_and_ends_at_the_next_slash() {
        assert_eq!(
            chain_of("/v1/chains/abcdefghijklmnopqrstuvwxyz"),
            Some("abcdefghijklmnopqrstuvwxyz")
        );
        assert_eq!(chain_of("/v1/chains/abc/scopes/def"), Some("abc"));
        assert_eq!(chain_of("/v1/chains/abc/scopes"), Some("abc"));
        assert_eq!(chain_of("/v1/chains/"), None);
        assert_eq!(chain_of("/v1/chains"), None);
        assert_eq!(chain_of("/v1/health"), None);
    }

    #[test]
    fn a_bearer_token_is_the_word_bearer_and_one_word() {
        assert_eq!(bearer(Some("Bearer abc")), Some("abc"));
        assert_eq!(bearer(Some("bearer  abc")), Some("abc"));
        assert_eq!(bearer(Some("Bearer")), None);
        assert_eq!(bearer(Some("Bearer ")), None);
        assert_eq!(bearer(Some("Bearer a b")), None);
        assert_eq!(bearer(Some("Basic abc")), None);
        assert_eq!(bearer(Some("")), None);
        assert_eq!(bearer(None), None);
    }

    #[test]
    fn a_secret_is_forty_three_url_alphabet_characters() {
        assert!(is_secret(&"a".repeat(43)));
        assert!(is_secret(&format!("{}-_", "a".repeat(41))));
        assert!(!is_secret(&"a".repeat(42)));
        assert!(!is_secret(&"a".repeat(44)));
        assert!(!is_secret(&format!("{}!", "a".repeat(42))));
    }

    #[test]
    fn a_digest_is_the_same_every_time_and_another_is_not() {
        let digest = sha256_hex("secret");

        assert_eq!(
            digest,
            "2bb80d537b1da3e38bd30361aa855686bde0eacd7162fef6a25fe97bf527a25b"
        );
        assert!(same_digest(&digest, &digest));
        assert!(!same_digest(&digest, &sha256_hex("another")));
        assert!(!same_digest(&digest, "short"));
    }

    #[test]
    fn base64_reads_back_exactly() {
        let bytes: Vec<u8> = (0..=255u8).collect();

        assert_eq!(STANDARD.decode(base64(&bytes)).unwrap(), bytes);
    }

    #[test]
    fn a_read_names_at_most_five_hundred_tags() {
        let ids = |n: usize| {
            serde_json::from_str::<Ids>(
                &serde_json::json!({ "ids": vec!["a".repeat(26); n] }).to_string(),
            )
        };

        assert!(ids(0).unwrap().valid());
        assert!(ids(500).unwrap().valid());
        assert!(!ids(501).unwrap().valid());
        assert!(
            !serde_json::from_str::<Ids>(r#"{"ids":["short"]}"#)
                .unwrap()
                .valid()
        );
        assert!(!serde_json::from_str::<Ids>(r#"{"ids":"short"}"#).is_ok());
        assert!(!serde_json::from_str::<Ids>(r#"{}"#).is_ok());
    }

    #[test]
    fn a_waiting_device_gives_a_box_and_a_key() {
        let boxed = "f".repeat(64);

        assert!(
            serde_json::from_str::<Wait>(&format!(r#"{{"box":"{boxed}","pub":"key"}}"#))
                .unwrap()
                .valid()
        );
        assert!(
            !serde_json::from_str::<Wait>(&format!(
                r#"{{"box":"{}","pub":"key"}}"#,
                "F".repeat(64)
            ))
            .unwrap()
            .valid()
        );
        assert!(
            !serde_json::from_str::<Wait>(&format!(
                r#"{{"box":"{}","pub":"key"}}"#,
                "f".repeat(63)
            ))
            .unwrap()
            .valid()
        );
        assert!(
            !serde_json::from_str::<Wait>(&format!(r#"{{"box":"{boxed}","pub":""}}"#))
                .unwrap()
                .valid()
        );
        assert!(
            !serde_json::from_str::<Wait>(&format!(
                r#"{{"box":"{boxed}","pub":"{}"}}"#,
                "k".repeat(201)
            ))
            .unwrap()
            .valid()
        );
    }

    #[test]
    fn an_envelope_is_a_non_empty_string_within_four_kilobytes() {
        assert!(
            serde_json::from_str::<Envelope>(r#"{"envelope":"sealed"}"#)
                .unwrap()
                .valid()
        );
        assert!(
            !serde_json::from_str::<Envelope>(r#"{"envelope":""}"#)
                .unwrap()
                .valid()
        );
        assert!(
            !serde_json::from_str::<Envelope>(&format!(r#"{{"envelope":"{}"}}"#, "e".repeat(4097)))
                .unwrap()
                .valid()
        );
        assert!(!serde_json::from_str::<Envelope>("null").is_ok());
    }
}
