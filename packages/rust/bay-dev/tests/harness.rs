//! A test script and the harness, through the data folder's two files.

use bay_dev::{ANSWER, Harness, REQUEST};
use bay_state::Browser;
use serde_json::{Value, json};

#[test]
fn engine_series_references_unique_existing_patches_and_platform_layers() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let series = std::fs::read_to_string(root.join("engine/patches/series")).unwrap();
    let mut patches = std::collections::HashSet::new();
    for (line, text) in series.lines().enumerate() {
        let text = text.split('#').next().unwrap().trim();
        if text.is_empty() {
            continue;
        }
        let fields: Vec<_> = text.split_whitespace().collect();
        assert_eq!(fields.len(), 3, "series:{}: {text}", line + 1);
        assert!(
            matches!(fields[0], "cef" | "chromium" | "layer"),
            "series:{}: {text}",
            line + 1
        );
        let platforms: Vec<_> = fields[1].split(',').collect();
        let unique: std::collections::HashSet<_> = platforms.iter().collect();
        assert_eq!(
            unique.len(),
            platforms.len(),
            "series:{}: duplicate platform",
            line + 1
        );
        assert!(
            platforms
                .iter()
                .all(|p| matches!(*p, "all" | "mac" | "win" | "linux" | "android")),
            "series:{}: {text}",
            line + 1
        );
        assert!(
            platforms.len() == 1 || !platforms.contains(&"all"),
            "series:{}: {text}",
            line + 1
        );
        if fields[0] == "layer" {
            let layer = root.join(fields[2]);
            assert!(
                layer.join("apply.sh").is_file() || layer.join("apply.py").is_file(),
                "series:{}: missing layer {text}",
                line + 1
            );
        } else {
            assert!(
                patches.insert(fields[2]),
                "series:{}: duplicate patch {text}",
                line + 1
            );
            assert!(
                root.join("engine/patches").join(fields[2]).is_file(),
                "series:{}: missing patch {text}",
                line + 1
            );
        }
    }
    assert!(!patches.is_empty());
}

#[test]
fn release_version_has_one_numeric_build_and_three_numeric_version_components() {
    let text = include_str!("../../../../scripts/gpui/version.env");
    let values: Vec<_> = text
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
        .map(|line| line.split_once('=').expect("version assignment"))
        .collect();
    for key in ["MARKETING_VERSION", "CURRENT_PROJECT_VERSION"] {
        let matches: Vec<_> = values.iter().filter(|(name, _)| *name == key).collect();
        assert_eq!(matches.len(), 1, "one assignment required for {key}");
        let components: Vec<_> = matches[0].1.split('.').collect();
        assert_eq!(
            components.len(),
            if key == "MARKETING_VERSION" { 3 } else { 1 },
            "{key}"
        );
        for component in components {
            assert!(
                component.bytes().all(|b| b.is_ascii_digit()) && !component.is_empty(),
                "{key}: {component}"
            );
            assert!(component.parse::<u64>().is_ok(), "{key}: {component}");
            if key == "MARKETING_VERSION" {
                assert!(
                    component == "0" || !component.starts_with('0'),
                    "{key}: leading zero in {component}"
                );
            }
        }
    }
}

fn ask(
    dir: &std::path::Path,
    harness: &mut Harness,
    b: &mut Browser,
    id: &str,
    command: Value,
) -> Value {
    std::fs::write(dir.join(REQUEST), format!("// {id}\n{command}")).unwrap();
    assert!(harness.waiting(), "a new request waits");
    assert!(harness.poll(b), "a new request is answered");
    assert!(!harness.waiting(), "and no longer waits once answered");
    assert!(!harness.poll(b), "and only once");
    serde_json::from_str(&std::fs::read_to_string(dir.join(ANSWER)).unwrap()).unwrap()
}

#[test]
fn a_script_drives_the_store_and_reads_it_back() {
    let scratch = tempfile::tempdir().unwrap();
    let dir = scratch.path();
    let mut b = Browser::new(bay_state::store::resolve_typed);
    let mut harness = Harness::new(dir);
    let window = ask(
        dir,
        &mut harness,
        &mut b,
        "1",
        json!({ "run": "createWindow", "args": { "url": "example.com" } }),
    );
    assert_eq!(window["id"], "1");
    let w = window["result"].as_str().unwrap().to_owned();
    let tab = ask(
        dir,
        &mut harness,
        &mut b,
        "2",
        json!({ "run": "newTab", "args": { "url": "rust-lang.org", "background": true } }),
    );
    let t = tab["result"].as_str().unwrap().to_owned();
    let windows =
        ask(dir, &mut harness, &mut b, "3", json!({ "get": "windows" }))["result"].clone();
    assert_eq!(windows[0]["id"], w);
    let urls: Vec<&str> = windows[0]["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["url"].as_str().unwrap())
        .collect();
    assert_eq!(
        urls,
        ["https://rust-lang.org", "https://example.com"],
        "new tabs go to the top by default"
    );
    ask(
        dir,
        &mut harness,
        &mut b,
        "4",
        json!({ "run": "activate", "args": { "id": t } }),
    );
    assert_eq!(
        ask(dir, &mut harness, &mut b, "5", json!({ "get": "windows" }))["result"][0]["shown"],
        json!(t)
    );
    let session =
        ask(dir, &mut harness, &mut b, "6", json!({ "get": "session" }))["result"].clone();
    assert_eq!(session["version"], 2);
    assert_eq!(session["tabs"].as_array().unwrap().len(), 2);
}

#[test]
fn bad_requests_get_errors_and_an_old_request_is_left_alone() {
    let scratch = tempfile::tempdir().unwrap();
    let dir = scratch.path();
    std::fs::write(dir.join(REQUEST), "// old\n{\"get\": \"windows\"}").unwrap();
    let mut b = Browser::new(bay_state::store::resolve_typed);
    let mut harness = Harness::new(dir);
    assert!(
        !harness.poll(&mut b),
        "a request from before the app started"
    );
    let answer = ask(dir, &mut harness, &mut b, "a", json!({ "run": "fly" }));
    assert_eq!(
        answer,
        json!({ "id": "a", "error": "no command called fly" })
    );
    std::fs::write(dir.join(REQUEST), "// b\nnot json").unwrap();
    harness.poll(&mut b);
    let answer: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join(ANSWER)).unwrap()).unwrap();
    assert!(
        answer["error"]
            .as_str()
            .unwrap()
            .starts_with("not a JSON command")
    );
    assert_eq!(
        ask(
            dir,
            &mut harness,
            &mut b,
            "c",
            json!({ "run": "closeTab", "args": {} })
        )["error"],
        "\"id\" is missing"
    );
}
