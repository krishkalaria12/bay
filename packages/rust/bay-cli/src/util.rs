//! Small helpers shared by the command: home expansion, clipping, sleeping and the `*`/`?` glob a wait uses.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Map, Value};

/// The current user's home folder, as the platform keeps it.
pub fn home_dir() -> PathBuf {
    #[cfg(windows)]
    if let Some(home) = std::env::var_os("USERPROFILE") {
        return PathBuf::from(home);
    }

    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home);
    }

    PathBuf::from(".")
}

/// `~` and `~/x` become the home folder; anything else is left as given.
pub fn expand_home(path: &str) -> String {
    if path == "~" {
        return home_dir().to_string_lossy().into_owned();
    }

    if let Some(rest) = path.strip_prefix("~/") {
        return home_dir().join(rest).to_string_lossy().into_owned();
    }

    path.to_owned()
}

/// A plain JSON object; arrays and scalars are out.
pub fn is_record(value: &Value) -> bool {
    matches!(value, Value::Object(_))
}

pub fn as_record(value: &Value) -> Option<&Map<String, Value>> {
    value.as_object()
}

pub fn as_string(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str)
}

/// At most `max` characters, then how many more there were.
pub fn clip(text: &str, max: usize) -> String {
    let length = text.chars().count();

    if length <= max {
        return text.to_owned();
    }

    let head: String = text.chars().take(max).collect();

    format!("{head}… ({} more characters)", length - max)
}

pub async fn sleep(ms: u64) {
    if ms > 0 {
        tokio::time::sleep(Duration::from_millis(ms)).await;
    }
}

pub fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or(0)
}

/// A `*`/`?` glob over a whole string: `*` any run of characters, `?` one.
pub fn wildcard_match(pattern: &str, value: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let value: Vec<char> = value.chars().collect();
    let mut p = 0;
    let mut s = 0;
    let mut star: Option<usize> = None;
    let mut mark = 0;

    while s < value.len() {
        if p < pattern.len() && (pattern[p] == value[s] || pattern[p] == '?') {
            p += 1;
            s += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            mark = s;
            p += 1;
        } else if let Some(at) = star {
            p = at + 1;
            mark += 1;
            s = mark;
        } else {
            return false;
        }
    }

    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }

    p == pattern.len()
}

/// `1234 ms`, or `1.2 s` once it is a second or more.
pub fn format_relative_ms(ms: f64) -> String {
    if ms < 1000.0 {
        format!("{} ms", ms.round())
    } else {
        format!("{:.1} s", ms / 1000.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_whole_urls() {
        assert!(wildcard_match(
            "https://example.com/*",
            "https://example.com/a/b"
        ));
        assert!(wildcard_match("**?q=*", "https://x/?q=1"));
        assert!(!wildcard_match(
            "https://example.com/a",
            "https://example.com/b"
        ));
        assert!(wildcard_match("*", ""));
    }

    #[test]
    fn clips_by_characters() {
        assert_eq!(clip("abcdef", 3), "abc… (3 more characters)");
        assert_eq!(clip("abc", 3), "abc");
    }
}
