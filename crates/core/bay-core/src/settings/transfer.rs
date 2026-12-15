//! Bay preferences files contain only selected, validated scalar choices and fixed menu bindings.
//! A plan owns its input so accepting a preview never reopens a file or trusts UI-supplied values.

use super::Words;
use crate::input::engines::built_in_engines;
use crate::store::BrowserPreferences;
use crate::store::model::{TEXT_SIZE_MAX, TEXT_SIZE_MIN, TEXT_SIZE_STEP};
use serde::Deserialize;
use serde::de::{Error, MapAccess, Visitor};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub const MAX_BYTES: usize = 64 * 1024;
const FORMAT: &str = "bay.preferences";
const VERSION: u8 = 2;
type Fields = BTreeMap<String, Value>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    format: String,
    version: u8,
    #[serde(deserialize_with = "unique_fields")]
    preferences: Fields,
}

// serde_json::Value would silently keep the last occurrence of a duplicate key.
fn unique_fields<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Fields, D::Error> {
    struct Unique;
    impl<'de> Visitor<'de> for Unique {
        type Value = Fields;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a preferences object")
        }
        fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Fields, M::Error> {
            let mut fields = Fields::new();
            while let Some((key, value)) = map.next_entry()? {
                if fields.insert(key, value).is_some() {
                    return Err(M::Error::custom("duplicate preference"));
                }
            }
            Ok(fields)
        }
    }
    d.deserialize_map(Unique)
}

impl Document {
    fn parse(bytes: &[u8]) -> Option<Fields> {
        // Serde also accepts positional arrays for structs. Only the named
        // JSON object is a preferences document.
        if bytes.len() > MAX_BYTES || bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{')
        {
            return None;
        }
        let mut doc: Self = serde_json::from_slice(bytes).ok()?;
        if doc.format != FORMAT || doc.preferences.is_empty() || !matches!(doc.version, 1 | VERSION)
        {
            return None;
        }
        if doc.version == 1 {
            for (old, new) in [("theme", "appearance"), ("searchEngineId", "searchEngine")] {
                if let Some(value) = doc.preferences.remove(old)
                    && doc.preferences.insert(new.into(), value).is_some()
                {
                    return None;
                }
            }
        }
        Some(doc.preferences)
    }
}

/// Only fixed browser commands can have a portable override. In particular, no command
/// arguments, plugin IDs, user scripts, bookmarks or system-wide hotkeys.
pub const SHORTCUTS: &[&str] = &[
    "newTab",
    "closeTab",
    "nextTab",
    "previousTab",
    "toggleSidebar",
    "reload",
    "findInPage",
];

fn valid_binding(value: &Value) -> bool {
    let Some(keys) = value.as_array() else {
        return false;
    };
    // [] restores this platform's default. [""] explicitly unbinds it.
    let Some((first, modifiers)) = keys.split_first() else {
        return true;
    };
    let Some(key) = first.as_str() else {
        return false;
    };
    if key.is_empty() {
        return modifiers.is_empty();
    }
    let mut chars = key.chars();
    let Some(c) = chars.next() else { return false };
    chars.next().is_none()
        && (c.is_ascii_graphic()
            || matches!(c, ' ' | '\t' | '\r' | '\u{8}' | '\u{f700}'..='\u{f717}' | '\u{f728}' | '\u{f729}' | '\u{f72b}'..='\u{f72d}'))
        && modifiers.len() <= 5
        && modifiers.iter().enumerate().all(|(i, m)| {
            matches!(
                m.as_str(),
                Some("control" | "option" | "shift" | "command" | "function")
            ) && !modifiers[..i].contains(m)
        })
}

fn engine(value: &Value) -> Option<String> {
    let id = value.as_str()?;
    built_in_engines()
        .into_iter()
        .find(|e| e.id == id)
        .map(|e| e.name)
}

/// Unknown names are skipped. A bad value for *any* known name invalidates the
/// whole document, including when this platform cannot apply that preference.
fn valid(key: &str, value: &Value) -> Option<bool> {
    Some(match key {
        "appearance" => matches!(value.as_str(), Some("system" | "light" | "dark")),
        "density" => matches!(value.as_str(), Some("compact" | "comfortable")),
        "textSize" => value.as_i64().is_some_and(|n| {
            (TEXT_SIZE_MIN..=TEXT_SIZE_MAX).contains(&n) && n % TEXT_SIZE_STEP == 0
        }),
        "searchEngine" => engine(value).is_some(),
        "searchSuggestions" | "blockContent" | "skipAmp" | "openSearchOnLaunch"
        | "previewGmail" | "previewGithub" | "showFullUrl" => value.is_boolean(),
        _ if key
            .strip_prefix("shortcut.")
            .is_some_and(|id| SHORTCUTS.contains(&id)) =>
        {
            valid_binding(value)
        }
        _ => return None,
    })
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct PreferenceRow {
    pub key: String,
    pub label: String,
    pub before: Option<String>,
    pub value: String,
}

/// Only keys the host supports are present. Null represents a local choice that
/// must never leave this device, such as a custom search engine.
#[derive(Default)]
pub struct Snapshot(Fields);

impl Snapshot {
    pub fn put(&mut self, key: &str, value: Value) {
        if let Some(ok) = valid(key, &value) {
            self.0
                .insert(key.into(), if ok { value } else { Value::Null });
        }
    }

    pub(crate) fn mobile(prefs: &BrowserPreferences) -> Self {
        let mut current = Self::default();
        current.put("appearance", json!(prefs.theme));
        current.put("searchEngine", json!(prefs.search_engine_id));
        current.put("searchSuggestions", json!(prefs.search_suggestions));
        current.put("textSize", json!(prefs.text_size));
        current.put("openSearchOnLaunch", json!(prefs.open_search_on_launch));
        current.put("skipAmp", json!(prefs.skip_amp));
        current.put("blockContent", json!(prefs.block_content));
        current
    }

    pub fn export(mut self) -> PreferencePlan {
        self.0.retain(|_, v| !v.is_null());
        PreferencePlan {
            values: self.0,
            before: None,
            skipped: 0,
        }
    }

    pub fn preview(self, bytes: &[u8]) -> Option<PreferencePlan> {
        let mut skipped = 0;
        let mut values = Fields::new();
        let mut before = Fields::new();
        for (key, value) in Document::parse(bytes)? {
            if valid(&key, &value) == Some(false) {
                return None;
            }
            match self.0.get(&key) {
                None => skipped += 1,
                Some(current) if current != &value => {
                    before.insert(key.clone(), current.clone());
                    values.insert(key, value);
                }
                _ => {}
            }
        }
        Some(PreferencePlan {
            values,
            before: Some(before),
            skipped,
        })
    }
}

#[derive(uniffi::Object)]
pub struct PreferencePlan {
    values: Fields,
    before: Option<Fields>,
    skipped: u32,
}

#[uniffi::export]
impl PreferencePlan {
    pub fn skipped(&self) -> u32 {
        self.skipped
    }

    pub fn rows(&self, locale: &str) -> Vec<PreferenceRow> {
        let words = Words::new(locale);
        self.values
            .iter()
            .map(|(key, value)| {
                let label = match key.as_str() {
                    "appearance" => words.t("settings.appearance"),
                    "textSize" => words.t("settings.pageZoom"),
                    "previewGmail" => "Gmail previews".into(),
                    "previewGithub" => "GitHub previews".into(),
                    "showFullUrl" => "Show full URL".into(),
                    "density" => "Density".into(),
                    "openSearchOnLaunch" => words.t("settings.searchOnLaunch"),
                    _ => words.t(&format!("settings.{key}")),
                };
                let display = |v: &Value| match (key.as_str(), v) {
                    (_, Value::Bool(true)) => words.t("preferences.on"),
                    (_, Value::Bool(false)) => words.t("pin.off"),
                    ("searchEngine", _) => {
                        engine(v).unwrap_or_else(|| words.t("settings.customEngine"))
                    }
                    ("appearance", Value::String(mode)) => {
                        words.t(&format!("settings.theme.{mode}"))
                    }
                    ("textSize", _) => words.with("format.percent", &[("value", v.to_string())]),
                    (_, Value::String(s)) => s.clone(),
                    _ => String::new(), // Desktop formats menu bindings for the local keyboard.
                };
                PreferenceRow {
                    key: key.clone(),
                    label,
                    before: self
                        .before
                        .as_ref()
                        .and_then(|old| old.get(key))
                        .map(display),
                    value: display(value),
                }
            })
            .collect()
    }

    pub fn export_file(&self, keys: Vec<String>) -> Option<Vec<u8>> {
        if self.before.is_some() {
            return None;
        }
        let values = self.selected(&keys)?;
        serde_json::to_vec_pretty(&json!({
            "format": FORMAT, "version": VERSION, "preferences": values,
        }))
        .ok()
    }
}

impl PreferencePlan {
    pub fn is_import(&self) -> bool {
        self.before.is_some()
    }

    pub fn value(&self, key: &str) -> Option<&Value> {
        self.values.get(key)
    }

    fn selected(&self, keys: &[String]) -> Option<Fields> {
        if keys.is_empty() || keys.len() > self.values.len() {
            return None;
        }
        keys.iter()
            .map(|k| Some((k.clone(), self.values.get(k)?.clone())))
            .collect()
    }

    /// Recheck only the choices being overwritten. Other edits since the preview survive.
    pub fn patch(&self, current: &Snapshot, keys: &[String]) -> Option<Fields> {
        let before = self.before.as_ref()?;
        let patch = self.selected(keys)?;
        patch
            .keys()
            .all(|key| before.get(key) == current.0.get(key))
            .then_some(patch)
    }

    pub(crate) fn apply_mobile(
        &self,
        prefs: &mut BrowserPreferences,
        keys: &[String],
    ) -> Option<()> {
        let patch = self.patch(&Snapshot::mobile(prefs), keys)?;
        let mut next = prefs.clone();
        for (key, value) in patch {
            match key.as_str() {
                "appearance" => next.theme = serde_json::from_value(value).ok()?,
                "textSize" => next.text_size = value.as_i64()?,
                "searchEngine" => next.search_engine_id = value.as_str()?.into(),
                "searchSuggestions" => next.search_suggestions = value.as_bool()?,
                "skipAmp" => next.skip_amp = value.as_bool()?,
                "openSearchOnLaunch" => next.open_search_on_launch = value.as_bool()?,
                "blockContent" => next.block_content = value.as_bool()?,
                _ => return None,
            }
        }
        *prefs = next;
        Some(())
    }
}

#[cfg(test)]
mod tests;
