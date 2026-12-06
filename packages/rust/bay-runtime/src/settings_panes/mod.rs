//! What the engine-backed settings panes show (components/settings/panes Privacy, Passwords, Autofill, Extensions and
//! Sync): the engine's answers read into rows, and the words the rows say. The app draws them.

pub mod autofill;
pub mod extensions;
pub mod passwords;
pub mod privacy;
pub mod reorder;
pub mod scroll;
pub mod sync;
pub mod toggle;

use serde_json::Value;

/// The first letter of a web address's host, upper-cased, `www.` left out (primitives.tsx hostInitial): what a site's
/// icon shows before its page's is known. None for an IP address or no web host.
pub fn host_initial(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    if !matches!(
        scheme.to_ascii_lowercase().as_str(),
        "http" | "https" | "ftp"
    ) {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority
        .rsplit('@')
        .next()?
        .split(':')
        .next()?
        .to_lowercase();
    if host.is_empty()
        || host.starts_with('[')
        || host.chars().all(|c| c.is_ascii_digit() || c == '.')
    {
        return None;
    }
    let shown = host.strip_prefix("www.").unwrap_or(&host);
    shown.chars().next().map(|c| c.to_uppercase().collect())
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
        assert_eq!(english_grouped(0), "0");
        assert_eq!(english_grouped(999), "999");
        assert_eq!(english_grouped(1000), "1,000");
        assert_eq!(english_grouped(1234567), "1,234,567");
    }

    #[test]
    fn plurals_and_schemes() {
        assert_eq!(plural(1, "Saved Password"), "1 Saved Password");
        assert_eq!(plural(3, "password"), "3 passwords");
        assert_eq!(without_scheme("https://example.com"), "example.com");
        assert_eq!(without_scheme("http://a.b:8080"), "a.b:8080");
        assert_eq!(without_scheme("file:///x"), "file:///x");
    }

    #[test]
    fn a_host_initial_leaves_out_www_and_addresses() {
        assert_eq!(host_initial("https://chatgpt.com").as_deref(), Some("C"));
        assert_eq!(
            host_initial("https://www.google.com/x").as_deref(),
            Some("G")
        );
        assert_eq!(
            host_initial("http://me@example.org:80").as_deref(),
            Some("E")
        );
        assert_eq!(host_initial("https://127.0.0.1"), None);
        assert_eq!(host_initial("https://[::1]"), None);
        assert_eq!(host_initial("file:///tmp"), None);
        assert_eq!(host_initial("about:blank"), None);
    }
}
