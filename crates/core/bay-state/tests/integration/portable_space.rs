//! Cross-host tests use the real desktop store and the same mobile API as Swift and Kotlin.
use bay_core::store::handle::BrowserStore;
use bay_state::{
    Browser,
    store::{DEFAULT_SPACE_ID, TabPlacement, resolve_typed},
};
use serde_json::{Value, json};

/// The tests' clock, in milliseconds since 1970.
fn now() -> f64 {
    1_764_000_000_000.0
}

fn nested() -> Value {
    json!({
        "format":"bay-space","version":1,"name":"Research","color":"plum","icon":"🔭",
        "theme":{"colors":["#424242","#525252"],"intensity":0.7,"grain":0.3,"future":42},
        "folders":[{"name":"A"},{"name":"B","parent":0,"collapsed":true,"icon":"⭐"}],
        "pages":[
            {"url":"https://a.example.org/","pin":"essential","title":"Portal"},
            {"url":"https://b.example.org/","pin":"row","title":"Book","folder":1},
            {"url":"https://example.org/search?q=rare","title":"Query","folder":0},
            {"url":"https://example.org/draft","title":"Writing","unknown":"extension"}
        ],
        "groups":[{"name":"Sources","pages":[2,3],"color":"orange","pinned":true,"collapsed":true}],
        "layouts":[{"kind":"split","orientation":"horizontal","sizes":[0.4,0.6],"pages":[2,3],"focus":1}],
        "other":{"profileId":"private profile","history":["secret history"]}
    })
}

#[test]
fn desktop_mobile_restart_desktop_preserves_nested_content_and_remaps_ids() {
    let mut desktop = Browser::new(resolve_typed, now);
    let doc = nested().to_string();
    let before = desktop.to_session();
    let p = desktop.import_space_preview(&doc).unwrap();
    assert_eq!(before, desktop.to_session());
    assert_eq!(
        (p.pins, p.tabs, p.groups, p.folders, p.layouts),
        (2, 2, 1, 2, 1)
    );
    assert_eq!(p.review.len(), 2);
    assert!(!p.document.contains("secret history"));
    let id = desktop.import_space(&p.document, &p.name).unwrap();
    assert!(desktop.spaces[&id].profile_id.is_none());
    assert!(desktop.tabs.values().all(|t| t.navigation.is_none()));
    let exported = desktop.export_space_preview(&id).unwrap();
    let home = tempfile::tempdir().unwrap();
    let open = || BrowserStore::open(home.path().display().to_string(), "blank".into(), 0);
    let phone = open();
    let rev = phone.revision();
    let preview = phone
        .preview_space_import(exported.document.clone())
        .unwrap();
    assert_eq!(phone.revision(), rev);
    assert!(phone.import_space(preview.document.clone(), preview.name.clone(), 10));
    assert_eq!(phone.revision(), rev + 1);
    assert!(!phone.import_space(preview.document, preview.name, 20));
    assert_eq!(phone.revision(), rev + 1);
    assert_eq!(phone.active_space_id(), "personal");
    phone.flush().unwrap();
    drop(phone);
    let reopened = open();
    let space = reopened
        .spaces()
        .into_iter()
        .find(|s| s.name == "Research")
        .unwrap();
    assert_ne!(id, space.id);
    let back = reopened.preview_space_export(space.id).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&back.document).unwrap(),
        serde_json::from_str::<Value>(&exported.document).unwrap()
    );
    let preview = desktop.import_space_preview(&back.document).unwrap();
    assert_eq!(preview.name, "Research (2)");
    let copy = desktop
        .import_space(&preview.document, &preview.name)
        .unwrap();
    assert_ne!(copy, id);
    let rows = desktop.space_tab_ids(&copy);
    let folder = &desktop.pinned_folders[desktop.tabs[&rows[1]].folder_id.as_ref().unwrap()];
    assert_eq!(
        desktop.pinned_folders[folder.parent_id.as_ref().unwrap()].space_id,
        copy
    );
    assert_eq!(
        desktop
            .groups
            .values()
            .find(|g| g.space_id == copy)
            .unwrap()
            .tab_ids,
        rows[2..]
    );
    assert_eq!(desktop.split_of(&rows[2]).unwrap().tab_ids, rows[2..]);
}

#[test]
fn empty_folders_keep_their_place_before_a_row_after_a_phone_restart() {
    let mut desktop = Browser::new(resolve_typed, now);
    let window = desktop.create_window(Default::default());
    let source = json!({
        "format":"bay-space","version":1,"name":"Reading","color":"blue",
        "folders":[],"groups":[],"pages":[
            {"url":"https://example.org/target","pin":"row"},
            {"url":"https://example.org/last","pin":"row"},
            {"url":"https://example.org/new"}
        ]
    });
    let space = desktop
        .import_space(&source.to_string(), "Reading")
        .unwrap();
    let target = desktop.space_tab_ids(&space)[0].clone();
    let empty = desktop
        .new_pinned_folder(&window, &[], "Empty", None, Some(&space), None)
        .unwrap();
    desktop.move_pinned_folder(&empty, Some(&target), None);
    let leading = desktop
        .new_pinned_folder(&window, &[], "Leading", None, Some(&space), Some(&empty))
        .unwrap();
    let doc = desktop.export_space_preview(&space).unwrap().document;
    assert!(!doc.contains(&target) && !doc.contains(&empty) && !doc.contains(&leading));

    let home = tempfile::tempdir().unwrap();
    let open = || BrowserStore::open(home.path().display().to_string(), "blank".into(), 0);
    let phone = open();
    assert!(phone.import_space(doc, "Reading".into(), 10));
    phone.flush().unwrap();
    drop(phone);
    let phone = open();
    let returned = phone
        .preview_space_export(phone.spaces()[1].id.clone())
        .unwrap();
    let copy = desktop
        .import_space(&returned.document, "Reading (2)")
        .unwrap();
    let rows = desktop.space_tab_ids(&copy);
    let leading = desktop
        .pinned_folders
        .values()
        .find(|f| f.space_id == copy && f.name == "Leading")
        .unwrap()
        .id
        .clone();
    assert_eq!(
        desktop.folder_insertion_before_id(&leading, &[]),
        Some(rows[0].clone())
    );
    desktop.place_tabs(
        &rows[2..],
        TabPlacement {
            row: Some(true),
            folder_id: Some(leading),
            ..Default::default()
        },
    );
    assert_eq!(
        desktop.space_tab_ids(&copy),
        [rows[2].clone(), rows[0].clone(), rows[1].clone()]
    );
}

#[test]
fn unsupported_layouts_flatten_without_losing_tabs() {
    let mut doc = nested();
    doc["layouts"] = json!([
        {"kind":"future","opaque":true},
        {"kind":"split","orientation":"vertical","sizes":[0.3,0.7],"pages":[2,3]},
        {"kind":"split","orientation":"horizontal","sizes":[0.5,0.5],"pages":[3,3]},
        {"kind":"split","orientation":"horizontal","sizes":[0.5,0.5],"pages":[2,42]}
    ]);
    let desktop = Browser::new(resolve_typed, now);
    let p = desktop.import_space_preview(&doc.to_string()).unwrap();
    assert_eq!((p.layouts, p.flattened, p.tabs), (1, 3, 2));
    let dir = tempfile::tempdir().unwrap();
    let phone = BrowserStore::open(dir.path().display().to_string(), "blank".into(), 0);
    let p = phone.preview_space_import(doc.to_string()).unwrap();
    assert_eq!((p.layouts, p.flattened, p.tabs), (0, 4, 2));
    assert!(phone.import_space(p.document, p.name, 1));
    assert_eq!(phone.space_tabs(phone.spaces()[1].id.clone()).len(), 2);
}

#[test]
fn a_split_of_four_travels_whole() {
    let mut doc = nested();
    doc["pages"] = (0..4)
        .map(|i| json!({"url": format!("https://{i}.example.org/"), "title": "Page"}))
        .collect();
    doc["groups"] = json!([]);
    let grid = json!([{"index":0,"sizes":[0.25,0.75]},{"index":2,"sizes":[0.5,0.5]}]);
    let split = |sizes: Value, stacks: &Value| json!([{"kind":"split","orientation":"horizontal","sizes":sizes,"stacks":stacks,"pages":[0,1,2,3],"focus":1}]);
    doc["layouts"] = split(json!([0.4, 0.6]), &grid);
    let mut desktop = Browser::new(resolve_typed, now);
    let p = desktop.import_space_preview(&doc.to_string()).unwrap();
    assert_eq!((p.layouts, p.flattened), (1, 0));
    let id = desktop.import_space(&p.document, &p.name).unwrap();
    assert_eq!(desktop.splits.values().next().unwrap().stacks.len(), 2);
    let sent = desktop.export_space_preview(&id).unwrap().document;
    let sent: Value = serde_json::from_str(&sent).unwrap();
    assert_eq!(sent["layouts"][0]["stacks"], grid);
    // Stacks that overlap, run past the panes or don't add up are separate tabs.
    for (sizes, stacks) in [
        (
            json!([0.4, 0.6]),
            json!([{"index":0,"sizes":[0.5,0.5]},{"index":1,"sizes":[0.5,0.5]}]),
        ),
        (
            json!([0.4, 0.6]),
            json!([{"index":2,"sizes":[0.2,0.3,0.5]}]),
        ),
        (
            json!([0.4, 0.6]),
            json!([{"index":0,"sizes":[0.5,0.9]},{"index":2,"sizes":[0.5,0.5]}]),
        ),
        (json!([0.2, 0.2, 0.6]), grid.clone()),
        (
            json!([1.0]),
            json!([{"index":0,"sizes":[0.25,0.25,0.25,0.25]}]),
        ),
    ] {
        doc["layouts"] = split(sizes, &stacks);
        let p = desktop.import_space_preview(&doc.to_string()).unwrap();
        assert_eq!((p.layouts, p.flattened, p.tabs), (0, 1, 4), "{stacks}");
    }
}

#[test]
fn a_split_whose_focused_pane_closed_still_travels() {
    let mut doc = nested();
    doc["pages"] = (0..3)
        .map(|i| json!({"url": format!("https://{i}.example.org/"), "title": "Page"}))
        .collect();
    doc["groups"] = json!([]);
    doc["layouts"] = json!([{"kind":"split","orientation":"horizontal","sizes":[0.3,0.3,0.4],"pages":[0,1,2],"focus":2}]);
    let mut desktop = Browser::new(resolve_typed, now);
    let p = desktop.import_space_preview(&doc.to_string()).unwrap();
    let id = desktop.import_space(&p.document, &p.name).unwrap();
    let last = desktop.splits.values().next().unwrap().tab_ids[2].clone();
    desktop.close_tab(&last);
    assert_eq!(desktop.splits.values().next().unwrap().tab_ids.len(), 2);
    for window in desktop.windows.values_mut() {
        window.active_tab_ids.shift_remove(&id);
    }
    let sent = desktop.export_space_preview(&id).unwrap();
    assert_eq!((sent.layouts, sent.flattened), (1, 0));
    let sent: Value = serde_json::from_str(&sent.document).unwrap();
    assert_eq!(sent["layouts"][0]["focus"], 1);
}

#[test]
fn invalid_input_cannot_partially_apply() {
    let mut desktop = Browser::new(resolve_typed, now);
    let before = desktop.to_session();
    let dir = tempfile::tempdir().unwrap();
    let phone = BrowserStore::open(dir.path().display().to_string(), "blank".into(), 0);
    let rev = phone.revision();
    for (path, value) in [
        ("/version", json!(2)),
        ("/theme/grain", json!(4)),
        ("/folders/0", json!({"name":"Loop","parent":1})),
        ("/folders/0", json!({"name":"Bad","before":{"page":40}})),
        ("/folders/0", json!({"name":"Bad","before":{"page":0}})),
        ("/folders/0", json!({"name":"Bad","before":{"page":2}})),
        ("/folders/0", json!({"name":"Bad","before":{"folder":1}})),
        ("/folders/0", json!({"name":"Bad","before":{"folder":99}})),
        (
            "/folders",
            json!([{"name":"A","before":{"folder":1}},{"name":"B","before":{"folder":0}}]),
        ),
        ("/groups/0/pages", json!([2, 2])),
        ("/pages/1/folder", json!(400)),
        ("/name", json!("bad\nname")),
        ("/pages/3/url", json!("file:///Users/private")),
        ("/pages/3/url", json!("javascript:alert(1)")),
        ("/pages/3/url", json!("https://user:pass@example.org/")),
        ("/pages/3/url", json!("https://example.org/#access_token=x")),
        (
            "/pages/3/url",
            json!("https://example.org/?X-Amz-%53ignature=x"),
        ),
        ("/pages/3/url", json!("http://127.0.0.1/")),
    ] {
        let mut file = nested();
        *file.pointer_mut(path).unwrap() = value;
        let document = file.to_string();
        assert!(desktop.import_space_preview(&document).is_none(), "{path}");
        assert!(desktop.import_space(&document, "Research").is_none());
        assert!(!phone.import_space(document, "Research".into(), 42));
    }
    let mut padded = nested().to_string();
    padded.extend(std::iter::repeat_n(' ', 2_097_152 - padded.len()));
    assert!(desktop.import_space_preview(&padded).is_some());
    padded.push(' ');
    assert!(desktop.import_space_preview(&padded).is_none());
    assert_eq!(before, desktop.to_session());
    assert_eq!(phone.revision(), rev);
    assert_eq!(desktop.space_order, [DEFAULT_SPACE_ID]);
}

#[test]
fn export_uses_saved_pin_and_excludes_session_and_page_secrets() {
    let mut b = Browser::new(resolve_typed, now);
    let id = b.import_space(&nested().to_string(), "Research").unwrap();
    let tabs = b.space_tab_ids(&id);
    let pin = b.tabs.get_mut(&tabs[1]).unwrap();
    pin.url = "https://example.org/secret-navigation".into();
    pin.title = "secret-live-title".into();
    pin.favicon = Some("secret-favicon".into());
    pin.extra.insert("cookies".into(), json!("secret-cookie"));
    b.spaces[&id].profile_id = Some("secret-profile".into());
    b.spaces[&id]
        .extra
        .insert("history".into(), json!("secret-history"));
    b.tabs[&tabs[2]].url = "https://example.org/?api_key=secret-key".into();
    b.tabs[&tabs[3]].url = "https://secret:password@example.org/".into();
    let p = b.export_space_preview(&id).unwrap();
    assert_eq!((p.pins, p.tabs, p.skipped), (2, 0, 2));
    assert!(p.document.contains("https://b.example.org/"));
    assert!(!p.document.contains("secret"));
    assert!(!p.document.contains(&id));
    assert!(b.export_space_preview("incognito:private").is_none());
}

#[test]
fn mobile_export_contains_only_public_regular_pages_and_no_history() {
    use bay_core::store::{Action, model::create_tab};
    let dir = tempfile::tempdir().unwrap();
    let phone = BrowserStore::open(dir.path().display().to_string(), "blank".into(), 0);
    for (id, url, private) in [
        ("a", "https://public.example.org/", false),
        ("b", "https://secret.example.org/", true),
        ("c", "https://example.org/?token=secret", false),
        ("d", "https://192.168.1.1/secret", false),
    ] {
        let mut tab = create_tab(id, 1, url, private, "personal");
        tab.favicon = Some("file:///secret-icon".into());
        tab.snapshot = Some("file:///secret-preview".into());
        assert!(phone.dispatch(Action::NewTab {
            tab,
            background: true
        }));
    }
    assert!(phone.dispatch(Action::Visit {
        space_id: "personal".into(),
        url: "https://example.org/secret-history".into(),
        title: "secret-visit".into(),
        favicon: None,
        now: 4
    }));
    let p = phone.preview_space_export("personal".into()).unwrap();
    assert_eq!((p.tabs, p.skipped), (1, 2));
    assert!(!p.document.contains("secret"));
    assert!(!p.document.contains("history"));
    assert!(p.document.contains("public.example.org"));
}

#[test]
fn desktop_restores_focused_pane_only_on_space_switch() {
    let mut b = Browser::new(resolve_typed, now);
    let w = b.create_window(Default::default());
    let original = b.windows[&w].space_id.clone();
    let id = b.import_space(&nested().to_string(), "Research").unwrap();
    let tabs = b.space_tab_ids(&id);
    assert_eq!(b.windows[&w].space_id, original);
    assert!(tabs.iter().all(|t| !b.tabs[t].is_loaded()));
    b.switch_space(&w, &id);
    assert_eq!(b.windows[&w].active_tab_ids[&id], tabs[3]);
    b.wake_shown_panes();
    assert!(tabs[2..].iter().all(|t| b.tabs[t].is_loaded()));
    assert!(tabs[..2].iter().all(|t| !b.tabs[t].is_loaded()));
}

#[test]
fn mobile_preview_discloses_duplicate_pins_as_regular_tabs() {
    let mut doc = nested();
    doc["pages"][1]["url"] = doc["pages"][0]["url"].clone();
    doc["folders"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"Empty","parent":0,"before":{"page":1}}));
    doc["pages"][1]["folder"] = json!(0);
    let dir = tempfile::tempdir().unwrap();
    let phone = BrowserStore::open(dir.path().display().to_string(), "blank".into(), 0);
    let preview = phone.preview_space_import(doc.to_string()).unwrap();
    assert_eq!((preview.pins, preview.tabs), (1, 3));
    assert!(phone.import_space(preview.document, preview.name, 11));
    let id = phone.spaces()[1].id.clone();
    assert_eq!(phone.pinned_sites(id.clone()).len(), 1);
    assert_eq!(phone.space_tabs(id).len(), 3);
}
