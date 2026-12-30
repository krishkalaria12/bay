//! The sync relay's wire format (apps/sync-relay/README.md): where each request goes, what a name, a pairing box and a
//! relay secret look like, how much one request may carry, and the JSON bodies both ways. The relay and every device
//! use these same definitions, so a change to the format is a change in one place.
//!
//! Only serde: it builds for the relay's wasm32 Worker as well as the apps.

use serde::{Deserialize, Serialize};

/// The protocol version `/v1/health` answers: a device that speaks another says so instead of syncing.
pub const VERSION: u32 = 1;

/// A chain's, a scope's or a file's name: 26 characters of lowercase base32 (16 bytes).
pub const TAG_LEN: usize = 26;

/// A pairing box's name, the code stretched: 64 lowercase hexadecimal characters.
pub const BOX_LEN: usize = 64;

/// The chain key's relay secret: base64url of 32 bytes, so 43 characters.
pub const SECRET_LEN: usize = 43;

/// At most this many names in one read or removal.
pub const MAX_IDS: usize = 500;

/// Largest sealed file accepted by a v1 relay, including padding and authentication.
pub const MAX_FILE: usize = 8 * 1024 * 1024;

/// A waiting device's public key, at most.
pub const MAX_PUB: usize = 200;

/// A sealed chain key, at most.
pub const MAX_ENVELOPE: usize = 4096;

// The bodies' byte caps: JSON may spell each allowed byte as a six-byte Unicode escape, plus field names and
// whitespace.
pub const MAX_WAIT_BODY: usize = 4 * 1024;
pub const MAX_ENVELOPE_BODY: usize = 32 * 1024;
pub const MAX_IDS_BODY: usize = 128 * 1024;

/// Where each request goes.
pub mod path {
    /// `GET`: whether the relay answers, and its version ([`super::Health`]).
    pub const HEALTH: &str = "/v1/health";

    /// `POST` [`super::Wait`]: a new device waits under its code.
    pub const PAIR: &str = "/v1/pair";

    const BOXES: &str = "/v1/pair/";
    const CHAINS: &str = "/v1/chains/";

    /// `GET` [`super::BoxAnswer`], `PUT` [`super::Envelope`]: the pairing box `name`.
    pub fn pair_box(name: &str) -> String {
        format!("{BOXES}{name}")
    }

    /// The box a `/v1/pair/{box}` path names (unchecked: see [`super::is_box`]).
    pub fn box_of(path: &str) -> Option<&str> {
        path.strip_prefix(BOXES)
    }

    /// A chain: `GET` its version and size, `DELETE` every file.
    pub fn chain(tag: &str) -> String {
        format!("{CHAINS}{tag}")
    }

    /// A chain's scope: `GET` its names ([`super::Ids`]); `…/read` and `…/remove` take [`super::Ids`];
    /// `…/files/{id}` is one file.
    pub fn scope(chain_tag: &str, scope_tag: &str) -> String {
        format!("{CHAINS}{chain_tag}/scopes/{scope_tag}")
    }

    /// The chain a `/v1/chains/{chain}…` path names.
    pub fn chain_of(path: &str) -> Option<&str> {
        let rest = path.strip_prefix(CHAINS)?;
        let end = rest.find('/').unwrap_or(rest.len());

        (!rest[..end].is_empty()).then(|| &rest[..end])
    }
}

pub fn is_tag(name: &str) -> bool {
    name.len() == TAG_LEN
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || (b'2'..=b'7').contains(&byte))
}

pub fn is_box(value: &str) -> bool {
    value.len() == BOX_LEN
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

pub fn is_secret(secret: &str) -> bool {
    secret.len() == SECRET_LEN
        && secret
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// A non-empty string no longer than `max`.
fn text(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max
}

/// The relay's answer to [`path::HEALTH`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Health {
    pub ok: bool,
    pub v: u32,
}

/// A scope's names, and the names a read or a removal asks for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ids {
    pub ids: Vec<String>,
}

impl Ids {
    pub fn valid(&self) -> bool {
        self.ids.len() <= MAX_IDS && self.ids.iter().all(|id| is_tag(id))
    }
}

/// One file a read found: its name and its sealed bytes in base64.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadFile {
    pub id: String,
    pub data: String,
}

/// A read's answer: the files, the names the scope doesn't have, and the names left for another read because the
/// answer grew too large.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadAnswer {
    pub files: Vec<ReadFile>,
    pub missing: Vec<String>,
    pub later: Vec<String>,
}

/// A new device waiting under its code: the box and its one-time key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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

/// What a box holds: the waiting key, and the chain's key sealed to it once the other device has put it there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoxAnswer {
    #[serde(rename = "pub")]
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub envelope: Option<String>,
}

/// The chain's key, sealed to the waiting key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    pub envelope: String,
}

impl Envelope {
    pub fn valid(&self) -> bool {
        text(&self.envelope, MAX_ENVELOPE)
    }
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
    fn paths_are_built_and_read_back_the_same_way() {
        let tag = "abcdefghijklmnopqrstuvwxyz";
        assert_eq!(path::chain(tag), "/v1/chains/abcdefghijklmnopqrstuvwxyz");
        assert_eq!(path::chain_of(&path::chain(tag)), Some(tag));
        assert_eq!(path::chain_of(&path::scope(tag, "def")), Some(tag));
        assert_eq!(path::scope("abc", "def"), "/v1/chains/abc/scopes/def");
        assert_eq!(path::pair_box("f00d"), "/v1/pair/f00d");
        assert_eq!(path::box_of(&path::pair_box("f00d")), Some("f00d"));
        assert_eq!(path::box_of(path::PAIR), None);
        assert_eq!(path::chain_of("/v1/chains/abc/scopes"), Some("abc"));
        assert_eq!(path::chain_of("/v1/chains/"), None);
        assert_eq!(path::chain_of("/v1/chains"), None);
        assert_eq!(path::chain_of(path::HEALTH), None);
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
        assert!(serde_json::from_str::<Ids>(r#"{"ids":"short"}"#).is_err());
        assert!(serde_json::from_str::<Ids>(r#"{}"#).is_err());
    }

    #[test]
    fn a_waiting_device_gives_a_box_and_a_key() {
        let wait = |at: String, key: String| Wait { at, key }.valid();
        let boxed = "f".repeat(64);

        assert!(wait(boxed.clone(), "key".into()));
        assert!(!wait("F".repeat(64), "key".into()));
        assert!(!wait("f".repeat(63), "key".into()));
        assert!(!wait(boxed.clone(), String::new()));
        assert!(!wait(boxed, "k".repeat(201)));
        assert_eq!(
            serde_json::to_value(Wait {
                at: "b".into(),
                key: "k".into()
            })
            .unwrap(),
            serde_json::json!({ "box": "b", "pub": "k" })
        );
    }

    #[test]
    fn a_box_leaves_out_the_envelope_until_there_is_one() {
        let waiting = BoxAnswer {
            key: "k".into(),
            envelope: None,
        };
        assert_eq!(
            serde_json::to_value(&waiting).unwrap(),
            serde_json::json!({ "pub": "k" })
        );
        assert_eq!(
            serde_json::from_str::<BoxAnswer>(r#"{"pub":"k"}"#).unwrap(),
            waiting
        );
        assert_eq!(
            serde_json::from_str::<BoxAnswer>(r#"{"pub":"k","envelope":"e"}"#)
                .unwrap()
                .envelope
                .as_deref(),
            Some("e")
        );
    }

    #[test]
    fn an_envelope_is_a_non_empty_string_within_four_kilobytes() {
        let valid = |envelope: String| Envelope { envelope }.valid();

        assert!(valid("sealed".into()));
        assert!(!valid(String::new()));
        assert!(!valid("e".repeat(4097)));
        assert!(serde_json::from_str::<Envelope>("null").is_err());
    }
}
