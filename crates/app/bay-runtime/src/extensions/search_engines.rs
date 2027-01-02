//! The search engines the extensions registered (components/extensions/searchEngines.ts, @bay/core engines.ts
//! extensionEnginesFromChrome): a profile's list from the engine replaces that profile's in the settings
//! (extensionSearchEngines), and leaves the other profiles' alone.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

static PLACEHOLDERS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{[^{}%]*\}").expect("a valid pattern"));

/// The engines a profile's extensions registered, as the settings keep them, from the engine's list (`{engines:
/// […]}`): one per extension, with a `%s` address, not the omnibox's.
pub fn extension_engines_from_chrome(profile: &str, list: &Value) -> Vec<Value> {
    let without = |url: &str| PLACEHOLDERS.replace_all(url, "").into_owned();
    let mut out: Vec<Value> = Vec::new();
    let Some(groups) = list.as_object() else {
        return out;
    };
    for row in groups
        .values()
        .filter_map(Value::as_array)
        .flatten()
        .filter(|row| row.is_object())
    {
        let Some(ext) = row
            .get("extension")
            .filter(|e| e.get("id").is_some_and(Value::is_string))
        else {
            continue;
        };
        if row.get("isOmniboxExtension").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let id = ext["id"].as_str().unwrap_or_default();
        let Some(url) = row
            .get("url")
            .and_then(Value::as_str)
            .filter(|u| u.contains("%s"))
        else {
            continue;
        };
        if out.iter().any(|o| o["extensionId"] == id) {
            continue;
        }
        let ext_name = ext.get("name").and_then(Value::as_str).unwrap_or_default();
        let name = row
            .get("name")
            .and_then(Value::as_str)
            .filter(|n| !n.is_empty())
            .unwrap_or(ext_name);
        let mut engine = Map::new();
        engine.insert("profile".into(), json!(profile));
        engine.insert("extensionId".into(), json!(id));
        engine.insert("extensionName".into(), json!(ext_name));
        engine.insert("name".into(), json!(name));
        engine.insert(
            "keyword".into(),
            json!(
                row.get("keyword")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
            ),
        );
        engine.insert("url".into(), json!(without(url)));
        if let Some(suggest) = row
            .get("suggestionsUrl")
            .and_then(Value::as_str)
            .filter(|u| u.contains("%s"))
        {
            engine.insert("suggestUrl".into(), json!(without(suggest)));
        }
        engine.insert(
            "isDefault".into(),
            json!(row.get("default").and_then(Value::as_bool) == Some(true)),
        );
        out.push(Value::Object(engine));
    }
    out
}

/// The settings' engines with this profile's replaced (applyExtensionSearchEngines); None when nothing changed.
pub fn apply(current: &[Value], profile: &str, engines: Vec<Value>) -> Option<Vec<Value>> {
    if current
        .iter()
        .filter(|e| e.get("profile").and_then(Value::as_str) == Some(profile))
        .eq(&engines)
    {
        return None;
    }
    let mut next: Vec<Value> = current
        .iter()
        .filter(|e| e.get("profile").and_then(Value::as_str) != Some(profile))
        .cloned()
        .collect();
    next.extend(engines);
    Some(next)
}

#[test]
fn unchanged_engines_do_not_reorder_profiles() {
    let p = serde_json::json!({"profile":"p"});
    let q = serde_json::json!({"profile":"q"});
    assert_eq!(apply(&[p.clone(), q], "p", vec![p]), None);
}
