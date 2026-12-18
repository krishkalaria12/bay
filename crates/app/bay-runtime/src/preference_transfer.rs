//! Translate desktop settings to the portable schema and merge chosen bindings
//! into the current menu overrides without replacing unrelated commands.
use crate::shortcuts::{MenuShortcut, Overrides, effective, format_shortcut};
use bay_core::settings::transfer::{PreferencePlan, PreferenceRow, SHORTCUTS, Snapshot};
use bay_state::store::Settings;
use serde_json::{Map, Value, json};

pub fn snapshot(settings: &Settings, menu: &[MenuShortcut], blocker: Option<bool>) -> Snapshot {
    let mut current = Snapshot::default();
    for key in [
        "density",
        "searchSuggestions",
        "previewGmail",
        "previewGithub",
        "showFullUrl",
    ] {
        if let Some(value) = settings.value(key) {
            current.put(key, value.clone());
        }
    }
    // An extension may own the effective engine. Don't expose or change a
    // dormant default that the person cannot currently use.
    if !settings.search_engine().id.starts_with("extension:")
        && let Some(value) = settings.value("searchEngine")
    {
        current.put("searchEngine", value.clone());
    }
    current.put(
        "appearance",
        match settings.str("appearance") {
            Some("auto") => json!("system"),
            other => json!(other),
        },
    );
    if let Some(on) = blocker {
        current.put("blockContent", json!(on));
    }
    let overrides = settings.value("shortcuts").and_then(Value::as_object);
    for item in menu
        .iter()
        .filter(|item| item.remappable && SHORTCUTS.contains(&item.id.as_str()))
    {
        let value = overrides
            .and_then(|o| o.get(&item.id))
            .cloned()
            .unwrap_or_else(|| json!([]));
        current.put(&format!("shortcut.{}", item.id), value);
    }
    current
}

fn binding(item: &MenuShortcut, value: &Value) -> String {
    let mut overrides = Overrides::new();
    let keys = serde_json::from_value::<Vec<String>>(value.clone()).unwrap_or_default();
    if !keys.is_empty() {
        overrides.insert(item.id.clone(), keys);
    }
    let label = format_shortcut(&effective(item, &overrides));
    if label.is_empty() {
        "None".into()
    } else if overrides.is_empty() {
        format!("Default ({label})")
    } else {
        label
    }
}

pub fn rows(
    plan: &PreferencePlan,
    settings: &Settings,
    menu: &[MenuShortcut],
) -> Vec<PreferenceRow> {
    let mut rows = plan.rows("en");
    for row in &mut rows {
        if row.key == "appearance" {
            if plan.value("appearance") == Some(&json!("system")) {
                row.value = "Automatic".into();
            }
            if row.before.is_some() && settings.str("appearance") == Some("auto") {
                row.before = Some("Automatic".into());
            }
        }
        if let Some(id) = row.key.strip_prefix("shortcut.")
            && let Some(item) = menu.iter().find(|item| item.id == id)
            && let Some(value) = plan.value(&row.key)
        {
            row.label = format!("Shortcut for {}", item.title);
            row.value = binding(item, value);
            if row.before.is_some() {
                let current = settings.value("shortcuts").and_then(|v| v.get(id));
                row.before = Some(binding(item, current.unwrap_or(&Value::Null)));
            }
        }
    }
    rows
}

pub struct Patch {
    pub settings: Map<String, Value>,
    pub blocker: Option<bool>,
}

pub fn patch(
    plan: &PreferencePlan,
    keys: &[String],
    settings: &Settings,
    menu: &[MenuShortcut],
    blocker: Option<bool>,
) -> Option<Patch> {
    let fields = plan.patch(&snapshot(settings, menu, blocker), keys)?;
    let mut patch = Patch {
        settings: Map::new(),
        blocker: None,
    };
    let mut shortcuts = None;
    for (key, value) in fields {
        if let Some(id) = key.strip_prefix("shortcut.") {
            let overrides = shortcuts.get_or_insert_with(|| {
                settings
                    .value("shortcuts")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default()
            });
            if value.as_array()?.is_empty() {
                overrides.shift_remove(id);
            } else {
                overrides.insert(id.into(), value);
            }
        } else if key == "blockContent" {
            patch.blocker = Some(value.as_bool()?);
        } else if key == "appearance" && value == "system" {
            patch.settings.insert(key, json!("auto"));
        } else {
            patch.settings.insert(key, value);
        }
    }
    if let Some(overrides) = shortcuts {
        patch
            .settings
            .insert("shortcuts".into(), Value::Object(overrides));
    }
    Some(patch)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu() -> Vec<MenuShortcut> {
        vec![MenuShortcut {
            id: "newTab".into(),
            title: "New Tab".into(),
            path: vec![],
            default_key: "t".into(),
            default_modifiers: vec!["command".into()],
            remappable: true,
        }]
    }

    #[test]
    fn desktop_uses_the_same_v1_fixture_and_skips_unavailable_features() {
        let file = include_bytes!("../../../core/bay-core/fixtures/preferences-v1.json");
        let menu = menu();
        let mut settings = Settings::default();
        settings.set("shortcuts", json!({"extension|private":["k", "control"]}));
        let plan = snapshot(&settings, &menu, Some(true))
            .preview(file)
            .unwrap();
        assert_eq!(plan.skipped(), 2);
        let rows = rows(&plan, &settings, &menu);
        let shortcut = rows.iter().find(|r| r.key == "shortcut.newTab").unwrap();
        assert!(shortcut.before.as_ref().unwrap().starts_with("Default"));
        assert!(shortcut.value.contains('Y'));
        let keys: Vec<_> = rows.into_iter().map(|r| r.key).collect();
        let edit = patch(&plan, &keys, &settings, &menu, Some(true)).unwrap();
        assert_eq!(edit.blocker, Some(false));
        assert_eq!(
            edit.settings["shortcuts"],
            json!({"extension|private":["k", "control"], "newTab":["y","command"]})
        );
        assert_eq!(edit.settings["searchEngine"], "duckduckgo");
        assert_eq!(
            snapshot(&settings, &[], None)
                .preview(file)
                .unwrap()
                .skipped(),
            4
        );
        assert!(patch(&plan, &keys, &settings, &[], None).is_none());
    }

    #[test]
    fn extension_controlled_search_cannot_be_overwritten() {
        let mut settings = Settings::default();
        settings.set(
            "extensionSearchEngines",
            json!([{
                "extensionId":"other", "url":"https://example.org/?q=%s", "isDefault":true
            }]),
        );
        let file = include_bytes!("../../../core/bay-core/fixtures/preferences-v1.json");
        let plan = snapshot(&settings, &[], None).preview(file).unwrap();
        assert!(plan.value("searchEngine").is_none());
        assert!(
            snapshot(&settings, &[], None)
                .export()
                .value("searchEngine")
                .is_none()
        );
    }

    #[test]
    fn desktop_round_trip_filters_custom_engines_and_non_browser_shortcuts() {
        let mut settings = Settings::default();
        settings.set("shortcuts", json!({"newTab":["x","command"], "openBookmark|secret":["l"], "reload":["/tmp/script"]}));
        settings.set("searchEngine", "custom");
        settings.set("customSearchUrl", "https://secret.invalid/?q=%s");
        settings.set("cliControl", true);
        let menu = menu();
        let export = snapshot(&settings, &menu, Some(true)).export();
        let keys: Vec<_> = export.rows("en").into_iter().map(|r| r.key).collect();
        let bytes = export.export_file(keys).unwrap();
        let text = std::str::from_utf8(&bytes).unwrap();
        for forbidden in ["secret", "custom", "searchEngine", "cliControl", "/tmp"] {
            assert!(!text.contains(forbidden));
        }
        let mut target = Settings::default();
        target.set("appearance", "dark");
        let preview = snapshot(&target, &menu, Some(false))
            .preview(&bytes)
            .unwrap();
        let keys: Vec<_> = preview.rows("en").into_iter().map(|r| r.key).collect();
        let edit = patch(&preview, &keys, &target, &menu, Some(false)).unwrap();
        assert_eq!(edit.settings["appearance"], "auto");
        assert_eq!(
            edit.settings["shortcuts"],
            json!({"newTab":["x","command"]})
        );
        assert_eq!(edit.blocker, Some(true));
        target.0.extend(edit.settings);
        assert!(
            snapshot(&target, &menu, edit.blocker)
                .preview(&bytes)
                .unwrap()
                .rows("en")
                .is_empty()
        );
    }
}
