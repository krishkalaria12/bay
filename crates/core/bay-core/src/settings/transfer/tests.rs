use super::*;
use crate::store::{Action, ThemeChoice, handle::BrowserStore};

const V1: &[u8] = include_bytes!("../../../fixtures/preferences-v1.json");

fn keys(plan: &PreferencePlan) -> Vec<String> {
    plan.rows("en").into_iter().map(|row| row.key).collect()
}

#[test]
fn round_trip_only_selected_allowlisted_values() {
    let mut source = BrowserPreferences {
        theme: ThemeChoice::Dark,
        search_engine_id: "custom".into(),
        custom_search_url: Some("https://example.org/?token=secret&q=%s".into()),
        wallpaper_photo: Some("file:///Users/private/image.png".into()),
        blocking_paused_hosts: vec!["example.org".into()],
        lock_private_tabs: true,
        open_search_on_launch: true,
        ..Default::default()
    };
    source
        .hidden_elements
        .insert("example.org".into(), vec!["script".into()]);
    let export = Snapshot::mobile(&source).export();
    assert!(export.export_file(vec!["customSearchUrl".into()]).is_none());
    let file = export.export_file(keys(&export)).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&file).unwrap(),
        json!({
            "format": "bay.preferences", "version": 2, "preferences": {
                "appearance": "dark", "searchSuggestions": true, "textSize": 100,
                "openSearchOnLaunch": true, "skipAmp": true, "blockContent": true,
            }
        })
    );
    let mut target = BrowserPreferences::default();
    let import = Snapshot::mobile(&target).preview(&file).unwrap();
    assert_eq!(keys(&import), ["appearance", "openSearchOnLaunch"]);
    assert!(import.export_file(keys(&import)).is_none());
    import
        .apply_mobile(&mut target, &["appearance".into()])
        .unwrap();
    assert_eq!(
        target,
        BrowserPreferences {
            theme: ThemeChoice::Dark,
            ..Default::default()
        }
    );
    let file = export
        .export_file(vec!["openSearchOnLaunch".into()])
        .unwrap();
    let import = Snapshot::mobile(&target).preview(&file).unwrap();
    import.apply_mobile(&mut target, &keys(&import)).unwrap();
    assert!(target.open_search_on_launch);
    assert!(keys(&Snapshot::mobile(&target).preview(&file).unwrap()).is_empty());
}

#[test]
fn cancelling_v1_preview_is_inert_and_apply_is_one_saved_change() {
    let dir = tempfile::tempdir().unwrap();
    let open = || BrowserStore::open(dir.path().to_string_lossy().into(), "blank".into(), 1);
    let store = open();
    let before = store.preferences();
    let revision = store.revision();
    let preview = store.preference_preview(V1.to_vec()).unwrap();
    assert_eq!(preview.skipped(), 2);
    assert_eq!(preview.rows("en")[0].before.as_deref(), Some("Match phone"));
    assert_eq!(preview.rows("en")[0].value, "Dark");
    drop(preview);
    assert_eq!(store.preferences(), before);
    assert_eq!(store.revision(), revision);
    let preview = store.preference_preview(V1.to_vec()).unwrap();
    assert!(!store.apply_preferences(
        preview.clone(),
        vec!["appearance".into(), "cliControl".into()]
    ));
    assert_eq!(store.preferences(), before);
    assert!(store.apply_preferences(preview.clone(), keys(&preview)));
    assert_eq!(store.revision(), revision + 1);
    store.flush().unwrap();
    assert_eq!(
        open().preferences(),
        BrowserPreferences {
            theme: ThemeChoice::Dark,
            search_engine_id: "duckduckgo".into(),
            search_suggestions: false,
            block_content: false,
            text_size: 120,
            ..before
        }
    );
}

#[test]
fn stale_previews_cannot_overwrite_newer_changes() {
    let dir = tempfile::tempdir().unwrap();
    let store = BrowserStore::open(dir.path().to_string_lossy().into(), "blank".into(), 1);
    let preview = store.preference_preview(V1.to_vec()).unwrap();
    store.dispatch(Action::SearchEngine {
        id: "bing".into(),
        custom_url: None,
    });
    let before = store.preferences();
    assert!(!store.apply_preferences(preview.clone(), keys(&preview)));
    assert_eq!(store.preferences(), before);
    assert!(store.apply_preferences(preview, vec!["appearance".into()]));
    assert_eq!(store.preferences().search_engine_id, "bing");
}

#[test]
fn malformed_documents_do_not_even_produce_a_partial_plan() {
    let dir = tempfile::tempdir().unwrap();
    let store = BrowserStore::open(dir.path().to_string_lossy().into(), "blank".into(), 1);
    let before = store.preferences();
    for bad in [
        r#""searchEngine":"javascript:alert(1)""#,
        r#""textSize":81"#,
        r#""textSize":210"#,
        r#""searchSuggestions":"true""#,
        r#""blockContent":null"#,
        r#""appearance":"dark""#,
        r#""shortcut.newTab":["x","command","command"]"#,
        r#""shortcut.newTab":["/tmp/payload"]"#,
        r#""shortcut.newTab":["t","script"]"#,
        r#""density":"other""#,
    ] {
        let file = format!(
            r#"{{"format":"bay.preferences","version":2,"preferences":{{"appearance":"light",{bad}}}}}"#
        );
        assert!(
            store.preference_preview(file.into_bytes()).is_none(),
            "{bad}"
        );
    }
    for bad in [
        r#"{}"#,
        r#"["bay.preferences",2,{"appearance":"dark"}]"#,
        r#"{"format":"bay.preferences","version":2,"preferences":{"appearance":"dark"},"version":1}"#,
        r#"{"version":2,"format":"bay.space","preferences":{"appearance":"dark"}}"#,
        r#"{"version":3,"format":"bay.preferences","preferences":{"appearance":"dark"}}"#,
        r#"{"version":1,"format":"bay.preferences","preferences":{"theme":"dark","appearance":"light"}}"#,
        r#"{"version":2,"format":"bay.preferences","preferences":{}}"#,
    ] {
        assert!(store.preference_preview(bad.as_bytes().to_vec()).is_none());
    }
    let mut large = V1.to_vec();
    large.resize(MAX_BYTES + 1, b' ');
    assert!(store.preference_preview(large).is_none());
    assert_eq!(store.preferences(), before);
    assert_eq!(store.revision(), 0);
}
