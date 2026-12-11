use std::sync::{Arc, Mutex};

use bay_core::sync::scope::Adapter;
use bay_state::{Browser, DataDir};
use indexmap::{IndexMap, IndexSet};
use serde_json::{Map, Value, json};

use super::{BookmarksAdapter, BoostsAdapter, PasswordsAdapter, PasswordsState, SavedLogin};
use crate::{BoostsWork, Host, StoreWork};

struct TestHost {
    store: Mutex<Browser>,
    boosts: Mutex<Map<String, Value>>,
    dir: DataDir,
    calls: Mutex<Vec<String>>,
}

impl TestHost {
    fn new(dir: DataDir) -> Arc<Self> {
        let mut store = Browser::new(bay_state::store::resolve_typed);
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

    fn engine(&self, name: &str, _profile: &str, _args: Value) -> Value {
        self.calls.lock().unwrap().push(name.into());
        json!({})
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
