//! Bytes in the forms sync names and sends them: lowercase base32 (the tags and file names, as SyncCrypto.swift
//! writes them) and base64, as `packages/sync/src/relay/bytes.ts` does.

use base64::Engine;
use base64::engine::DecodePaddingMode;
use base64::engine::general_purpose::{
    GeneralPurpose, GeneralPurposeConfig, STANDARD, URL_SAFE_NO_PAD,
};
use data_encoding::BASE32_NOPAD;

/// Lowercase base32 without padding: SyncCrypto.swift's `Base32.encode`.
pub fn base32(data: &[u8]) -> String {
    BASE32_NOPAD.encode(data).to_ascii_lowercase()
}

/// A tag: 16 bytes in base32, the length every chain, scope and file name has.
pub fn is_tag(name: &str) -> bool {
    name.len() == 26
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || (b'2'..=b'7').contains(&byte))
}

pub fn base64(data: &[u8]) -> String {
    STANDARD.encode(data)
}

/// base64url without padding.
pub fn base64url(data: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(data)
}

/// Reads base64 or base64url, with or without padding or whitespace.
pub fn from_base64(text: &str) -> Option<Vec<u8>> {
    const LENIENT: GeneralPurpose = GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        GeneralPurposeConfig::new()
            .with_decode_padding_mode(DecodePaddingMode::Indifferent)
            .with_decode_allow_trailing_bits(true),
    );
    let text: String = text
        .chars()
        .filter(|char| !char.is_whitespace())
        .map(|char| match char {
            '-' => '+',
            '_' => '/',
            other => other,
        })
        .collect();
    LENIENT.decode(text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base32_is_lowercase_and_unpadded() {
        assert_eq!(base32(b"hello"), "nbswy3dp");
        assert!(is_tag(&base32(&[7; 16])));
    }

    #[test]
    fn base64_round_trips_in_both_alphabets() {
        for data in [&b""[..], b"f", b"fo", b"foo", &[0xfb, 0xff, 0xfe]] {
            assert_eq!(from_base64(&base64(data)).unwrap(), data);
            assert_eq!(from_base64(&base64url(data)).unwrap(), data);
        }
        assert_eq!(base64(&[0xfb, 0xff]), "+/8=");
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
        assert_eq!(from_base64("not base64!"), None);
    }
}
