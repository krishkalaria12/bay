//! Small helpers shared by the command: home expansion, clipping, sleeping and the `*`/`?` glob a wait uses.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value;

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clips_by_characters() {
        assert_eq!(clip("abcdef", 3), "abc… (3 more characters)");
        assert_eq!(clip("abc", 3), "abc");
    }
}
