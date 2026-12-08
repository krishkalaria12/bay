//! Secrets never reach the terminal: the control file's token is added as soon as it is read, and every line the
//! command prints goes through the redactor.
//!
//! Mirrors apps/cli/src/redact.ts. Rust writes whole lines, so a secret cannot straddle two writes as it can in
//! JavaScript; `redact` masks every occurrence in a string instead.

use std::sync::{OnceLock, RwLock};

pub const MASK: &str = "***";

fn secrets() -> &'static RwLock<Vec<String>> {
    static SECRETS: OnceLock<RwLock<Vec<String>>> = OnceLock::new();

    SECRETS.get_or_init(|| RwLock::new(Vec::new()))
}

/// Records a secret, and its percent-encoded form, so neither is ever printed.
pub fn add_secret(secret: &str) {
    if secret.is_empty() {
        return;
    }

    let mut secrets = secrets()
        .write()
        .expect("the secret list is never poisoned");
    let encoded = percent_encode(secret);

    for value in [secret, encoded.as_str()] {
        if !secrets.iter().any(|known| known == value) {
            secrets.push(value.to_owned());
        }
    }
}

/// Replaces every known secret, and every `token=` query value, with `***`.
pub fn redact(text: &str) -> String {
    let known: Vec<String> = secrets()
        .read()
        .expect("the secret list is never poisoned")
        .iter()
        .cloned()
        .collect();
    let mut out = text.to_owned();

    // Longest first: a secret that contains another is masked whole.
    let mut known = known;
    known.sort_by_key(|secret| std::cmp::Reverse(secret.len()));

    for secret in known {
        out = out.replace(&secret, MASK);
    }

    redact_token_query(&out)
}

/// `token=...` in a URL, however it arrived in a message, becomes `token=***`.
fn redact_token_query(text: &str) -> String {
    static TOKEN: OnceLock<regex::Regex> = OnceLock::new();
    let token = TOKEN.get_or_init(|| {
        regex::Regex::new(r#"(token=)[^&\s'"<>]+"#).expect("the token pattern compiles")
    });

    token.replace_all(text, "${1}***").into_owned()
}

fn percent_encode(text: &str) -> String {
    const KEEP: &[u8] = b"-_.!~*'()";
    let mut out = String::with_capacity(text.len());

    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || KEEP.contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push_str(&format!("{byte:02X}"));
        }
    }

    out
}

/// `encodeURIComponent`, as the bay command quotes a token into a URL.
pub fn quote_token(token: &str) -> String {
    const KEEP: &[u8] = b"-_.!~*'()";
    let mut out = String::with_capacity(token.len());

    for byte in token.bytes() {
        if byte.is_ascii_alphanumeric() || KEEP.contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push_str(&format!("{byte:02X}"));
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeded_overlapping_and_encoded_secrets_are_masked_idempotently() {
        const SEED: u64 = 0x5ec2_2026;
        let mut state = SEED;
        for case in 0..64 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            let short = format!("property-secret-{state:016x}");
            let long = format!("{short} /?日本語");
            add_secret(&short);
            add_secret(&long);
            let encoded = quote_token(&long);
            let input = format!(
                "{short}|{long}|{encoded}|https://example.test/?token=unregistered-{case}&keep=ok"
            );
            let result = redact(&input);
            assert_eq!(
                result, "***|***|***|https://example.test/?token=***&keep=ok",
                "seed={SEED:#x} case={case}"
            );
            assert_eq!(redact(&result), result, "seed={SEED:#x} case={case}");
        }
    }

    #[test]
    fn masks_known_secrets_and_token_queries() {
        add_secret("a-secret-token-1234567890");

        assert_eq!(redact("token=a-secret-token-1234567890"), "token=***");
        assert_eq!(
            redact("ws://host/?token=other-secret-1234567890"),
            "ws://host/?token=***"
        );
    }
}
