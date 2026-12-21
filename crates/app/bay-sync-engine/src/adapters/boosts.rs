//! Boosts across devices (sync/boosts.ts): one record a Boost, its look and CSS and whether it's on. Its JavaScript
//! never leaves this device.

use std::sync::Arc;

use bay_core::sync::scope::{Adapter, Extraction};
use bay_state::{DataDir, JsNumber};
use indexmap::{IndexMap, IndexSet};
use serde::Serialize;
use serde_json::{Map, Value, json};

use super::extraction;
use crate::host::Host;

const PREFIX: &str = "boost:";
const DOC: &str = "boosts.json";
const MAX_NAME: usize = 80;
const MAX_CSS: usize = 200_000;
const MAX_SELECTORS: usize = 300;
const MAX_SELECTOR: usize = 2_000;

#[derive(Serialize)]
struct ColorRecord {
    accent: String,
    spread: JsNumber,
    contrast: JsNumber,
    brightness: JsNumber,
    saturation: JsNumber,
    theme: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BoostRecord {
    id: String,
    host: String,
    name: String,
    enabled: bool,
    created_at: JsNumber,
    updated_at: JsNumber,
    color: Option<ColorRecord>,
    invert: bool,
    font: String,
    size: JsNumber,
    text_case: &'static str,
    zaps: Vec<String>,
    focus: Vec<String>,
    css: String,
}

fn slice_utf16(text: &str, max: usize) -> String {
    String::from_utf16_lossy(&text.encode_utf16().take(max).collect::<Vec<_>>())
}

fn text(value: Option<&Value>, max: usize) -> String {
    value
        .and_then(Value::as_str)
        .map_or_else(String::new, |s| slice_utf16(s, max))
}

fn finite(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64).filter(|n| n.is_finite())
}

fn clamp01(value: Option<&Value>, fallback: f64) -> JsNumber {
    JsNumber(finite(value).map_or(fallback, |n| n.clamp(0.0, 1.0)))
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n' | '\u{c}')
}

/// A selector safe to put in a rule (cleanSelector): balanced, with no unescaped rule delimiters or comments.
pub fn clean_selector(value: &Value) -> Option<String> {
    let sel = value.as_str()?.trim_start_matches(is_space);
    let mut end = sel.len();
    while sel[..end].ends_with(is_space) {
        let last = sel[..end].chars().next_back()?;
        let before = &sel[..end - last.len_utf8()];
        if before.chars().rev().take_while(|&c| c == '\\').count() % 2 == 1 {
            break;
        }
        end -= last.len_utf8();
    }
    let sel = &sel[..end];
    if sel.is_empty() || sel.encode_utf16().count() > MAX_SELECTOR || sel.contains('\0') {
        return None;
    }
    let (mut chars, mut quote, mut closing) = (sel.chars().peekable(), None, Vec::new());
    while let Some(c) = chars.next() {
        if c == '\\' {
            let escaped = chars.next()?;
            if matches!(escaped, '\r' | '\n' | '\u{c}') {
                return None;
            }
            if escaped.is_ascii_hexdigit() {
                for _ in 1..6 {
                    if chars.peek().is_some_and(char::is_ascii_hexdigit) {
                        chars.next();
                    } else {
                        break;
                    }
                }
                if chars.peek().copied().is_some_and(is_space)
                    && chars.next() == Some('\r')
                    && chars.peek() == Some(&'\n')
                {
                    chars.next();
                }
            }
            continue;
        }
        if let Some(open) = quote {
            if matches!(c, '\r' | '\n' | '\u{c}') {
                return None;
            }
            if c == open {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '{' | '}' | '<' | ';' | '@' => return None,
            '/' if chars.peek() == Some(&'*') => return None,
            '*' if chars.peek() == Some(&'/') => return None,
            '(' => closing.push(')'),
            '[' => closing.push(']'),
            ')' | ']' if closing.pop() != Some(c) => return None,
            _ => {}
        }
    }
    (quote.is_none() && closing.is_empty()).then(|| sel.to_owned())
}

fn selectors(value: Option<&Value>) -> Vec<String> {
    let mut out = Vec::new();
    for s in value.and_then(Value::as_array).into_iter().flatten() {
        if let Some(sel) = clean_selector(s)
            && !out.contains(&sel)
        {
            out.push(sel);
        }
        if out.len() >= MAX_SELECTORS {
            break;
        }
    }
    out
}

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

fn normalize_color(value: Option<&Value>) -> Option<ColorRecord> {
    let c = value?.as_object()?;
    let accent = c
        .get("accent")
        .and_then(Value::as_str)
        .filter(|a| {
            a.len() == 7 && a.starts_with('#') && a[1..].bytes().all(|b| b.is_ascii_hexdigit())
        })
        .map_or_else(|| "#4F7BE8".to_owned(), str::to_uppercase);
    Some(ColorRecord {
        accent,
        spread: JsNumber(
            finite(c.get("spread")).map_or(40.0, |s| (s.round() % 360.0 + 360.0) % 360.0),
        ),
        contrast: clamp01(c.get("contrast"), 0.55),
        brightness: clamp01(c.get("brightness"), 0.5),
        saturation: clamp01(c.get("saturation"), 0.3),
        theme: c.get("theme") == Some(&Value::Bool(true)),
    })
}

/// A Boost from anything (a saved file, a sync record): None when it can't be one (normalizeBoost).
pub fn normalize_boost(value: &Value) -> Option<Map<String, Value>> {
    let v = value.as_object()?;
    let id = text(v.get("id"), 100);
    let raw = v
        .get("host")
        .and_then(Value::as_str)
        .map_or_else(String::new, |h| {
            let h = h.trim().to_lowercase();
            let h = h.strip_suffix('.').unwrap_or(&h);
            h.strip_prefix("www.").unwrap_or(h).to_owned()
        });
    let host_ok = !raw.is_empty()
        && raw.split('.').all(|l| {
            !l.is_empty()
                && l.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        });
    if id.is_empty() || !host_ok {
        return None;
    }
    let at = finite(v.get("createdAt")).unwrap_or(0.0);
    let name = text(v.get("name"), MAX_NAME);
    let rec = BoostRecord {
        id,
        host: raw,
        name: if name.trim().is_empty() {
            "My Boost".into()
        } else {
            name.trim().to_owned()
        },
        enabled: v.get("enabled") != Some(&Value::Bool(false)),
        created_at: JsNumber(at),
        updated_at: JsNumber(finite(v.get("updatedAt")).unwrap_or(at)),
        color: normalize_color(v.get("color")),
        invert: v.get("invert") == Some(&Value::Bool(true)),
        font: clean_font(v.get("font")),
        size: JsNumber(finite(v.get("size")).map_or(1.0, |s| s.clamp(0.5, 3.0))),
        text_case: match v.get("textCase").and_then(Value::as_str) {
            Some("uppercase") => "uppercase",
            Some("lowercase") => "lowercase",
            Some("capitalize") => "capitalize",
            _ => "none",
        },
        zaps: selectors(v.get("zaps")),
        focus: selectors(v.get("focus")),
        css: text(v.get("css"), MAX_CSS),
    };
    serde_json::to_value(rec).ok()?.as_object().cloned()
}

fn read(dir: &DataDir) -> Option<Map<String, Value>> {
    match dir.read(DOC).ok()? {
        None => Some(Map::new()),
        Some(text) if text.is_empty() => Some(Map::new()),
        Some(text) => serde_json::from_str::<Value>(&text)
            .ok()?
            .as_object()
            .cloned(),
    }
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

pub struct BoostsAdapter {
    host: Arc<dyn Host>,
    dir: DataDir,
}

impl BoostsAdapter {
    pub fn new(host: Arc<dyn Host>, dir: DataDir) -> Self {
        Self { host, dir }
    }
}

impl Adapter for BoostsAdapter {
    fn prefix(&self) -> &str {
        PREFIX
    }

    fn extract(&mut self, _base: &dyn Fn(&str) -> Option<Value>) -> Option<Extraction> {
        let doc = read(&self.dir)?;
        let values = boosts_of(&doc)
            .into_iter()
            .map(|(id, mut boost)| {
                boost.remove("id");
                (format!("{PREFIX}{id}"), Value::Object(boost))
            })
            .collect();
        Some(extraction(values))
    }

    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        changed: &IndexSet<String>,
        base: &dyn Fn(&str) -> Option<Value>,
    ) -> bool {
        let (mut upserts, mut removed) = (Vec::new(), Vec::new());
        for key in changed {
            let Some(id) = key.strip_prefix(PREFIX) else {
                continue;
            };
            match visible.get(key) {
                None => removed.push(id.to_owned()),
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
            changed.iter().map(|k| (k.clone(), base(k))).collect();
        self.host.change_boosts(Box::new(move |doc| {
            let mut boosts = boosts_of(doc);
            let unchanged = |id: &str| {
                let current = boosts.get(id).map(|b| {
                    let mut r = b.clone();
                    r.remove("id");
                    Value::Object(r)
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
                if boosts.get(&id).map(|b| &b["host"]) != Some(&boost["host"])
                    && let Some(Value::Object(script)) = scripts.get_mut(&id)
                {
                    script.insert("enabled".into(), Value::Bool(false));
                    script.insert("privateWindows".into(), Value::Bool(false));
                }
                boosts.insert(id, boost);
            }
            for id in removed {
                boosts.shift_remove(&id);
                scripts.remove(&id);
            }
            doc.insert("version".into(), json!(1));
            doc.entry("on").or_insert(Value::Bool(true));
            doc.insert(
                "boosts".into(),
                Value::Object(
                    boosts
                        .into_iter()
                        .map(|(id, b)| (id, Value::Object(b)))
                        .collect(),
                ),
            );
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
        ] {
            assert_eq!(ok(bad), None, "{bad}");
        }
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
