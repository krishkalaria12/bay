//! What the engine-backed settings panes show (components/settings/panes Privacy, Passwords, Autofill, Extensions and
//! Sync): the engine's answers read into rows, and the words the rows say. The app draws them.

pub mod autofill;
pub mod awake_sites;
pub mod extensions;
pub mod live_folders;
pub mod passwords;
pub mod privacy;
pub mod reorder;
pub mod scroll;
pub mod spaces;
pub mod sync;
pub mod widevine;

use bay_engine_api::Refused;
use bay_engine_api::calls::Pref;
use serde_json::Value;

/// What protects Chromium's local encryption key.
pub const DATA_PROTECTION: &str = if cfg!(target_os = "macos") {
    "your macOS Keychain"
} else if cfg!(target_os = "windows") {
    "Windows Data Protection (DPAPI)"
} else {
    "Secret Service"
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwitchPref {
    pub on: bool,
    pub managed: bool,
}

impl SwitchPref {
    /// None when the preference couldn't be read.
    pub fn read(answer: Result<Pref, Refused>) -> Option<Self> {
        let pref = answer.ok()?;
        Some(Self {
            on: pref.value.as_bool()?,
            managed: pref.managed,
        })
    }
}

static LOCAL_GROUPING: std::sync::OnceLock<fn(u64) -> Option<String>> = std::sync::OnceLock::new();

/// Lets the host write numbers as the Mac's region does (`toLocaleString`, e.g. 2,47,445 in India); the first call wins.
pub fn set_local_grouping(format: fn(u64) -> Option<String>) {
    let _ = LOCAL_GROUPING.set(format);
}

/// A number as `toLocaleString` writes it: the host's region when it has said how, else English thousands.
pub fn grouped(n: u64) -> String {
    if let Some(text) = LOCAL_GROUPING.get().and_then(|format| format(n)) {
        return text;
    }
    english_grouped(n)
}

/// A number with English thousands separators.
pub fn english_grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// "1 tab", "2,310 tabs": `count` as the region writes it, and the noun.
pub fn plural(count: usize, noun: &str) -> String {
    format!(
        "{} {noun}{}",
        grouped(count as u64),
        if count == 1 { "" } else { "s" }
    )
}

/// An address without its http(s) scheme, as the panes title a site.
pub fn without_scheme(origin: &str) -> &str {
    origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"))
        .unwrap_or(origin)
}

pub(crate) fn text(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

pub(crate) fn optional_text(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

pub(crate) fn flag(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::as_bool).unwrap_or(false)
}

pub(crate) fn texts(v: &Value, key: &str) -> Vec<String> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|s| s.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn policy_and_unavailable_switches_are_distinct() {
    use bay_engine_api::{Service, calls::PrefsGet};
    use serde_json::json;
    assert_eq!(
        SwitchPref::read(PrefsGet::read(json!({"value":false,"managed":true}))),
        Some(SwitchPref {
            on: false,
            managed: true
        })
    );
    let missing = PrefsGet::read(json!({"error":"missing"}));
    assert_eq!(SwitchPref::read(missing), None);
}
