use std::sync::{Arc, Mutex};

use bay_core::sync::scope::Adapter;
use bay_engine_api::calls::{HistoryAdd, HistoryDeleteUrls, PasswordsRemove};
use bay_engine_api::{Call, Service};
use bay_state::store::{CreateWindow, HistoryEntry, NewTab};
use bay_state::{Browser, DataDir, JsNumber};
use indexmap::{IndexMap, IndexSet};
use serde_json::{Map, Value, json};

use super::devices::device_tabs;
use super::{
    BookmarksAdapter, BoostsAdapter, HistoryAdapter, PasswordsAdapter, PasswordsState, SavedLogin,
};
use crate::tests::engine_answer;
use crate::{BoostsWork, Host, StoreWork};

struct TestHost {
    store: Mutex<Browser>,
    boosts: Mutex<Map<String, Value>>,
    dir: DataDir,
    calls: Mutex<Vec<&'static str>>,
}

impl TestHost {
    fn new(dir: DataDir) -> Arc<Self> {
        let mut store = Browser::new(bay_state::store::resolve_typed, || {
            crate::host::now_ms() as f64
        });
        store.bookmarks_ready.insert("default".into());
        Arc::new(Self {
            store: Mutex::new(store),
            boosts: Mutex::default(),
            dir,
            calls: Mutex::default(),
        })
    }
}

impl Host for TestHost {
    fn on_store(&self, work: StoreWork) {
        work(&mut self.store.lock().unwrap());
    }

    fn change_boosts(&self, work: BoostsWork) -> bool {
        let mut live = self.boosts.lock().unwrap();
        let mut next = live.clone();
        if !work(&mut next)
            || self
                .dir
                .write("boosts.json", &json!(next).to_string())
                .is_err()
        {
            return false;
        }
        *live = next;
        true
    }

    fn engine(&self, call: Call) -> Value {
        let answer = engine_answer(&call);
        self.calls.lock().unwrap().push(call.name);
        answer
    }

    fn logins(&self, _profile: &str) -> Option<Vec<SavedLogin>> {
        Some(Vec::new())
    }

    fn device_name(&self) -> String {
        "fixture".into()
    }

    fn changed(&self) {}

    fn pause(&self, _ms: u64) {
        panic!("an intentionally preserved local change must not wait for a remote write");
    }
}

#[test]
fn synced_boosts_update_the_live_document_and_keep_later_local_edits() {
    let root = tempfile::tempdir().unwrap();
    let dir = DataDir::new(root.path());
    let host = TestHost::new(dir.clone());
    assert!(host.change_boosts(Box::new(|doc| {
        *doc = json!({
            "boosts": {"a": {"id":"a", "host":"one.example", "name":"First"}},
            "scripts": {"a": {"code":"local code", "enabled":true, "privateWindows":true}}
        })
        .as_object()
        .unwrap()
        .clone();
        true
    })));
    let mut adapter = BoostsAdapter::new(host.clone(), dir.clone());
    let initial = adapter.extract(&|_| None).unwrap().values;
    let mut remote = initial.clone();
    remote["boost:a"]["host"] = json!("two.example");
    remote["boost:a"]["name"] = json!("Remote");
    let changed = IndexSet::from(["boost:a".into()]);
    assert!(adapter.apply(&remote, &changed, &|key| initial.get(key).cloned()));
    let live = host.boosts.lock().unwrap().clone();
    assert_eq!(live["boosts"]["a"]["name"], "Remote");
    assert_eq!(live["scripts"]["a"]["code"], "local code");
    assert_eq!(live["scripts"]["a"]["enabled"], false);
    assert_eq!(live["scripts"]["a"]["privateWindows"], false);
    assert_eq!(
        serde_json::from_str::<Value>(&dir.read("boosts.json").unwrap().unwrap()).unwrap(),
        json!(live)
    );
    assert!(host.change_boosts(Box::new(|doc| {
        doc.get_mut("boosts").unwrap()["a"]["name"] = json!("Local edit");
        true
    })));
    let mut newer = remote.clone();
    newer["boost:a"]["name"] = json!("New remote edit");
    assert!(adapter.apply(&newer, &changed, &|key| remote.get(key).cloned()));
    assert_eq!(
        host.boosts.lock().unwrap()["boosts"]["a"]["name"],
        "Local edit"
    );
}

#[test]
fn mixed_remote_edits_and_deletions_leave_concurrent_local_changes_alone() {
    // 1254cc041. Check each key independently, even when another key in the same
    // batch conflicts. Every local state meets both a remote edit and a deletion.
    for edits in 0..8 {
        let root = tempfile::tempdir().unwrap();
        let dir = DataDir::new(root.path());
        let host = TestHost::new(dir.clone());
        assert!(host.change_boosts(Box::new(|doc| {
            let mut boosts = Map::new();
            for id in ["a", "b", "c"] {
                boosts.insert(
                    id.into(),
                    json!({"id": id, "host": "example.test", "name": "Base"}),
                );
            }
            doc.insert("boosts".into(), Value::Object(boosts));
            true
        })));
        let mut adapter = BoostsAdapter::new(host.clone(), dir);
        let base = adapter.extract(&|_| None).unwrap().values;
        assert!(host.change_boosts(Box::new(|doc| {
            let boosts = doc.get_mut("boosts").unwrap().as_object_mut().unwrap();
            boosts.get_mut("b").unwrap()["name"] = json!("Local");
            boosts.remove("c");
            true
        })));
        let mut incoming = IndexMap::new();
        for (i, id) in ["a", "b", "c"].iter().enumerate() {
            if edits & (1 << i) != 0 {
                incoming.insert(
                    format!("boost:{id}"),
                    json!({"host": "example.test", "name": "Remote"}),
                );
            }
        }
        let changed = base.keys().cloned().collect();
        assert!(adapter.apply(&incoming, &changed, &|key| base.get(key).cloned()));
        let saved = adapter.extract(&|_| None).unwrap().values;
        let names: IndexMap<_, _> = saved
            .iter()
            .map(|(k, v)| (k.as_str(), v["name"].as_str().unwrap()))
            .collect();
        let mut expected = IndexMap::from([("boost:b", "Local")]);
        if edits & 1 != 0 {
            expected.insert("boost:a", "Remote");
        }
        assert_eq!(names, expected, "remote edits={edits:03b}");
    }
}

#[test]
fn a_locally_deleted_password_is_not_restored_by_an_incoming_update() {
    let root = tempfile::tempdir().unwrap();
    let host = TestHost::new(DataDir::new(root.path()));
    let mut adapter = PasswordsAdapter {
        host: host.clone(),
        space: "default".into(),
        forced: true,
        state: Arc::new(Mutex::new(PasswordsState::default())),
    };
    let key = "pw:https://example.com\nalice".to_owned();
    let old = json!({"o":"https://example.com", "u":"alice", "p":"old"});
    let incoming = IndexMap::from([(
        key.clone(),
        json!({"o":"https://example.com", "u":"alice", "p":"remote"}),
    )]);
    assert!(adapter.apply(&incoming, &IndexSet::from([key]), &|_| Some(old.clone())));
    assert!(host.calls.lock().unwrap().is_empty());
    assert!(adapter.extract(&|_| None).unwrap().values.is_empty());
}

/// Chrome's saved passwords, which refuse to save the ones in `refused`.
struct PasswordsHost {
    store: Mutex<Browser>,
    saved: Mutex<IndexMap<(String, String), String>>,
    refused: &'static str,
}

impl Host for PasswordsHost {
    fn on_store(&self, work: StoreWork) {
        work(&mut self.store.lock().unwrap());
    }

    fn change_boosts(&self, _work: BoostsWork) -> bool {
        false
    }

    fn engine(&self, call: Call) -> Value {
        let text = |key: &str| call.args[key].as_str().unwrap_or_default().to_owned();
        let login = (text("origin"), text("username"));
        let mut saved = self.saved.lock().unwrap();
        if call.name == PasswordsRemove::NAME {
            saved.shift_remove(&login);
            return engine_answer(&call);
        }
        let password = text("password");
        if password.is_empty() || password == self.refused || saved.contains_key(&login) {
            return json!({ "error": "refused" });
        }
        saved.insert(login, password);
        engine_answer(&call)
    }

    fn logins(&self, _profile: &str) -> Option<Vec<SavedLogin>> {
        let saved = self.saved.lock().unwrap();
        Some(
            saved
                .iter()
                .map(|((origin, username), password)| SavedLogin {
                    origin: origin.clone(),
                    username: username.clone(),
                    password: password.clone(),
                    created: 1,
                })
                .collect(),
        )
    }

    fn device_name(&self) -> String {
        "fixture".into()
    }

    fn changed(&self) {}

    fn pause(&self, _ms: u64) {}
}

#[test]
fn a_login_stays_until_the_one_replacing_it_is_saved() {
    let key = "pw:https://example.com\nalice".to_owned();
    let record = |password: Value| json!({"o":"https://example.com", "u":"alice", "p":password});
    let old = record(json!("old"));
    for (incoming, applied, left) in [
        (json!({"o":"https://example.com", "u":"alice"}), true, "old"),
        (record(json!("")), true, "old"),
        (record(json!("refused")), false, "old"),
        (record(json!("new")), true, "new"),
    ] {
        let host = Arc::new(PasswordsHost {
            store: Mutex::new(Browser::new(bay_state::store::resolve_typed, || 1.0)),
            saved: Mutex::new(IndexMap::from([(
                ("https://example.com".into(), "alice".into()),
                "old".into(),
            )])),
            refused: "refused",
        });
        let mut adapter = PasswordsAdapter {
            host: host.clone(),
            space: "default".into(),
            forced: true,
            state: Arc::new(Mutex::new(PasswordsState::default())),
        };
        let visible = IndexMap::from([(key.clone(), incoming.clone())]);
        let changed = IndexSet::from([key.clone()]);
        assert_eq!(
            adapter.apply(&visible, &changed, &|_| Some(old.clone())),
            applied,
            "{incoming}"
        );
        let saved = host.saved.lock().unwrap();
        assert_eq!(saved.values().collect::<Vec<_>>(), [left], "{incoming}");
    }
}

#[test]
fn malformed_visible_bookmarks_leave_the_existing_tree_untouched() {
    let root = tempfile::tempdir().unwrap();
    let host = TestHost::new(DataDir::new(root.path()));
    host.store.lock().unwrap().add_bookmark(
        "default",
        "https://example.com/",
        "Kept",
        None,
        None,
        None,
    );
    let before = host.store.lock().unwrap().bookmarks.clone();
    let mut adapter = BookmarksAdapter::new(host.clone(), "default");
    let initial = adapter.extract(&|_| None).unwrap().values;
    for field in ["pos", "u"] {
        let mut malformed = initial.clone();
        malformed
            .values_mut()
            .next()
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove(field);
        assert!(!adapter.apply(&malformed, &IndexSet::new(), &|_| None));
        assert_eq!(host.store.lock().unwrap().bookmarks, before);
    }
    assert!(host.calls.lock().unwrap().is_empty());
}

fn visited(url: &str, at: f64) -> HistoryEntry {
    HistoryEntry {
        url: url.into(),
        title: "Page".into(),
        favicon: None,
        visits: JsNumber(2.),
        last_visit: JsNumber(at),
        visit_times: Some(vec![JsNumber(at - 5.), JsNumber(at)]),
    }
}

#[test]
fn spaces_sharing_a_profile_sync_one_history() {
    let root = tempfile::tempdir().unwrap();
    let host = TestHost::new(DataDir::new(root.path()));
    let now = host.now() as f64;
    let mut adapter = HistoryAdapter::new(host.clone(), "default");
    assert!(adapter.extract(&|_| None).is_none(), "not read yet");
    let work = {
        let mut b = host.store.lock().unwrap();
        let work = b.create_space("Work", None, None, None, Some("default"));
        b.set_history_view(
            "",
            vec![
                visited("https://a.example/", now - 20.),
                visited("https://b.example/", now - 10.),
            ],
        );
        work
    };
    let sent = adapter.extract(&|_| None).unwrap().values;
    assert_eq!(
        json!(sent).to_string(),
        format!(
            r#"{{"h:https://b.example/":{{"t":"Page","n":2,"vt":[{},{}]}},"h:https://a.example/":{{"t":"Page","n":2,"vt":[{},{}]}}}}"#,
            now - 15.,
            now - 10.,
            now - 25.,
            now - 20.
        )
    );
    // Another device visited one page and removed the other: every space sees both.
    let mut remote = sent.clone();
    remote.shift_remove("h:https://a.example/");
    remote.insert(
        "h:https://c.example/".into(),
        json!({ "t": "C", "n": 1, "vt": [now - 1.] }),
    );
    let changed = IndexSet::from(["h:https://a.example/".into(), "h:https://c.example/".into()]);
    assert!(adapter.apply(&remote, &changed, &|key| sent.get(key).cloned()));
    assert_eq!(
        *host.calls.lock().unwrap(),
        [HistoryAdd::NAME, HistoryDeleteUrls::NAME]
    );
    let b = host.store.lock().unwrap();
    for space in ["default", &work] {
        let urls: Vec<&str> = b.history_of(space).iter().map(|h| h.url.as_str()).collect();
        assert_eq!(urls, ["https://c.example/", "https://b.example/"]);
    }
}

#[test]
fn tabs_waiting_to_load_show_on_the_other_devices() {
    let root = tempfile::tempdir().unwrap();
    let host = TestHost::new(DataDir::new(root.path()));
    let mut b = Browser::new(bay_state::store::resolve_typed, || {
        crate::host::now_ms() as f64
    });
    let w = b.create_window(CreateWindow {
        url: Some("https://shown.example/".into()),
        ..Default::default()
    });
    b.opening_together(|b| {
        for i in 0..7 {
            let tab = NewTab {
                url: Some(format!("https://t{i}.example/")),
                background: true,
                ..Default::default()
            };
            b.new_tab(&w, tab).unwrap();
        }
    });
    assert_eq!(b.tabs.values().filter(|t| t.is_unloaded()).count(), 2);
    assert_eq!(device_tabs(&b, "default", host.as_ref()).len(), 8);
}

#[test]
fn pinned_adapter_last_pinned_group_wins_and_ignores_unpinned_or_other_space_groups() {
    use bay_state::model::TabGroup;

    use super::PinnedAdapter;

    let root = tempfile::tempdir().unwrap();
    let host = TestHost::new(DataDir::new(root.path()));
    {
        let mut b = host.store.lock().unwrap();
        let other_space = b.create_space("Work", None, None, None, None);
        let w = b.create_window(CreateWindow {
            url: Some("https://base.example/".into()),
            ..Default::default()
        });
        let template = b.tabs.values().next().unwrap().clone();
        let mut dup_tab = template.clone();
        dup_tab.id = "t-dup".into();
        dup_tab.window_id = w.clone();
        dup_tab.space_id = "default".into();
        dup_tab.url = "https://dup.example/".into();
        dup_tab.title = "Dup".into();
        dup_tab.pinned = false;
        let mut unpinned_tab = template;
        unpinned_tab.id = "t-open".into();
        unpinned_tab.window_id = w;
        unpinned_tab.space_id = "default".into();
        unpinned_tab.url = "https://open.example/".into();
        unpinned_tab.title = "Open".into();
        unpinned_tab.pinned = false;
        b.tabs.insert("t-dup".into(), dup_tab);
        b.tabs.insert("t-open".into(), unpinned_tab);
        b.tab_lists
            .insert("default".into(), vec!["t-dup".into(), "t-open".into()]);

        let mk_group = |id: &str, space: &str, pinned: bool, tabs: &[&str]| TabGroup {
            id: id.into(),
            space_id: space.into(),
            name: id.into(),
            icon: None,
            color: None,
            collapsed: false,
            pinned,
            tab_ids: tabs.iter().map(|s| (*s).into()).collect(),
            created_at: JsNumber(1.0),
            auto_ungroup: None,
            pinned_opener_id: None,
            extra: Default::default(),
        };
        b.groups.insert(
            "g-first".into(),
            mk_group("g-first", "default", true, &["t-dup"]),
        );
        b.groups.insert(
            "g-last".into(),
            mk_group("g-last", "default", true, &["t-dup"]),
        );
        // Unpinned and other-space groups appearing after g-last must be ignored.
        b.groups.insert(
            "g-unpinned".into(),
            mk_group("g-unpinned", "default", false, &["t-dup", "t-open"]),
        );
        b.groups.insert(
            "g-other".into(),
            mk_group("g-other", &other_space, true, &["t-dup"]),
        );
    }

    let mut adapter = PinnedAdapter::new(host.clone(), "default");
    let extracted = adapter.extract(&|_| None).unwrap().values;
    assert_eq!(extracted["pin:t:t-dup"]["g"], json!("g-last"));
    assert!(extracted.contains_key("pin:g:g-last"));
    assert!(!extracted.contains_key("pin:g:g-first"));
    assert!(!extracted.contains_key("pin:t:t-open"));
}

#[test]
fn device_tabs_excludes_unloaded_pinned_group_tabs_and_incognito_spaces() {
    use bay_state::model::TabGroup;

    let root = tempfile::tempdir().unwrap();
    let host = TestHost::new(DataDir::new(root.path()));
    let mut b = Browser::new(bay_state::store::resolve_typed, || {
        crate::host::now_ms() as f64
    });
    let w = b.create_window(CreateWindow {
        url: Some("https://home.example/".into()),
        ..Default::default()
    });
    let template = b.tabs.values().next().unwrap().clone();
    for (id, url, unloaded, active_at) in [
        (
            "in-pinned-unloaded",
            "https://pu.example/",
            Some(true),
            100.0,
        ),
        ("in-pinned-loaded", "https://pl.example/", None, 200.0),
        (
            "unpinned-unloaded",
            "https://uu.example/",
            Some(true),
            300.0,
        ),
        ("unpinned-no-win", "https://nw.example/", Some(true), 400.0),
    ] {
        let mut t = template.clone();
        t.id = id.into();
        t.window_id = if id == "unpinned-no-win" {
            String::new()
        } else {
            w.clone()
        };
        t.space_id = "default".into();
        t.url = url.into();
        t.title = id.into();
        t.pinned = false;
        t.unloaded = unloaded;
        t.last_active_at = JsNumber(active_at);
        b.tabs.insert(id.into(), t);
    }
    b.groups.insert(
        "pg".into(),
        TabGroup {
            id: "pg".into(),
            space_id: "default".into(),
            name: "Pinned Group".into(),
            icon: None,
            color: None,
            collapsed: false,
            pinned: true,
            tab_ids: vec!["in-pinned-unloaded".into(), "in-pinned-loaded".into()],
            created_at: JsNumber(1.0),
            auto_ungroup: None,
            pinned_opener_id: None,
            extra: Default::default(),
        },
    );

    let urls: Vec<String> = device_tabs(&b, "default", host.as_ref())
        .into_iter()
        .map(|v| v["u"].as_str().unwrap().to_owned())
        .collect();
    assert!(urls.contains(&"https://uu.example/".to_owned()));
    assert!(urls.contains(&"https://pl.example/".to_owned()));
    assert!(!urls.contains(&"https://pu.example/".to_owned()));
    assert!(!urls.contains(&"https://nw.example/".to_owned()));
    assert!(device_tabs(&b, "incognito", host.as_ref()).is_empty());
}

#[test]
fn history_apply_bulk_removals_and_mixed_updates_preserve_descending_order_and_expired_entries() {
    let root = tempfile::tempdir().unwrap();
    let host = TestHost::new(DataDir::new(root.path()));
    let now = host.now() as f64;
    let expired_at = now - (super::HISTORY_WINDOW_MS as f64) - 60_000.0;
    let mut entries = Vec::new();
    for i in 0..40 {
        entries.push(visited(
            &format!("https://page-{i:02}.example/"),
            now - (i as f64) * 1000.0,
        ));
    }
    entries.push(visited("https://expired.example/", expired_at));
    host.store.lock().unwrap().set_history_view("", entries);

    let mut adapter = HistoryAdapter::new(host.clone(), "default");
    let mut visible = IndexMap::new();
    let mut changed = IndexSet::new();
    // Remove all even-indexed pages (0, 2, ..., 38) plus try to remove expired page (must stay!).
    for i in (0..40).step_by(2) {
        changed.insert(format!("h:https://page-{i:02}.example/"));
    }
    changed.insert("h:https://expired.example/".into());
    // Update page-39 to become the newest, and add a brand new remote page.
    visible.insert(
        "h:https://page-39.example/".into(),
        json!({ "t": "Fresh 39", "n": 9, "vt": [now + 500.0] }),
    );
    changed.insert("h:https://page-39.example/".into());
    visible.insert(
        "h:https://brand-new.example/".into(),
        json!({ "t": "New", "n": 1, "vt": [now + 1000.0] }),
    );
    changed.insert("h:https://brand-new.example/".into());

    assert!(adapter.apply(&visible, &changed, &|_| None));
    let b = host.store.lock().unwrap();
    let list = b.history_of("default");
    // 20 odd pages + 1 brand-new + 1 expired = 22 entries.
    assert_eq!(list.len(), 22);
    assert_eq!(list[0].url, "https://brand-new.example/");
    assert_eq!(list[1].url, "https://page-39.example/");
    assert_eq!(list[1].visits.0, 9.0);
    assert_eq!(list.last().unwrap().url, "https://expired.example/");
    for pair in list.windows(2) {
        assert!(pair[0].last_visit.0 >= pair[1].last_visit.0);
    }
    assert!(
        !list
            .iter()
            .any(|e| e.url == "https://page-00.example/" || e.url == "https://page-10.example/")
    );
}

#[test]
fn bookmarks_apply_detects_conflicts_via_rev_preserves_favicons_and_other_spaces_and_breaks_cycles()
{
    use bay_core::sync::scope::{BaseToken, PublishPlan};
    use bay_state::store::BookmarkNode;

    use super::BookmarksSyncState;

    // 1. Conflict detection on both `self.read` (extract) and `self.read_rev` (idle plan_publish).
    for use_rev_path in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let host = TestHost::new(DataDir::new(root.path()));
        let bm_id = host.store.lock().unwrap().add_bookmark(
            "default",
            "https://example.com/",
            "Original",
            Some("data:image/png;base64,AAA".into()),
            None,
            None,
        );
        let work_space = {
            let mut b = host.store.lock().unwrap();
            let ws = b.create_space("Work", None, None, None, None);
            b.bookmarks_ready.insert(ws.clone());
            b.add_bookmark(&ws, "https://work.example/", "Work BM", None, None, None);
            ws
        };
        let state = Arc::new(Mutex::new(BookmarksSyncState::default()));
        let token = BaseToken {
            scope_id: 11,
            prefix_rev: 1,
        };
        let mut seed = BookmarksAdapter::with_state(host.clone(), "default", state.clone());
        let extracted = seed.extract(&|_| None).unwrap().values;
        let base_raw: IndexMap<String, String> = extracted
            .iter()
            .map(|(k, v)| (k.clone(), bay_core::sync::canon::canonical(v)))
            .collect();
        let mut remote = extracted.clone();
        remote[&format!("bm:{bm_id}")]["t"] = json!("Remote Title");

        let mut adapter = BookmarksAdapter::with_state(host.clone(), "default", state.clone());
        if use_rev_path {
            let mut warm = BookmarksAdapter::with_state(host.clone(), "default", state.clone());
            let _ = warm.plan_publish(&base_raw, token);
            warm.on_base_synced(token);
            assert!(matches!(
                adapter.plan_publish(&base_raw, token),
                PublishPlan::Skip
            ));
        } else {
            let _ = adapter.extract(&|_| None).unwrap();
        }
        // Concurrent local edit bumps `bookmarks.rev()`: apply must return false and preserve local edit.
        host.store
            .lock()
            .unwrap()
            .update_bookmark(&bm_id, Some("Local Edit".into()), None, None);
        assert!(!adapter.apply(&remote, &IndexSet::new(), &|_| None));
        {
            let b = host.store.lock().unwrap();
            match &b.bookmarks.nodes[&bm_id] {
                BookmarkNode::Url { title, .. } => assert_eq!(title, "Local Edit"),
                _ => panic!("expected url node"),
            }
        }

        // Now apply cleanly without concurrent edits: favicon and Work space bookmark must stay intact.
        let mut adapter = BookmarksAdapter::with_state(host.clone(), "default", state.clone());
        if use_rev_path {
            let mut warm = BookmarksAdapter::with_state(host.clone(), "default", state.clone());
            let _ = warm.plan_publish(&base_raw, token);
            warm.on_base_synced(token);
            assert!(matches!(
                adapter.plan_publish(&base_raw, token),
                PublishPlan::Skip
            ));
        } else {
            let _ = adapter.extract(&|_| None).unwrap();
        }
        assert!(adapter.apply(&remote, &IndexSet::new(), &|_| None));
        let b = host.store.lock().unwrap();
        match &b.bookmarks.nodes[&bm_id] {
            BookmarkNode::Url { title, favicon, .. } => {
                assert_eq!(title, "Remote Title");
                assert_eq!(favicon.as_deref(), Some("data:image/png;base64,AAA"));
            }
            _ => panic!("expected url node"),
        }
        assert!(
            b.bookmarks
                .is_bookmarked(&work_space, "https://work.example/")
        );
    }

    // 2. Folder cycle breaking (a -> b -> c -> b with a < b < c, plus self-loop d -> d)
    //    and single-space fast path favicon preservation.
    let root = tempfile::tempdir().unwrap();
    let host = TestHost::new(DataDir::new(root.path()));
    let u_a = "00000000-0000-4000-8000-000000000001";
    let u_b = "00000000-0000-4000-8000-000000000002";
    let u_c = "00000000-0000-4000-8000-000000000003";
    let u_d = "00000000-0000-4000-8000-000000000004";
    let u_url = "00000000-0000-4000-8000-000000000005";
    let mut visible = IndexMap::new();
    visible.insert(
        format!("bm:{u_a}"),
        json!({"k":"f","p":u_b,"t":"A","a":1,"pos":"a1"}),
    );
    visible.insert(
        format!("bm:{u_b}"),
        json!({"k":"f","p":u_c,"t":"B","a":1,"pos":"a2"}),
    );
    visible.insert(
        format!("bm:{u_c}"),
        json!({"k":"f","p":u_b,"t":"C","a":1,"pos":"a3"}),
    );
    visible.insert(
        format!("bm:{u_d}"),
        json!({"k":"f","p":u_d,"t":"D","a":1,"pos":"a4"}),
    );
    visible.insert(
        format!("bm:{u_url}"),
        json!({"k":"u","p":"bar","t":"Link","u":"https://link.example/","a":1,"pos":"a1"}),
    );
    let mut adapter = BookmarksAdapter::new(host.clone(), "default");
    let _ = adapter.extract(&|_| None).unwrap();
    assert!(adapter.apply(&visible, &IndexSet::new(), &|_| None));
    {
        let mut b = host.store.lock().unwrap();
        let other = b.bookmarks.roots["default"].other.clone();
        assert_eq!(b.bookmarks.nodes[u_a].parent_id(), Some(other.as_str()));
        assert_eq!(b.bookmarks.nodes[u_b].parent_id(), Some(other.as_str()));
        assert_eq!(b.bookmarks.nodes[u_c].parent_id(), Some(u_b));
        assert_eq!(b.bookmarks.nodes[u_d].parent_id(), Some(other.as_str()));
        // Set favicon on u_url, then re-apply via single-space fast path.
        b.update_bookmark(
            u_url,
            None,
            None,
            Some(Some("data:image/png;base64,FAV".into())),
        );
    }
    let state = Arc::new(Mutex::new(BookmarksSyncState::default()));
    let token = BaseToken {
        scope_id: 12,
        prefix_rev: 1,
    };
    let base_raw: IndexMap<String, String> = visible
        .iter()
        .map(|(k, v)| (k.clone(), bay_core::sync::canon::canonical(v)))
        .collect();
    {
        let mut warm = BookmarksAdapter::with_state(host.clone(), "default", state.clone());
        let _ = warm.plan_publish(&base_raw, token);
        warm.on_base_synced(token);
    }
    let mut adapter = BookmarksAdapter::with_state(host.clone(), "default", state.clone());
    assert!(matches!(
        adapter.plan_publish(&base_raw, token),
        PublishPlan::Skip
    ));
    visible[&format!("bm:{u_url}")]["t"] = json!("Link 2");
    assert!(adapter.apply(&visible, &IndexSet::new(), &|_| None));
    let b = host.store.lock().unwrap();
    match &b.bookmarks.nodes[u_url] {
        BookmarkNode::Url { title, favicon, .. } => {
            assert_eq!(title, "Link 2");
            assert_eq!(favicon.as_deref(), Some("data:image/png;base64,FAV"));
        }
        _ => panic!("expected url node"),
    }
}

#[test]
fn boosts_plan_publish_skips_when_unchanged_and_reextracts_on_file_or_token_change() {
    use bay_core::sync::scope::{BaseToken, PublishPlan};

    let root = tempfile::tempdir().unwrap();
    let dir = DataDir::new(root.path());
    let host = TestHost::new(dir.clone());
    dir.write(
        "boosts.json",
        &json!({
            "version": 1,
            "boosts": {
                "b1": { "id": "b1", "host": "example.com", "name": "One", "zaps": [".ad"] }
            }
        })
        .to_string(),
    )
    .unwrap();
    let base = IndexMap::new();
    let tok1 = BaseToken {
        scope_id: 99,
        prefix_rev: 1,
    };

    // Without on_base_synced, the cache is not populated.
    let mut adapter = BoostsAdapter::new(host.clone(), dir.clone());
    assert!(matches!(
        adapter.plan_publish(&base, tok1),
        PublishPlan::Full(_)
    ));
    let mut adapter2 = BoostsAdapter::new(host.clone(), dir.clone());
    assert!(matches!(
        adapter2.plan_publish(&base, tok1),
        PublishPlan::Full(_)
    ));
    adapter2.on_base_synced(tok1);

    // Same file + same token -> Skip.
    let mut adapter3 = BoostsAdapter::new(host.clone(), dir.clone());
    assert!(matches!(
        adapter3.plan_publish(&base, tok1),
        PublishPlan::Skip
    ));

    // Different token -> Full.
    let tok2 = BaseToken {
        scope_id: 99,
        prefix_rev: 2,
    };
    let mut adapter4 = BoostsAdapter::new(host.clone(), dir.clone());
    assert!(matches!(
        adapter4.plan_publish(&base, tok2),
        PublishPlan::Full(_)
    ));
    adapter4.on_base_synced(tok2);

    // File edit -> Full even with same token.
    dir.write(
        "boosts.json",
        &json!({
            "version": 1,
            "boosts": {
                "b1": { "id": "b1", "host": "example.com", "name": "Two", "zaps": [".ad"] }
            }
        })
        .to_string(),
    )
    .unwrap();
    let mut adapter5 = BoostsAdapter::new(host.clone(), dir.clone());
    match adapter5.plan_publish(&base, tok2) {
        PublishPlan::Full(ex) => assert_eq!(ex.values["boost:b1"]["name"], json!("Two")),
        _ => panic!("expected Full after boosts.json edit"),
    }
    adapter5.on_base_synced(tok2);

    // Deleting boosts.json -> Full with empty values.
    std::fs::remove_file(dir.path("boosts.json").unwrap()).unwrap();
    let mut adapter6 = BoostsAdapter::new(host.clone(), dir);
    match adapter6.plan_publish(&base, tok2) {
        PublishPlan::Full(ex) => assert!(ex.values.is_empty()),
        _ => panic!("expected Full after boosts.json deletion"),
    }
}
