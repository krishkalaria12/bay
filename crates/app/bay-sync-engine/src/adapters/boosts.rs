//! Boosts across devices (sync/boosts.ts): one record a Boost, its look and CSS and whether it's on. Its JavaScript
//! never leaves this device: scripts sit beside Boosts in boosts.json, not in them, so no record carries one, and a
//! record another device sends can't bring code either (`normalize_boost` keeps only what a Boost has).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use bay_core::sync::scope::{Adapter, BaseToken, Extraction, PublishPlan};
use bay_state::DataDir;
use indexmap::{IndexMap, IndexSet};
use regex::Regex;
use serde_json::{Map, Value, json};

use super::number;
use crate::host::Host;

const PREFIX: &str = "boost:";
const DOC: &str = "boosts.json";
const MAX_NAME: usize = 80;
const MAX_CSS: usize = 200_000;
const MAX_SELECTORS: usize = 300;
const MAX_SELECTOR: usize = 2_000;

/// The first `max` UTF-16 units of `text`, as JavaScript's `slice` cuts it (a cut pair's half becomes U+FFFD).
fn slice_utf16(text: &str, max: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().take(max).collect();
    String::from_utf16_lossy(&units)
}

fn text(value: Option<&Value>, max: usize) -> String {
    value
        .and_then(Value::as_str)
        .map_or_else(String::new, |s| slice_utf16(s, max))
}

fn finite(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64).filter(|n| n.is_finite())
}

fn clamp01(value: Option<&Value>, fallback: f64) -> f64 {
    finite(value).map_or(fallback, |n| n.clamp(0.0, 1.0))
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n' | '\u{c}')
}

/// A selector safe to put in a rule (cleanSelector): balanced, with no unescaped rule delimiters or comments.
pub fn clean_selector(value: &Value) -> Option<String> {
    let sel = value.as_str()?.trim_start_matches(is_space);
    let has_backslash = sel.contains('\\');
    let sel = if has_backslash {
        let chars: Vec<char> = sel.chars().collect();
        let mut end = chars.len();
        // A final escaped space is identifier text, unlike padding.
        while end > 0 && is_space(chars[end - 1]) {
            let slashes = chars[..end - 1]
                .iter()
                .rev()
                .take_while(|c| **c == '\\')
                .count();
            if slashes % 2 == 1 {
                break;
            }
            end -= 1;
        }
        chars[..end].iter().collect::<String>()
    } else {
        sel.trim_end_matches(is_space).to_owned()
    };
    if sel.is_empty() || sel.encode_utf16().count() > MAX_SELECTOR || sel.contains('\0') {
        return None;
    }
    let replaced;
    let syntax: &str = if has_backslash {
        static ESCAPES: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?i)\\(?:[0-9a-f]{1,6}(?:\r\n|[ \t\r\n\x0c])?|[^\r\n\x0c])")
                .expect("the escape pattern compiles")
        });
        replaced = ESCAPES.replace_all(&sel, "x");
        replaced.as_ref()
    } else {
        &sel
    };
    let mut closing = Vec::new();
    let mut quote = None;
    let mut chars = syntax.chars().peekable();
    while let Some(c) = chars.next() {
        if let Some(open) = quote {
            if matches!(c, '\r' | '\n' | '\u{c}') {
                return None;
            }
            if c == open {
                quote = None;
            }
            continue;
        }
        let next = chars.peek().copied();
        if c == '"' || c == '\'' {
            quote = Some(c);
        } else if matches!(c, '{' | '}' | '<' | '\\' | ';' | '@')
            || (c == '/' && next == Some('*'))
            || (c == '*' && next == Some('/'))
        {
            return None;
        } else if c == '(' || c == '[' {
            closing.push(if c == '(' { ')' } else { ']' });
        } else if (c == ')' || c == ']') && closing.pop() != Some(c) {
            return None;
        }
    }
    (quote.is_none() && closing.is_empty()).then_some(sel)
}

fn selectors(value: Option<&Value>) -> Vec<Value> {
    let mut out: IndexSet<String> = IndexSet::new();
    for s in value.and_then(Value::as_array).into_iter().flatten() {
        if let Some(sel) = clean_selector(s) {
            out.insert(sel);
        }
        if out.len() >= MAX_SELECTORS {
            break;
        }
    }
    out.into_iter().map(Value::String).collect()
}

/// A font family safe to quote in CSS (cleanFont); "" for none.
fn clean_font(value: Option<&Value>) -> String {
    let Some(font) = value.and_then(Value::as_str) else {
        return String::new();
    };
    let kept: String = font
        .chars()
        .filter(|c| {
            !matches!(
                c,
                '"' | '\'' | '\\' | ';' | '{' | '}' | '<' | '>' | '\n' | '\r'
            )
        })
        .collect();
    slice_utf16(kept.trim(), 100)
}

fn normalize_color(value: Option<&Value>) -> Value {
    let Some(color) = value.filter(|v| v.is_object()) else {
        return Value::Null;
    };
    let accent = color
        .get("accent")
        .and_then(Value::as_str)
        .filter(|a| {
            a.len() == 7 && a.starts_with('#') && a[1..].bytes().all(|b| b.is_ascii_hexdigit())
        })
        .map_or_else(|| "#4F7BE8".to_owned(), str::to_uppercase);
    let spread = finite(color.get("spread")).map_or(40.0, |s| (s.round() % 360.0 + 360.0) % 360.0);
    json!({
        "accent": accent,
        "spread": number(spread),
        "contrast": number(clamp01(color.get("contrast"), 0.55)),
        "brightness": number(clamp01(color.get("brightness"), 0.5)),
        "saturation": number(clamp01(color.get("saturation"), 0.3)),
        "theme": color.get("theme") == Some(&Value::Bool(true)),
    })
}

/// A Boost from anything (a saved file, a sync record): None when it can't be one (normalizeBoost).
pub fn normalize_boost(value: &Value) -> Option<Map<String, Value>> {
    let value = value.as_object()?;
    let id = text(value.get("id"), 100);
    let raw = value
        .get("host")
        .and_then(Value::as_str)
        .map_or_else(String::new, |h| {
            let h = h.trim().to_lowercase();
            let h = h.strip_suffix('.').unwrap_or(&h);
            h.strip_prefix("www.").unwrap_or(h).to_owned()
        });
    let host_ok = !raw.is_empty()
        && raw.split('.').all(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        });
    if id.is_empty() || !host_ok {
        return None;
    }
    let at = finite(value.get("createdAt")).unwrap_or(0.0);
    let size = finite(value.get("size")).map_or(1.0, |s| s.clamp(0.5, 3.0));
    let name = text(value.get("name"), MAX_NAME);
    let text_case = value
        .get("textCase")
        .and_then(Value::as_str)
        .filter(|case| matches!(*case, "uppercase" | "lowercase" | "capitalize"))
        .unwrap_or("none");
    let Value::Object(boost) = json!({
        "id": id,
        "host": raw,
        "name": if name.trim().is_empty() { "My Boost" } else { name.trim() },
        "enabled": value.get("enabled") != Some(&Value::Bool(false)),
        "createdAt": number(at),
        "updatedAt": number(finite(value.get("updatedAt")).unwrap_or(at)),
        "color": normalize_color(value.get("color")),
        "invert": value.get("invert") == Some(&Value::Bool(true)),
        "font": clean_font(value.get("font")),
        "size": number(size),
        "textCase": text_case,
        "zaps": selectors(value.get("zaps")),
        "focus": selectors(value.get("focus")),
        "css": text(value.get("css"), MAX_CSS),
    }) else {
        unreachable!("json! of an object is an object")
    };
    Some(boost)
}

/// Parses boosts.json text as an object; None when it isn't one (an unreadable file is left alone).
fn parse_doc(raw: Option<&str>) -> Option<Map<String, Value>> {
    match raw {
        None | Some("") => Some(Map::new()),
        Some(text) => match serde_json::from_str(text).ok()? {
            Value::Object(map) => Some(map),
            _ => None,
        },
    }
}

/// boosts.json as an object; None when it isn't one (an unreadable file is left alone).
fn read(dir: &DataDir) -> Option<Map<String, Value>> {
    let raw = dir.read(DOC).ok()?;
    parse_doc(raw.as_deref())
}

fn boosts_of(doc: &Map<String, Value>) -> IndexMap<String, Map<String, Value>> {
    doc.get("boosts")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(_, raw)| normalize_boost(raw))
        .map(|b| (b["id"].as_str().unwrap_or_default().to_owned(), b))
        .collect()
}

fn extract_values(doc: &Map<String, Value>) -> IndexMap<String, Value> {
    boosts_of(doc)
        .into_iter()
        .map(|(id, mut boost)| {
            boost.remove("id");
            (format!("{PREFIX}{id}"), Value::Object(boost))
        })
        .collect()
}

type BoostsSyncCache = HashMap<PathBuf, (Option<String>, BaseToken)>;

/// Last synced raw `boosts.json` content and `BaseToken` per data directory path, so idle 15-second
/// sync cycles skip re-parsing and normalizing boosts when neither the file nor `base` changed.
static BOOSTS_SYNC_CACHE: LazyLock<Mutex<BoostsSyncCache>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub struct BoostsAdapter {
    host: Arc<dyn Host>,
    dir: DataDir,
    pending: Option<(PathBuf, Option<String>)>,
}

impl BoostsAdapter {
    pub fn new(host: Arc<dyn Host>, dir: DataDir) -> Self {
        Self {
            host,
            dir,
            pending: None,
        }
    }
}

impl Adapter for BoostsAdapter {
    fn prefix(&self) -> &str {
        PREFIX
    }

    fn plan_publish(&mut self, _base: &IndexMap<String, String>, token: BaseToken) -> PublishPlan {
        let Ok(path) = self.dir.path(DOC) else {
            return PublishPlan::Skip;
        };
        let Ok(raw) = self.dir.read(DOC) else {
            return PublishPlan::Skip;
        };
        {
            let cache = BOOSTS_SYNC_CACHE
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some((last_raw, last_token)) = cache.get(&path)
                && *last_token == token
                && *last_raw == raw
            {
                return PublishPlan::Skip;
            }
        }
        let Some(doc) = parse_doc(raw.as_deref()) else {
            return PublishPlan::Skip;
        };
        let values = extract_values(&doc);
        self.pending = Some((path, raw));
        PublishPlan::Full(Extraction {
            values,
            ignore: None,
        })
    }

    fn on_base_synced(&mut self, token: BaseToken) {
        if let Some((path, raw)) = self.pending.take() {
            let mut cache = BOOSTS_SYNC_CACHE
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if cache.len() >= 64 && !cache.contains_key(&path) {
                cache.clear();
            }
            cache.insert(path, (raw, token));
        }
    }

    fn extract(&mut self, _base: &dyn Fn(&str) -> Option<Value>) -> Option<Extraction> {
        // Unreadable here: publish nothing rather than deletions.
        let doc = read(&self.dir)?;
        Some(Extraction {
            values: extract_values(&doc),
            ignore: None,
        })
    }

    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        changed: &IndexSet<String>,
        base: &dyn Fn(&str) -> Option<Value>,
    ) -> bool {
        let mut upserts = Vec::new();
        let mut removed = Vec::new();
        for key in changed {
            let Some(id) = key.strip_prefix(PREFIX) else {
                continue;
            };
            match visible.get(key) {
                None => removed.push(id.to_owned()),
                // A malformed record changes nothing: only a tombstone removes a Boost.
                Some(Value::Object(record)) => {
                    let mut record = record.clone();
                    record.insert("id".into(), Value::String(id.to_owned()));
                    upserts.extend(normalize_boost(&Value::Object(record)));
                }
                Some(_) => {}
            }
        }
        if upserts.is_empty() && removed.is_empty() {
            return true;
        }
        let previous: IndexMap<String, Option<Value>> =
            changed.iter().map(|key| (key.clone(), base(key))).collect();
        self.host.change_boosts(Box::new(move |doc| {
            let mut boosts = boosts_of(doc);
            let unchanged = |id: &str| {
                let current = boosts.get(id).map(|boost| {
                    let mut record = boost.clone();
                    record.remove("id");
                    Value::Object(record)
                });
                previous.get(&format!("{PREFIX}{id}")) == Some(&current)
            };
            let upserts: Vec<_> = upserts
                .into_iter()
                .filter(|b| unchanged(b["id"].as_str().unwrap_or_default()))
                .collect();
            let removed: Vec<_> = removed.into_iter().filter(|id| unchanged(id)).collect();
            let mut scripts = doc
                .get("scripts")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            for boost in upserts {
                let id = boost["id"].as_str().unwrap_or_default().to_owned();
                // Consent belongs to the site where this device turned the script on: a synced host edit can't carry it.
                let moved = boosts.get(&id).map(|b| &b["host"]) != Some(&boost["host"]);
                if moved && let Some(Value::Object(rules)) = doc.get_mut("elementRules") {
                    rules.remove(&id);
                }
                if moved && let Some(Value::Object(script)) = scripts.get_mut(&id) {
                    script.insert("enabled".into(), Value::Bool(false));
                    script.insert("privateWindows".into(), Value::Bool(false));
                }
                boosts.insert(id, boost);
            }
            for id in removed {
                boosts.shift_remove(&id);
                scripts.remove(&id);
                if let Some(Value::Object(rules)) = doc.get_mut("elementRules") {
                    rules.remove(&id);
                }
            }
            let boosts: Map<String, Value> = boosts
                .into_iter()
                .map(|(id, b)| (id, Value::Object(b)))
                .collect();
            doc.insert("version".into(), json!(1));
            doc.entry("on").or_insert(Value::Bool(true));
            doc.insert("boosts".into(), Value::Object(boosts));
            doc.insert("scripts".into(), Value::Object(scripts));
            doc.entry("scriptsAcknowledged")
                .or_insert(Value::Bool(false));
            true
        }))
    }

    fn edited_at(&self, value: &Value) -> Option<i64> {
        finite(value.get("updatedAt")).map(|at| at as i64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selectors_with_rule_delimiters_or_comments_are_refused() {
        let ok = |s: &str| clean_selector(&json!(s));
        assert_eq!(ok("  .ad  ").as_deref(), Some(".ad"));
        assert_eq!(ok(r"#a\ ").as_deref(), Some(r"#a\ "));
        assert_eq!(ok(r".a\{b").as_deref(), Some(r".a\{b"));
        assert_eq!(ok(r".\31 23").as_deref(), Some(r".\31 23"));
        assert_eq!(
            ok(r#"a[title="x;y"]"#).as_deref(),
            Some(r#"a[title="x;y"]"#)
        );
        for bad in [
            "a{}",
            "a;b",
            "@media",
            "a /* x */",
            "a(",
            "a)",
            "a[x",
            "\"open",
            "a<b",
            "",
            "   ",
            "a\0b",
            "a\\\nb",
            "\"line\nbreak\"",
            "a */ b",
        ] {
            assert_eq!(ok(bad), None, "{bad}");
        }
        // Even number of trailing backslashes before spaces: spaces are padding and stripped.
        assert_eq!(ok(r"#a\\   ").as_deref(), Some(r"#a\\"));
        // Quoted comments and delimiters remain valid.
        assert_eq!(
            ok(r#"a[data-x="/*ok;*/"]"#).as_deref(),
            Some(r#"a[data-x="/*ok;*/"]"#)
        );
        // Hex escape with CRLF terminator.
        assert_eq!(ok(".\\000031\r\nfoo").as_deref(), Some(".\\000031\r\nfoo"));
        // Selector exceeding MAX_SELECTOR UTF-16 units is refused.
        let too_long = "a".repeat(MAX_SELECTOR + 1);
        assert_eq!(ok(&too_long), None);
        let exact_max = "a".repeat(MAX_SELECTOR);
        assert_eq!(ok(&exact_max).as_deref(), Some(exact_max.as_str()));
        // Deduplication preserves order and caps at MAX_SELECTORS.
        let mut raw = vec![json!(".z"), json!(".a"), json!(".z")];
        for i in 0..MAX_SELECTORS + 20 {
            raw.push(json!(format!(".s{i}")));
        }
        let cleaned = selectors(Some(&Value::Array(raw)));
        assert_eq!(cleaned.len(), MAX_SELECTORS);
        assert_eq!(cleaned[0], json!(".z"));
        assert_eq!(cleaned[1], json!(".a"));
        assert_eq!(cleaned[2], json!(".s0"));
    }

    #[test]
    fn a_record_is_cleaned_as_the_react_native_app_cleans_it() {
        let boost = normalize_boost(&json!({
            "id": "b1", "host": " WWW.Example.com. ", "name": "  ", "createdAt": 5, "size": 9,
            "color": {"accent": "#abcdef", "spread": -30.4, "contrast": 2}, "textCase": "shout",
            "font": "Ge\"or;gia", "zaps": [".a", ".a", "b{"], "script": "alert(1)",
        }))
        .unwrap();
        assert_eq!(
            Value::Object(boost).to_string(),
            r##"{"id":"b1","host":"example.com","name":"My Boost","enabled":true,"createdAt":5,"updatedAt":5,"color":{"accent":"#ABCDEF","spread":330,"contrast":1,"brightness":0.5,"saturation":0.3,"theme":false},"invert":false,"font":"Georgia","size":3,"textCase":"none","zaps":[".a"],"focus":[],"css":""}"##
        );
        assert!(normalize_boost(&json!({"id": "b", "host": "a/b"})).is_none());
        assert!(normalize_boost(&json!({"host": "a.com"})).is_none());
    }
}
