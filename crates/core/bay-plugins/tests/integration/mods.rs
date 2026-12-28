//! What a mod's folder may hold, and that nothing in one can become a plugin that runs.
use std::path::{Path, PathBuf};

use bay_plugins::{
    files,
    grants::{AccessDiff, Approval},
    manifest,
    styles::{StyleProperty, StyleValue},
};
use serde_json::{Value, json};

fn stripe() -> Value {
    json!({
        "manifestVersion": 2, "apiVersion": 1, "kind": "mod", "id": "focus-stripe", "name": "Focus Stripe",
        "version": "1.0.0", "capabilities": [],
        "contributes": {"styles": {"sidebar.tab": {"radius": 4}, "sidebar.tab.active": {"indicator": "stripe"}}}
    })
}

fn refusal(value: &Value) -> String {
    manifest::check(&value.to_string()).unwrap_err().0
}

fn package(folder: &Path, manifest: &Value) {
    std::fs::create_dir_all(folder).unwrap();
    std::fs::write(folder.join("manifest.json"), manifest.to_string()).unwrap();
}

fn repository(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join(path)
}

#[test]
fn a_mod_reads_as_typed_styles_and_writes_back_as_its_manifest_spells_them() {
    let m = manifest::check(&stripe().to_string()).unwrap();
    assert!(m.is_mod() && m.main.is_none() && m.legacy_runtime().is_err());
    let styles = m.contributes.styles.as_ref().unwrap();
    assert_eq!(
        styles.iter().collect::<Vec<_>>(),
        [
            (StyleProperty::SidebarTabRadius, StyleValue::Whole(4)),
            (
                StyleProperty::SidebarTabActiveIndicator,
                StyleValue::Word("stripe")
            ),
        ]
    );
    assert_eq!(styles.get(StyleProperty::SidebarTabUnloadedTone), None);
    let written = serde_json::to_value(&m).unwrap();
    assert_eq!(written["kind"], "mod");
    assert_eq!(
        written["contributes"]["styles"],
        stripe()["contributes"]["styles"]
    );
    assert!(written.get("main").is_none());
}

#[test]
fn a_property_out_of_bounds_says_what_it_takes() {
    for (target, name, value, message) in [
        (
            "sidebar.tab",
            "radius",
            json!(13),
            "sidebar.tab.radius must be a whole number from 0 to 12",
        ),
        (
            "sidebar.tab",
            "radius",
            json!(-1),
            "sidebar.tab.radius must be a whole number from 0 to 12",
        ),
        (
            "sidebar.tab",
            "radius",
            json!(4.5),
            "sidebar.tab.radius must be a whole number from 0 to 12",
        ),
        (
            "sidebar.tab",
            "radius",
            json!("4"),
            "sidebar.tab.radius must be a whole number from 0 to 12",
        ),
        (
            "sidebar.tab.active",
            "indicator",
            json!("glow"),
            "sidebar.tab.active.indicator must be “stripe” or “default”",
        ),
        (
            "sidebar.tab.unloaded",
            "tone",
            json!(true),
            "sidebar.tab.unloaded.tone must be “muted” or “default”",
        ),
        (
            "sidebar.essential",
            "iconSize",
            Value::Null,
            "sidebar.essential.iconSize must be “large” or “default”",
        ),
        (
            "sidebar.tab",
            "color",
            json!("red"),
            "sidebar.tab has an unknown property “color”",
        ),
        (
            "body > .tab",
            "radius",
            json!(1),
            "contributes.styles has an unknown control “body > .tab”",
        ),
    ] {
        let mut m = stripe();
        m["contributes"]["styles"] = json!({target: {name: value}});
        assert_eq!(refusal(&m), message);
    }
}

#[test]
fn anything_a_mod_cannot_have_is_refused() {
    let with = |change: &dyn Fn(&mut Value)| {
        let mut m = stripe();
        change(&mut m);
        refusal(&m)
    };
    for (change, expected) in [
        (
            &(|m: &mut Value| m["main"] = json!("main.js")) as &dyn Fn(&mut Value),
            "“main”",
        ),
        (
            &|m| m["permissions"] = json!({"tabs": true}),
            "“permissions”",
        ),
        (&|m| m["settings"] = json!([]), "“settings”"),
        (
            &|m| m["capabilities"] = json!([{"kind": "tabs.read", "scope": {"type": "all"}}]),
            "empty list",
        ),
        (
            &|m| {
                m.as_object_mut().unwrap().remove("capabilities");
            },
            "empty list",
        ),
        (
            &|m| m["contributes"]["commands"] = json!([]),
            "“commands” needs a plugin",
        ),
        (
            &|m| m["contributes"]["styles"] = json!({}),
            "at least one control",
        ),
        (
            &|m| m["contributes"]["styles"] = json!({"sidebar.tab": {}}),
            "at least one property",
        ),
        (
            &|m| m["contributes"]["styles"] = json!([]),
            "at least one control",
        ),
        (
            &|m| {
                m.as_object_mut().unwrap().remove("contributes");
            },
            "no contributes",
        ),
        (&|m| m["manifestVersion"] = json!(1), "manifestVersion 2"),
        (&|m| m["manifestVersion"] = json!(3), "update Bay"),
        (&|m| m["apiVersion"] = json!(2), "Update Bay"),
        (&|m| m["kind"] = json!("plugin"), "kind should be “mod”"),
        (&|m| m["kind"] = Value::Null, "kind should be “mod”"),
        (&|m| m["id"] = json!("../up"), "The id"),
    ] {
        let error = with(change);
        assert!(error.contains(expected), "{error} lacks {expected}");
    }
    // A plugin can't slip styles past the review a mod gets.
    let plugin = json!({"manifestVersion":2,"apiVersion":1,"id":"hello","name":"Hello","version":"1",
        "contributes":{"styles":{"sidebar.tab":{"radius":4}}}});
    assert!(refusal(&plugin).contains("styles"));
}

#[test]
fn a_name_written_twice_is_refused_wherever_it_is() {
    let text = stripe().to_string();
    for (from, to, name) in [
        ("\"radius\":4", "\"radius\":4,\"radius\":12", "radius"),
        (
            "\"sidebar.tab\":{",
            "\"sidebar.tab\":{\"radius\":1},\"sidebar.tab\":{",
            "sidebar.tab",
        ),
        ("\"name\":", "\"name\":\"Other\",\"name\":", "name"),
        ("\"radius\":4", "\"radius\":4,\"\\u0072adius\":12", "radius"),
    ] {
        let twice = text.replacen(from, to, 1);
        assert_ne!(twice, text);
        let error = manifest::check(&twice).unwrap_err().0;
        assert!(
            error.contains(&format!("“{name}” is there twice")),
            "{error}"
        );
    }
}

#[test]
fn a_mod_folder_holds_only_its_manifest() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("focus-stripe");
    package(&folder, &stripe());
    std::fs::write(folder.join(".DS_Store"), "").unwrap();
    let checked = files::check_package(&folder).unwrap();
    assert!(checked.manifest.is_mod());
    assert_eq!(files::manifests(root.path()).0.len(), 1);
    assert!(
        files::checked_entry(&folder, 1024)
            .unwrap_err()
            .0
            .contains("no script")
    );

    for extra in ["main.js", "theme.css", "images/icon.png"] {
        let path = folder.join(extra);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "").unwrap();
        assert!(files::check_package(&folder).unwrap_err().0.contains(extra));
        let (plugins, problems) = files::manifests(root.path());
        assert!(plugins.is_empty() && problems[0].1.contains(extra));
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn each_property_is_reviewed_and_a_new_one_is_reviewed_again() {
    let root = tempfile::tempdir().unwrap();
    let approve = |manifest: &Value| {
        package(root.path(), manifest);
        Approval::new(
            &files::check_package(root.path()).unwrap(),
            "/source".into(),
        )
    };
    let before = approve(&stripe());
    assert!(before.is_mod() && before.validate("focus-stripe"));
    assert_eq!(
        before.access.iter().collect::<Vec<_>>(),
        [
            "style.sidebar.tab.active.indicator",
            "style.sidebar.tab.radius"
        ]
    );
    let mut wider = stripe();
    wider["contributes"]["styles"]["sidebar.essential"] = json!({"iconSize": "large"});
    let diff = AccessDiff::between(Some(&before), &approve(&wider));
    assert!(diff.requires_review());
    assert_eq!(
        diff.added.iter().collect::<Vec<_>>(),
        ["style.sidebar.essential.iconSize"]
    );
}

#[test]
fn the_mods_bay_comes_with_check_out_and_the_invalid_one_does_not() {
    for folder in [
        "active-stripe",
        "ghost-tabs",
        "big-essentials",
        "square-tabs",
    ] {
        let package = files::check_package(&repository("docs/plugins/mods").join(folder)).unwrap();
        assert!(package.manifest.is_mod() && package.manifest.id == folder);
    }
    let fixtures = repository("packages/plugin-sdk/mod-fixtures");
    assert!(files::check_package(&fixtures.join("soft-focus")).is_ok());
    assert_eq!(
        files::check_package(&fixtures.join("invalid-mod"))
            .unwrap_err()
            .0,
        "sidebar.tab.radius must be a whole number from 0 to 12"
    );
}
