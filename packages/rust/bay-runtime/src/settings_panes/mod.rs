//! What the engine-backed settings panes show (components/settings/panes Privacy, Passwords, Autofill, Extensions and
//! Sync): the engine's answers read into rows, and the words the rows say. The app draws them.

pub mod autofill;
pub mod extensions;
pub mod passwords;
pub mod privacy;
pub mod sync;

use serde_json::Value;

/// A number with thousands separators, as `toLocaleString` writes it in English.
pub fn grouped(n: u64) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_thousands() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1000), "1,000");
        assert_eq!(grouped(1234567), "1,234,567");
    }

    #[test]
    fn plurals_and_schemes() {
        assert_eq!(plural(1, "Saved Password"), "1 Saved Password");
        assert_eq!(plural(3, "password"), "3 passwords");
        assert_eq!(without_scheme("https://example.com"), "example.com");
        assert_eq!(without_scheme("http://a.b:8080"), "a.b:8080");
        assert_eq!(without_scheme("file:///x"), "file:///x");
    }
}
