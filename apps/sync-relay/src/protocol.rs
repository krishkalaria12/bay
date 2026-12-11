//! The relay's side of the wire: the shared format (bay-sync-protocol) and what only the relay does with it, checking
//! a request's secret against the digest it keeps and encoding the files it hands out. None of it needs the runtime,
//! so it is tested by `cargo test` on any machine.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use sha2::{Digest, Sha256};

pub use bay_sync_protocol::*;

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
