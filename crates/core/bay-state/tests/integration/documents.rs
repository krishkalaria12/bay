//! Saved documents, read and written back by this crate. The fixtures are documents an earlier Bay saved: `seed` is the
//! benchmark's 200-tab session, `rich` holds every optional field, nulls beside missing fields, and fields no build
//! knows yet.

use std::path::PathBuf;

use crate::support;
use bay_state::model::SpaceTheme;
use bay_state::{DataDir, DocumentError, Downloads, JsNumber, SaveError, Session};
use serde_json::{Value, json};

fn fixtures(name: &str) -> DataDir {
    DataDir::new(
        PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo manifest directory"))
            .join("tests/fixtures")
            .join(name),
    )
}

fn written(dir: &DataDir, name: &str) -> Value {
    serde_json::from_str(&dir.read(name).unwrap().unwrap()).unwrap()
}

fn rich() -> Session {
    Session::load(&fixtures("rich"), support::NOW)
        .unwrap()
        .unwrap()
}

#[test]
fn the_apps_sessions_come_back_as_they_were_written() {
    for name in ["seed", "rich"] {
        let dir = fixtures(name);
        let session = Session::load(&dir, support::NOW).unwrap().unwrap();
        let again: Value = serde_json::from_str(&session.to_json().unwrap()).unwrap();
        assert_eq!(again, written(&dir, "session.json"), "{name}/session.json");
    }
}

#[test]
fn the_apps_downloads_come_back_as_they_were_written() {
    for name in ["seed", "rich"] {
        let dir = fixtures(name);
        let downloads = Downloads::load(&dir).unwrap().unwrap();
        assert_eq!(
            serde_json::to_value(&downloads).unwrap(),
            written(&dir, "downloads.json"),
            "{name}/downloads.json"
        );
    }
}

#[test]
fn fields_this_build_doesnt_know_are_kept() {
    let session = rich();
    assert_eq!(
        session.spaces["work"].extra["futureField"],
        json!({ "kept": [1, 2] })
    );
    let tab = session.tabs.iter().find(|tab| tab.id == "e").unwrap();
    assert_eq!(tab.extra["futureField"], "kept");
    assert_eq!(
        session.settings["futureSetting"],
        json!([1, { "nested": true }])
    );
}

#[test]
fn a_null_stays_null_and_a_missing_field_stays_missing() {
    let session = rich();
    let theme = SpaceTheme {
        colors: vec!["#3A6073".into(), "#733A43".into()],
        intensity: JsNumber(0.5),
        grain: JsNumber(0.3),
        extra: Default::default(),
    };
    assert_eq!(session.spaces["default"].theme, Some(Some(theme)));
    assert_eq!(session.spaces["work"].theme, Some(None));
    assert_eq!(session.spaces["shared"].theme, None);
    assert_eq!(session.spaces["work"].clean_up_after_hours, Some(None));

    let spaces = serde_json::to_value(&session.spaces).unwrap();
    assert_eq!(spaces["work"]["theme"], Value::Null);
    assert!(spaces["shared"].get("theme").is_none());
    assert!(spaces["shared"].get("cleanUpAfterHours").is_none());
}

#[test]
fn a_host_root_is_used_verbatim_and_missing_roots_dont_choose_a_folder() {
    let root = PathBuf::from("existing profile/BayDocuments");
    let dir = DataDir::from_host(Some(root.clone()), None).unwrap();
    assert_eq!(dir.path("session.json").unwrap(), root.join("session.json"));
    assert_eq!(DataDir::from_host(None, None), None);
    assert_eq!(DataDir::from_host(Some(PathBuf::new()), None), None);
    assert_eq!(DataDir::from_host(None, Some(PathBuf::new())), None);
}

#[test]
fn host_documents_and_scratch_overrides_keep_the_existing_formats_and_locations() {
    for fixture in ["seed", "rich"] {
        for isolated in [false, true] {
            let scratch = tempfile::tempdir().unwrap();
            let host = scratch.path().join("existing profile/BayDocuments");
            let override_root = scratch.path().join("isolated documents");
            let selected = if isolated { &override_root } else { &host };
            let unselected = if isolated { &host } else { &override_root };
            let source = fixtures(fixture);
            let documents = ["session.json", "downloads.json"];
            std::fs::create_dir_all(&host).unwrap();
            std::fs::create_dir_all(&override_root).unwrap();
            for name in documents {
                std::fs::copy(source.path(name).unwrap(), selected.join(name)).unwrap();
                std::fs::write(unselected.join(name), "leave this document alone").unwrap();
            }
            let dir =
                DataDir::from_host(Some(host.clone()), isolated.then(|| override_root.clone()))
                    .unwrap();
            assert_eq!(dir.root(), selected);
            let mut session = Session::load(&dir, support::NOW).unwrap().unwrap();
            let mut downloads = Downloads::load(&dir).unwrap().unwrap();
            assert_eq!(
                session,
                Session::load(&source, support::NOW).unwrap().unwrap()
            );
            assert_eq!(downloads, Downloads::load(&source).unwrap().unwrap());

            // Replace the existing documents twice, checking the same atomic-write path as subsequent saves.
            for revision in [1, 2] {
                session
                    .settings
                    .insert("hostPathRevision".into(), json!(revision));
                downloads
                    .extra
                    .insert("hostPathRevision".into(), json!(revision));
                session.save(&dir).unwrap();
                downloads.save(&dir).unwrap();
                let mut expected_session = written(&source, "session.json");
                expected_session["settings"]["hostPathRevision"] = json!(revision);
                let mut expected_downloads = written(&source, "downloads.json");
                expected_downloads["hostPathRevision"] = json!(revision);
                assert_eq!(written(&dir, "session.json"), expected_session);
                assert_eq!(written(&dir, "downloads.json"), expected_downloads);
                assert_eq!(
                    Session::load(&dir, support::NOW).unwrap(),
                    Some(session.clone())
                );
                assert_eq!(Downloads::load(&dir).unwrap(), Some(downloads.clone()));
            }
            for name in documents {
                assert_eq!(
                    std::fs::read_to_string(unselected.join(name)).unwrap(),
                    "leave this document alone",
                );
            }
            let mut saved: Vec<_> = std::fs::read_dir(selected)
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            saved.sort();
            assert_eq!(saved, ["downloads.json", "session.json"]);
        }
    }
}

#[test]
fn a_session_from_before_spaces_reads_as_spaces() {
    let scratch = tempfile::tempdir().unwrap();
    let dir = DataDir::new(scratch.path());
    dir.write(
        "session.json",
        r#"{"version":2,"profiles":{"default":{"id":"default","name":"Personal","color":"plum","icon":null,"createdAt":0}},"profileOrder":["default"]}"#,
    )
    .unwrap();
    let session = Session::load(&dir, support::NOW).unwrap().unwrap();
    assert_eq!(session.space_order, ["default"]);
    assert_eq!(session.spaces["default"].name, "Personal");
    assert!(session.extra.get("profiles").is_none());
}

#[test]
fn a_broken_document_is_an_error_not_an_empty_session() {
    let scratch = tempfile::tempdir().unwrap();
    let dir = DataDir::new(scratch.path());
    dir.write("session.json", "{ half a document").unwrap();
    assert!(matches!(
        Session::load(&dir, support::NOW),
        Err(DocumentError::Unreadable { .. })
    ));
}

#[test]
fn only_plain_names_are_documents() {
    let dir = DataDir::new("/tmp/bay-state-names");
    for name in ["", ".", "..", "../session.json", "a/b.json"] {
        assert!(
            matches!(dir.path(name), Err(DocumentError::BadName(_))),
            "{name:?}"
        );
    }
    assert!(dir.path("session.json").is_ok());
}

#[test]
fn a_change_is_never_saved_over_a_document_that_cant_be_read() {
    let scratch = tempfile::tempdir().unwrap();
    let dir = DataDir::new(scratch.path().to_owned());
    let path = scratch.path().join("live.json");
    let add = |doc: Option<&str>| {
        let mut map: serde_json::Map<String, Value> =
            doc.map_or_else(Default::default, |doc| serde_json::from_str(doc).unwrap());
        map.insert("new".into(), json!(true));
        Value::Object(map).to_string()
    };
    for damaged in ["", "{\"folders\": [1, 2", "[]"] {
        std::fs::write(&path, damaged).unwrap();
        assert!(dir.read_object("live.json").is_err());
        let refused = dir.change_object("live.json", add).unwrap_err();
        assert!(matches!(refused, SaveError::Refused(_)), "{damaged:?}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), damaged);
    }
    std::fs::write(&path, r#"{"folders": [1, 2]}"#).unwrap();
    dir.change_object("live.json", add).unwrap();
    assert_eq!(
        written(&dir, "live.json"),
        json!({ "folders": [1, 2], "new": true })
    );
    std::fs::remove_file(&path).unwrap();
    assert!(dir.read_object("live.json").unwrap().is_none());
    dir.change_object("live.json", add).unwrap();
    assert_eq!(written(&dir, "live.json"), json!({ "new": true }));
}

#[cfg(unix)]
#[test]
fn a_change_waits_out_a_document_that_cant_be_opened_or_written() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = tempfile::tempdir().unwrap();
    let dir = DataDir::new(scratch.path().to_owned());
    let path = scratch.path().join("live.json");
    std::fs::write(&path, r#"{"folders": [1, 2]}"#).unwrap();
    let allow = |path: &std::path::Path, mode| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap()
    };
    let change = || dir.change_object("live.json", |_| "{}".to_owned());

    allow(&path, 0o000);
    assert!(matches!(change(), Err(SaveError::Refused(_))));
    allow(&path, 0o600);
    allow(scratch.path(), 0o500);
    assert!(matches!(change(), Err(SaveError::Failed(_))));
    allow(scratch.path(), 0o700);
    assert_eq!(written(&dir, "live.json"), json!({ "folders": [1, 2] }));
}
