//! Only registered scalar properties may enter a payload, even when replaying a saved queue.
use regex::Regex;
use serde_json::{Map, Value};
use std::sync::LazyLock;

pub static REGISTRY: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../events.json")).expect("valid telemetry registry")
});

static VERSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\d{1,10}(?:\.\d{1,10}){0,4}(?:[-+][a-z0-9.-]{1,24})?$")
        .expect("version pattern")
});

static RULES: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
    [
    (r"(?i)-----BEGIN [^-]*PRIVATE KEY-----.*|(?:password|passwd|token|secret|api[_-]?key)\s*[:=]\s*\S+|bearer\s+\S+|(?:gh[pousr]_|github_pat_|glpat-|sk[-_]|rk_|xox[baprs]-|AKIA|ASIA)\S+|[\w+/=-]{40,}", "<token>"),
    (r"(?i)(?:[a-z][\w+.-]*://|(?:about|data|blob|javascript|mailto|file|chrome|bay|devtools|view-source):)\S*", "<url>"),
    (r"[^\s<>]+@[^\s<>]+", "<email>"),
    (r"(?:[a-zA-Z]:[\\/]|[~/\\])\S*", "<path>"),
    (r"(?i)\b[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}\b", "<id>"),
    (r"(?i)(?:\d{1,3}\.){3}\d{1,3}|(?:[0-9a-f]{0,4}:){2,}[0-9a-f:]*", "<ip>"),
    (r"(?i)\b[\w.-]+\.(?:pdf|png|jpeg|jpg|txt|json|zip|docx?|ips|mp4|html|rs|swift|js|csv)\b", "<file>"),
    (r"(?i)\b(?:localhost|(?:[\w-]+\.)+[a-z]{2,})\b", "<host>"),
    (r"(?i)[a-f0-9]{12,}", "<hex>"),
    (r"\d{5,}", "<n>"),
].into_iter().map(|(pat,label)| (Regex::new(pat).expect("sanitizer pattern"),label)).collect()
});

pub fn scrub(value: &str, limit: usize) -> String {
    let mut text: String = value
        .chars()
        .take(4096)
        .take_while(|c| !c.is_control() && !matches!(c, '"' | '\'' | '‘' | '“' | '`'))
        .collect();
    for (re, label) in RULES.iter() {
        if let std::borrow::Cow::Owned(clean) = re.replace_all(&text, *label) {
            text = clean;
        }
    }
    text.chars().take(limit).collect()
}

pub fn clean_properties(event: &str, props: &Value) -> Option<Value> {
    let fields = REGISTRY["events"].get(event)?.get("fields")?.as_object()?;
    let mut out = Map::new();
    for (key, value) in props.as_object()? {
        let Some(rule) = fields.get(key) else {
            continue;
        };
        if key.len() > 49
            || matches!(key.as_str(), "__proto__" | "prototype" | "constructor")
            || !key
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'$'))
        {
            continue;
        }
        let clean = match (rule, value) {
            (Value::String(kind), Value::String(text))
                if kind == "string" && key == "from_version" =>
            {
                if !VERSION.is_match(text) {
                    continue;
                }
                value.clone()
            }
            (Value::Array(options), Value::String(_)) if options.contains(value) => value.clone(),
            (Value::String(kind), Value::Bool(_)) if kind == "boolean" => value.clone(),
            (Value::String(kind), Value::Number(n))
                if kind == "number"
                    && n.as_f64()
                        .is_some_and(|n| n.abs() <= 9_007_199_254_740_991.) =>
            {
                value.clone()
            }
            (Value::String(kind), Value::String(text))
                if kind == "string"
                    && matches!(
                        key.as_str(),
                        "frames"
                            | "images"
                            | "samples"
                            | "$exception_list"
                            | "signature"
                            | "crashed_version"
                            | "crashed_build"
                            | "crash_type"
                            | "crash_signal"
                            | "crash_namespace"
                    ) =>
            {
                let Some(safe) = crate::crash::validated(key, text) else {
                    continue;
                };
                Value::String(safe)
            }
            (Value::String(kind), Value::String(text)) if kind == "string" => {
                Value::String(scrub(text, 64))
            }
            _ => continue,
        };
        out.insert(key.clone(), clean);
    }
    // Invalid required fields must not poison a whole batch on replay.
    let required: &[&str] = match event {
        "app_launched" => &["previous_session"],
        "app_session_ended" => &["duration_minutes"],
        "settings_section_opened" => &["section"],
        "settings_search_ended" => &["result"],
        "page_prompt_answered" => &["prompt", "answer"],
        "log" => &["level", "message"],
        _ => &[],
    };
    if (!fields.is_empty() && out.is_empty()) || required.iter().any(|key| !out.contains_key(*key))
    {
        return None;
    }
    Some(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_values_are_removed_before_truncation() {
        for secret in [
            "https://example.org/path",
            "about:settings",
            "name@private.org",
            "/Users/A/secret",
            "C:\\Users\\Someone",
            "10.0.0.1",
            "::1",
            "2001:db8::a",
            "test.txt",
            "localhost",
            "Bearer secret",
            "token=secret",
            "ghp_test",
            "sk-secret",
            "-----BEGIN PRIVATE KEY-----abc",
            "123456",
            "ab1937ff00ff",
        ] {
            let sanitized = scrub(secret, 64);
            assert!(sanitized.starts_with('<'), "{secret} -> {sanitized}");
            assert!(!sanitized.contains("secret"));
        }
        assert_eq!(scrub("ok\nprivate", 64), "ok");
        assert_eq!(scrub("ok\"private", 64), "ok");
        assert_eq!(scrub(&"👋".repeat(10000), 64).chars().count(), 64);
    }

    #[test]
    fn hostile_keys_and_incorrect_types_never_reach_an_otlp_record() {
        use serde_json::json;
        let malicious = json!({"__proto__":{"tabs_opened":9},"constructor":"bad","prototype":"bad","tabs_opened":3,"windows_opened":false,
             "spaces_opened":[1],"period_minutes":"https://secret.example","tabs_opened\n":"bad","$session_id":"bad","watch_report":"bad","url":"bad"});
        assert_eq!(
            clean_properties("usage_counts", &malicious),
            Some(json!({"tabs_opened":3}))
        );
        assert!(clean_properties("usage_counts", &json!({"tabs":1,"profiles":1})).is_none());
        assert!(clean_properties("log", &json!({"level":"debug","message":"secret"})).is_none());
        assert!(
            clean_properties(
                "app_updated",
                &json!({"from_version":"https://secret.example"})
            )
            .is_none()
        );
        for text in [
            "email test@example.com",
            "error at https://secret.example",
            "password=secret",
            "warn /Users/secret/path",
            "warn \nsecret",
        ] {
            let clean = clean_properties("log", &json!({"level":"warn","message":text})).unwrap();
            assert!(!clean.to_string().contains("secret"));
            assert!(!clean.to_string().contains("example.com"));
            assert_eq!(clean_properties("log", &clean), Some(clean));
        }
    }

    #[test]
    fn freeze_and_plugin_metrics_only_accept_registered_outcomes_and_counts() {
        use serde_json::json;

        for status in ["captured", "empty", "missed", "unsupported"] {
            let fields = json!({"stack_capture":status});
            assert_eq!(clean_properties("app_freeze", &fields), Some(fields));
        }
        let invalid = json!({"stack_capture":"unregistered", "address":"private"});
        assert_eq!(clean_properties("app_freeze", &invalid), None);
        let counts = json!({"plugin_changes_sent":3, "plugin_changes_coalesced":1, "sync_relay_puts":2, "sync_relay_put_bytes":1804});
        assert_eq!(clean_properties("usage_counts", &counts), Some(counts));
    }

    #[test]
    fn shared_property_contract() {
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../tests/hostile.json")).unwrap();
        for case in cases {
            let event = case["event"].as_str().unwrap();
            let filtered =
                clean_properties(event, &case["input"]).unwrap_or_else(|| serde_json::json!({}));
            assert_eq!(filtered, case["expected"], "{event}");
        }
    }
}
