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
pub mod toggle;

use serde::{Deserialize, Deserializer};
use serde_json::Value;

/// The first letter of a web address's host, upper-cased, `www.` left out (primitives.tsx hostInitial): what a site's
/// icon shows before its page's is known. None for an IP address or no web host.
pub fn host_initial(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https" | "ftp") {
        return None;
    }
    let host = match parsed.host()? {
        url::Host::Domain(h) => h.to_lowercase(),
        url::Host::Ipv4(_) | url::Host::Ipv6(_) => return None,
    };
    host.strip_prefix("www.")
        .unwrap_or(&host)
        .chars()
        .next()
        .map(|c| c.to_uppercase().collect())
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

/// `count` and the noun, plural when it isn't one (store/model plural).
pub fn plural(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

/// An address without its http(s) scheme, as the panes title a site.
pub fn without_scheme(origin: &str) -> &str {
    origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"))
        .unwrap_or(origin)
}

pub(crate) fn non_empty_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(Option::<String>::deserialize(d)
        .ok()
        .flatten()
        .filter(|s| !s.is_empty()))
}

pub(crate) fn lossy_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(String::deserialize(d).unwrap_or_default())
}

pub(crate) fn lossy_bool<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(bool::deserialize(d).unwrap_or(false))
}

pub(crate) fn lossy_strings<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Ok(Vec::<Value>::deserialize(d)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect())
}

pub(crate) fn lossy_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    Ok(Value::deserialize(d)
        .ok()
        .and_then(|v| v.as_f64())
        .unwrap_or(0.)
        .max(0.) as u64)
}

pub(crate) fn parse_array<T: serde::de::DeserializeOwned + Default>(
    v: &Value,
    key: &str,
) -> Option<Vec<T>> {
    Some(
        v.get(key)?
            .as_array()?
            .iter()
            .filter(|e| e.is_object())
            .map(|e| serde_json::from_value(e.clone()).unwrap_or_default())
            .collect(),
    )
}
