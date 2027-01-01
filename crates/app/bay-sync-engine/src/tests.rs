//! Sync between devices through one folder (sync/engine.test.mjs, lifecycle.test.mjs, shutdown.test.mjs): each device
//! a store, a data folder and a key store of its own, the folder shared.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use bay_core::sync::http::{HttpClient, HttpError, HttpRequest, HttpResponse, Relay};
use bay_core::sync::stand_in::StandInRelay;
use bay_engine_api::calls::HistoryAdd;
use bay_engine_api::{Call, Service};
use bay_state::{Browser, DataDir};
use serde_json::{Value, json};

use crate::adapters::SavedLogin;
use crate::doc::{JOURNAL_FILE, STATE_FILE, SYNC_DOC, SyncDoc};
use crate::engine::{
    Engine, KEYRING_LOCKED, KEYRING_UNAVAILABLE, KeyStore, LOCKED, PhraseOutcome, RESET, Setup,
    SyncStatus, SyncUi,
};
use crate::folder::Folders;
use crate::host::{Host, StoreWork};
use bay_secrets::SecretError;

pub(super) struct TestHost {
    store: Mutex<Browser>,
    name: String,
}

impl TestHost {
    pub(super) fn new(name: &str) -> Arc<Self> {
        let mut store = Browser::new(bay_state::store::resolve_typed, || {
            crate::host::now_ms() as f64
        });
        // Chrome's tree has been read.
        store.bookmarks_ready.insert("default".into());
        Arc::new(Self {
            store: Mutex::new(store),
            name: name.into(),
        })
    }

    pub(super) fn with<T>(&self, work: impl FnOnce(&mut Browser) -> T) -> T {
        work(&mut self.store.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// What the engine answers a change it made.
pub(crate) fn engine_answer(call: &Call) -> Value {
    if call.name != HistoryAdd::NAME {
        return json!({ "ok": true });
    }
    let pages = call.args["pages"].as_array().into_iter().flatten();
    let visits = pages.filter_map(|page| page["v"].as_array()).map(Vec::len);
    json!({ "added": visits.sum::<usize>() })
}

impl Host for TestHost {
    fn on_store(&self, work: StoreWork) {
        self.with(work);
    }

    fn change_boosts(&self, _work: crate::BoostsWork) -> bool {
        false
    }

    fn engine(&self, call: Call) -> Value {
        engine_answer(&call)
    }

    fn logins(&self, _profile: &str) -> Option<Vec<SavedLogin>> {
        Some(Vec::new())
    }

    fn device_name(&self) -> String {
        self.name.clone()
    }

    fn changed(&self) {}
}

#[derive(Default)]
pub(crate) struct MemoryKeys {
    keys: Mutex<HashMap<String, Vec<u8>>>,
    load_error: Mutex<Option<SecretError>>,
    deletes: Mutex<Vec<String>>,
}

impl KeyStore for MemoryKeys {
    fn load(&self, account: &str) -> Result<Option<Vec<u8>>, SecretError> {
        if let Some(error) = *self.load_error.lock().unwrap() {
            return Err(error);
        }
        Ok(self.keys.lock().unwrap().get(account).cloned())
    }

    fn save(&self, account: &str, secret: &[u8]) -> bool {
        self.keys
            .lock()
            .unwrap()
            .insert(account.into(), secret.to_vec());
        true
    }

    fn delete(&self, account: &str) {
        self.deletes.lock().unwrap().push(account.into());
        self.keys.lock().unwrap().remove(account);
    }
}

pub(super) struct Device {
    pub(super) host: Arc<TestHost>,
    data: PathBuf,
    keys: Arc<MemoryKeys>,
    pub(super) engine: Engine,
    ui: Arc<Mutex<SyncUi>>,
}

fn setup(
    root: &Path,
    data: &Path,
    keys: Arc<MemoryKeys>,
    relay: Option<Arc<StandInRelay>>,
) -> Setup {
    Setup {
        dir: DataDir::new(data),
        folders: Folders::new(root, Some(data), None, true),
        keys,
        relay: relay.map(|relay| relay.relay()),
    }
}

impl Device {
    fn new(root: &Path, name: &str) -> Self {
        Self::with_relay(root, name, None)
    }

    fn with_relay(root: &Path, name: &str, relay: Option<Arc<StandInRelay>>) -> Self {
        let data = root.join(name);
        std::fs::create_dir_all(&data).unwrap();
        let host = TestHost::new(name);
        let keys = Arc::new(MemoryKeys::default());
        let ui = Arc::new(Mutex::new(SyncUi::default()));
        let engine = Engine::new(
            host.clone(),
            setup(root, &data, keys.clone(), relay),
            ui.clone(),
        );
        let mut device = Self {
            host,
            data,
            keys,
            engine,
            ui,
        };
        device.engine.start();
        device
    }

    /// The same device after a restart: its store, data folder and key store, a new engine.
    fn restart(&mut self, root: &Path) -> bool {
        self.restart_with_relay(root, None)
    }

    fn restart_with_relay(&mut self, root: &Path, relay: Option<Relay>) -> bool {
        self.ui = Arc::new(Mutex::new(SyncUi::default()));
        let mut config = setup(root, &self.data, self.keys.clone(), None);
        config.relay = relay;
        self.engine = Engine::new(self.host.clone(), config, self.ui.clone());
        self.engine.start()
    }

    fn ui(&self) -> SyncUi {
        self.ui.lock().unwrap().clone()
    }

    fn cycle(&mut self) {
        self.engine.cycle(false).unwrap();
    }

    fn file(&self, name: &str) -> String {
        std::fs::read_to_string(self.data.join(name)).unwrap_or_default()
    }

    fn words(&self) -> String {
        self.engine.recovery_words().unwrap().join(" ")
    }
}

pub(super) fn bookmarks(host: &TestHost) -> Vec<(String, String)> {
    host.with(|b| {
        b.bookmarks
            .nodes
            .values()
            .filter_map(|n| match n {
                bay_state::store::BookmarkNode::Url { url, title, .. } => {
                    Some((url.clone(), title.clone()))
                }
                _ => None,
            })
            .collect()
    })
}

#[test]
fn a_pin_moved_between_scopes_is_still_extracted_after_both_scopes_apply() {
    use bay_state::store::{CreateWindow, SyncedPin, SyncedPins};
    use indexmap::{IndexMap, IndexSet};

    use crate::adapters::PinnedAdapter;
    use bay_core::sync::scope::Adapter;

    for destination_first in [true, false] {
        for loaded in [true, false] {
            let host = TestHost::new("receiver");
            let (destination, source) = host.with(|b| {
                let destination = b.settings.default_space_id().to_owned();
                let source = b.create_space("Source", None, None, None, None);
                let pins = SyncedPins {
                    pins: IndexMap::from([(
                        "moving-pin".into(),
                        SyncedPin {
                            url: "https://saved.example/".into(),
                            title: "Saved".into(),
                            favorite_order: Some(3),
                            position: "a1".into(),
                            ..Default::default()
                        },
                    )]),
                    ..Default::default()
                };
                b.apply_synced_pins(&source, &pins);
                if loaded {
                    let window = b.create_window(CreateWindow {
                        space_id: Some(source.clone()),
                        ..Default::default()
                    });
                    b.activate("moving-pin", Some(&window));
                }
                (destination, source)
            });
            let mut from = PinnedAdapter::new(host.clone(), &source);
            let mut to = PinnedAdapter::new(host.clone(), &destination);
            let no_base = |_: &str| None;
            let moved = from.extract(&no_base).unwrap().values;
            assert_eq!(moved["pin:t:moving-pin"]["fo"], 3);
            let changed = IndexSet::from(["pin:t:moving-pin".to_owned()]);
            if destination_first {
                to.extract(&no_base).unwrap();
                assert!(to.apply(&moved, &changed, &no_base));
                from.extract(&no_base).unwrap();
                assert!(from.apply(&IndexMap::new(), &changed, &no_base));
            } else {
                assert!(from.apply(&IndexMap::new(), &changed, &no_base));
                to.extract(&no_base).unwrap();
                assert!(to.apply(&moved, &changed, &no_base));
            }
            // The next cycle must retain the destination record, rather than publish a deletion back to the chain.
            assert_eq!(
                to.extract(&|key| moved.get(key).cloned()).unwrap().values,
                moved
            );
            assert!(
                !from
                    .extract(&no_base)
                    .unwrap()
                    .values
                    .contains_key("pin:t:moving-pin")
            );
            host.with(|b| {
                assert_eq!(b.tabs["moving-pin"].space_id, destination);
                assert_eq!(b.list_ids(&destination), ["moving-pin"]);
            });
        }
    }
}

/// Two devices on one chain: A set it up, B joined with the phrase. Both cycled until each has the other's.
pub(super) fn pair(root: &Path) -> (Device, Device, String) {
    let folder = root.join("Bay Sync").to_string_lossy().into_owned();
    let mut a = Device::new(root, "A");
    a.engine.turn_on(&folder).unwrap();
    a.cycle();
    a.cycle();
    let mut b = Device::new(root, "B");
    assert_eq!(
        b.engine.enter_phrase(&folder, &a.words()),
        PhraseOutcome::Ok
    );
    b.cycle();
    a.cycle();
    b.cycle();
    (a, b, folder)
}

#[test]
fn a_device_that_joins_takes_the_chains_settings_and_both_see_each_other() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("Bay Sync").to_string_lossy().into_owned();
    let mut a = Device::new(root.path(), "A");
    a.host
        .with(|b| b.update_settings([("searchEngine".to_owned(), json!("duckduckgo"))]));
    a.host.with(|b| {
        b.add_bookmark("default", "https://a.example/", "A's", None, None, None);
    });
    assert_eq!(a.ui().status, SyncStatus::Off);
    a.engine.turn_on(&folder).unwrap();
    assert_eq!(a.ui().status, SyncStatus::Starting);
    a.cycle();
    assert_eq!(a.ui().status, SyncStatus::Updated);
    // What waits for the chain (settings, spaces) goes out once the scope has joined: the next cycle.
    a.cycle();

    let mut b = Device::new(root.path(), "B");
    b.host
        .with(|b| b.update_settings([("searchEngine".to_owned(), json!("bing"))]));
    assert_eq!(
        b.engine.enter_phrase(&folder, &a.words()),
        PhraseOutcome::Ok
    );
    b.cycle();
    // Joining adopts the chain's settings rather than publishing its own over them.
    assert_eq!(
        b.host.with(|b| b.settings.value("searchEngine").cloned()),
        Some(json!("duckduckgo"))
    );
    assert!(bookmarks(&b.host).contains(&("https://a.example/".into(), "A's".into())));
    a.cycle();
    let names: Vec<String> = a.ui().devices.iter().map(|d| d.name.clone()).collect();
    assert_eq!(names, ["A", "B"]);
    assert!(a.ui().devices[0].current);

    // An edit on B reaches A.
    b.host.with(|b| {
        b.add_bookmark("default", "https://b.example/", "B's", None, None, None);
    });
    b.cycle();
    a.cycle();
    assert!(bookmarks(&a.host).contains(&("https://b.example/".into(), "B's".into())));
}

#[test]
fn the_wrong_phrase_or_an_empty_folder_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let (a, _, folder) = pair(root.path());
    let mut c = Device::new(root.path(), "C");
    let words = a.words();
    let empty = root.path().join("empty").to_string_lossy().into_owned();
    assert_eq!(c.engine.enter_phrase(&empty, &words), PhraseOutcome::NoData);
    assert_eq!(
        c.engine.enter_phrase(&folder, "one two"),
        PhraseOutcome::WordCount(2)
    );
    let other = Device::new(root.path(), "D");
    let mut other = other;
    let elsewhere = root.path().join("other").to_string_lossy().into_owned();
    other.engine.turn_on(&elsewhere).unwrap();
    assert_eq!(
        c.engine.enter_phrase(&folder, &other.words()),
        PhraseOutcome::Mismatch
    );
    assert!(!c.ui().enabled);
}

#[test]
fn an_uncommitted_append_keeps_its_batch_and_never_reuses_its_sequence() {
    for metadata_saved in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let (mut a, _, _) = pair(root.path());
        let old_doc = a.file(SYNC_DOC);
        let old_head = a.file(STATE_FILE);
        let head = a.data.join(STATE_FILE);
        // The batch and metadata succeed, the atomic state replacement fails.
        std::fs::remove_file(&head).unwrap();
        std::fs::create_dir(&head).unwrap();
        a.host
            .with(|b| b.update_settings([("searchEngine".into(), json!("duckduckgo"))]));
        a.cycle();
        let journal = a.file(JOURNAL_FILE);
        assert!(!journal.is_empty());
        let seq = SyncDoc::parse(Some(&a.file(SYNC_DOC)))
            .unwrap()
            .seqs
            .unwrap()["app"];
        assert!(seq > SyncDoc::parse(Some(&old_doc)).unwrap().seqs.unwrap()["app"]);
        std::fs::remove_dir(&head).unwrap();
        std::fs::write(&head, old_head).unwrap();
        if !metadata_saved {
            std::fs::write(a.data.join(SYNC_DOC), old_doc).unwrap();
        }
        assert!(a.restart(root.path()));
        a.host
            .with(|b| b.update_settings([("searchEngine".into(), json!("bing"))]));
        a.cycle();
        assert_eq!(
            SyncDoc::parse(Some(&a.file(SYNC_DOC)))
                .unwrap()
                .seqs
                .unwrap()["app"],
            seq + 1
        );
        assert!(a.file(JOURNAL_FILE).is_empty());
        // A crash after committing state but before pruning leaves a covered batch.
        std::fs::write(a.data.join(JOURNAL_FILE), journal).unwrap();
        assert!(a.restart(root.path()));
        a.cycle();
        assert!(a.file(JOURNAL_FILE).is_empty());
        assert_eq!(
            SyncDoc::parse(Some(&a.file(SYNC_DOC)))
                .unwrap()
                .seqs
                .unwrap()["app"],
            seq + 1
        );
    }
}

#[test]
fn the_state_survives_a_restart_and_the_journal_is_emptied_once_saved() {
    let root = tempfile::tempdir().unwrap();
    let (mut a, _, _) = pair(root.path());
    let saved = SyncDoc::parse(Some(&a.file(SYNC_DOC))).unwrap();
    assert!(saved.enabled && saved.seqs.as_ref().is_some_and(|s| s["app"] > 0));
    assert!(!a.file(STATE_FILE).is_empty());
    assert_eq!(a.file(JOURNAL_FILE), "");
    assert!(a.restart(root.path()));
    assert_eq!(a.ui().status, SyncStatus::Starting);
    a.cycle();
    assert_eq!(a.ui().status, SyncStatus::Updated);
    assert_eq!(a.ui().devices.len(), 2);
}

#[test]
fn without_its_key_a_device_is_locked_until_the_phrase_is_entered() {
    let root = tempfile::tempdir().unwrap();
    let (mut a, _, folder) = pair(root.path());
    let words = a.words();
    a.keys.keys.lock().unwrap().clear();
    assert!(!a.restart(root.path()));
    assert_eq!(a.ui().status, SyncStatus::Locked);
    assert_eq!(a.ui().error.as_deref(), Some(LOCKED));
    // Locked, the sealed state is left as it was.
    let sealed = a.file(STATE_FILE);
    a.engine.save();
    assert_eq!(a.file(STATE_FILE), sealed);
    assert_eq!(a.engine.enter_phrase(&folder, &words), PhraseOutcome::Ok);
    assert_eq!(a.ui().status, SyncStatus::Starting);
    a.cycle();
    assert_eq!(a.ui().devices.len(), 2);
}

#[test]
fn a_broken_sync_json_locks_sync_and_writes_nothing() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("A");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join(SYNC_DOC), "{broken").unwrap();
    let a = Device::new(root.path(), "A");
    assert_eq!(a.ui().status, SyncStatus::Locked);
    assert!(
        a.ui()
            .error
            .unwrap()
            .starts_with("Couldn’t read the saved sync metadata")
    );
    assert_eq!(a.file(SYNC_DOC), "{broken");
}

#[test]
fn leaving_and_deleting_the_data_resets_the_other_device() {
    let root = tempfile::tempdir().unwrap();
    let (mut a, mut b, folder) = pair(root.path());
    b.engine.stop(true, true);
    assert_eq!(b.ui().status, SyncStatus::Off);
    assert!(!b.ui().enabled);
    // Leaving keeps the folder and what syncs.
    assert_eq!(b.ui().folder.as_deref(), Some(folder.as_str()));
    assert!(b.keys.keys.lock().unwrap().is_empty());
    a.cycle();
    assert_eq!(a.ui().status, SyncStatus::Reset);
    assert_eq!(a.ui().error.as_deref(), Some(RESET));
    assert!(!a.ui().enabled);
    for device in [a, b] {
        assert!(!device.data.join("sync-state.delta").exists());
        assert!(!device.data.join("sync-state.base").exists());
    }
}

#[cfg(unix)]
#[test]
fn a_folder_that_cant_be_searched_pauses_sync_and_resets_nothing() {
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let (mut a, mut b, folder) = pair(root.path());
    let mode = |mode| {
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    let kept = |device: &Device| {
        (
            device.keys.keys.lock().unwrap().clone(),
            device.file(STATE_FILE),
            device.file(JOURNAL_FILE),
        )
    };
    let before = kept(&a);
    mode(0o600);
    let error = a.engine.cycle(false).unwrap_err();
    mode(0o700);
    assert_eq!(a.ui().status, SyncStatus::Stalled);
    assert_eq!(a.ui().error, Some(error));
    assert!(a.ui().enabled);
    assert_eq!(kept(&a), before);

    b.host.with(|b| {
        b.add_bookmark(
            "default",
            "https://later.example/",
            "Later",
            None,
            None,
            None,
        );
    });
    b.cycle();
    a.cycle();
    assert_eq!(a.ui().status, SyncStatus::Updated);
    assert!(bookmarks(&a.host).contains(&("https://later.example/".into(), "Later".into())));
}

#[test]
fn leaving_takes_this_devices_records_away() {
    let root = tempfile::tempdir().unwrap();
    let (mut a, mut b, _) = pair(root.path());
    assert_eq!(a.ui().devices.len(), 2);
    b.engine.stop(false, true);
    a.cycle();
    let names: Vec<String> = a.ui().devices.iter().map(|d| d.name.clone()).collect();
    assert_eq!(names, ["A"]);
}

#[test]
fn quitting_saves_everything_and_writes_nothing_more_until_resumed() {
    let root = tempfile::tempdir().unwrap();
    let (mut a, _, _) = pair(root.path());
    a.host.with(|b| {
        b.add_bookmark("default", "https://late.example/", "Late", None, None, None);
    });
    a.engine.prepare_quit().unwrap();
    let doc = a.file(SYNC_DOC);
    // A cycle while quitting does nothing.
    a.cycle();
    assert_eq!(a.file(SYNC_DOC), doc);
    a.engine.resume_after_quit();
    a.cycle();
    assert_ne!(a.file(SYNC_DOC), doc);
}

#[test]
fn turning_a_space_off_retires_it_and_turning_it_on_links_it_again() {
    let root = tempfile::tempdir().unwrap();
    let (mut a, _, _) = pair(root.path());
    a.engine.set_profile("default", false);
    assert_eq!(a.ui().profiles["default"].retire, Some(true));
    a.cycle();
    assert_eq!(a.ui().profiles["default"].retire, None);
    assert!(!a.ui().profiles["default"].enabled);
    a.engine.set_profile("default", true);
    assert!(a.ui().profiles["default"].enabled);
}

#[test]
fn with_the_relay_on_the_chain_is_mirrored_and_a_phone_code_is_looked_up() {
    let root = tempfile::tempdir().unwrap();
    let relay = Arc::new(StandInRelay::default());
    let folder = root.path().join("Bay Sync").to_string_lossy().into_owned();
    let mut a = Device::with_relay(root.path(), "A", Some(relay.clone()));
    assert!(a.ui().relay_available);
    a.engine.turn_on(&folder).unwrap();
    a.engine.set_relay(true);
    a.cycle();
    assert_eq!(a.ui().status, SyncStatus::Updated);
    let mirrored = SyncDoc::parse(Some(&a.file(SYNC_DOC)))
        .unwrap()
        .mirror
        .unwrap();
    assert!(mirrored.values().any(|files| !files.is_empty()));
    assert_eq!(
        a.engine.find_phone("ABCD-EFGH-JKLM").err(),
        Some(crate::Found::NotFound)
    );
    *relay.offline.lock().unwrap() = true;
    assert_eq!(
        a.engine.find_phone("ABCD-EFGH-JKLM").err(),
        Some(crate::Found::Offline)
    );
}

#[test]
fn a_test_instance_cant_use_icloud_drive() {
    let root = tempfile::tempdir().unwrap();
    let mut a = Device::new(root.path(), "A");
    let icloud = root
        .path()
        .join("Library/Mobile Documents/com~apple~CloudDocs/Bay Sync");
    assert!(a.engine.turn_on(&icloud.to_string_lossy()).is_err());
    assert!(!icloud.exists());
    assert!(a.keys.keys.lock().unwrap().is_empty());
}

#[test]
fn quitting_locked_sync_preserves_unreadable_state_and_journal_paths() {
    for broken in [STATE_FILE, JOURNAL_FILE] {
        let root = tempfile::tempdir().unwrap();
        let (mut a, _, _) = pair(root.path());
        let saved_state = a.file(STATE_FILE);
        let saved_journal = a.file(JOURNAL_FILE);
        let saved_metadata = a.file(SYNC_DOC);
        let path = a.data.join(broken);
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("keep"), "preserve").unwrap();
        assert!(!a.restart(root.path()));
        assert_eq!(a.ui().status, SyncStatus::Locked);
        assert!(a.engine.recovery_words().is_none());
        assert!(a.engine.entropy().is_none());

        a.engine.prepare_quit().unwrap();

        assert_eq!(
            std::fs::read_to_string(path.join("keep")).unwrap(),
            "preserve"
        );
        if broken != STATE_FILE {
            assert_eq!(a.file(STATE_FILE), saved_state);
        }
        if broken != JOURNAL_FILE {
            assert_eq!(a.file(JOURNAL_FILE), saved_journal);
        }
        assert_eq!(a.file(SYNC_DOC), saved_metadata);
    }
}

#[test]
fn a_phone_joins_by_comparing_digits_and_receives_the_same_chain_key() {
    use bay_core::sync::pairing::{Poll, Waiting};
    use futures::executor::block_on;
    let root = tempfile::tempdir().unwrap();
    let relay = Arc::new(StandInRelay::default());
    let folder = root.path().join("Bay Sync").to_string_lossy().into_owned();
    let mut device = Device::with_relay(root.path(), "A", Some(relay.clone()));
    device.engine.turn_on(&folder).unwrap();
    let phone = block_on(Waiting::start(relay.relay())).unwrap();

    let joining = device.engine.find_phone(&phone.code).unwrap();
    assert_eq!(joining.digits, phone.digits);
    assert!(device.engine.let_phone_in(&joining));
    assert!(device.ui().relay);
    match block_on(phone.poll()).unwrap() {
        Poll::Joined(entropy) => assert_eq!(Some(*entropy), device.engine.entropy()),
        other => panic!("phone did not join: {other:?}"),
    }
}

#[test]
fn keyring_errors_preserve_state_and_are_distinct_from_a_missing_key() {
    for (error, message) in [
        (SecretError::Locked, KEYRING_LOCKED),
        (SecretError::Unavailable, KEYRING_UNAVAILABLE),
    ] {
        let root = tempfile::tempdir().unwrap();
        let (mut a, _, _) = pair(root.path());
        let saved_doc = a.file(SYNC_DOC);
        let saved_state = a.file(STATE_FILE);
        let saved_journal = a.file(JOURNAL_FILE);
        let saved_keys = a.keys.keys.lock().unwrap().clone();
        assert!(!saved_keys.is_empty());

        *a.keys.load_error.lock().unwrap() = Some(error);
        assert!(!a.restart(root.path()));
        assert_eq!(a.ui().status, SyncStatus::Locked);
        assert_eq!(a.ui().error.as_deref(), Some(message));
        assert_ne!(a.ui().error.as_deref(), Some(LOCKED));

        a.engine.save();
        a.cycle();
        a.engine.prepare_quit().unwrap();
        assert_eq!(a.file(SYNC_DOC), saved_doc);
        assert_eq!(a.file(STATE_FILE), saved_state);
        assert_eq!(a.file(JOURNAL_FILE), saved_journal);
        assert_eq!(*a.keys.keys.lock().unwrap(), saved_keys);
        assert!(a.keys.deletes.lock().unwrap().is_empty());

        // Once the store becomes available again, sync resumes cleanly.
        *a.keys.load_error.lock().unwrap() = None;
        assert!(a.restart(root.path()));
        assert_eq!(a.ui().status, SyncStatus::Starting);
        a.cycle();
        assert_eq!(a.ui().status, SyncStatus::Updated);
        assert_eq!(a.ui().devices.len(), 2);
    }
}

#[test]
fn an_invalid_stored_key_locks_for_recovery_without_overwriting_state() {
    let root = tempfile::tempdir().unwrap();
    let (mut a, _, _) = pair(root.path());
    let saved_state = a.file(STATE_FILE);

    *a.keys.load_error.lock().unwrap() = Some(SecretError::Invalid);
    assert!(!a.restart(root.path()));
    assert_eq!(a.ui().status, SyncStatus::Locked);
    assert_eq!(a.ui().error.as_deref(), Some(LOCKED));
    a.engine.save();
    assert_eq!(a.file(STATE_FILE), saved_state);
}

#[test]
fn paired_tab_search_only_finds_public_pages_and_drops_a_departing_peer() {
    use bay_core::sync::tab_search::tab_matches;
    use bay_state::store::CreateWindow;
    let root = tempfile::tempdir().unwrap();
    let (mut a, mut b, _) = pair(root.path());
    b.host.with(|browser| {
        for (url, incognito) in [
            ("https://reading.example/chapter", false),
            ("https://reading.example/secret", true),
        ] {
            browser.create_window(CreateWindow {
                url: Some(url.into()),
                incognito,
                ..Default::default()
            });
        }
    });
    b.cycle();
    a.cycle();
    let matches = |device: &Device| {
        let ui = device.ui();
        ui.remote_tabs
            .values()
            .flat_map(|tabs| tab_matches(tabs, "reading.example", device.host.now(), true))
            .collect::<Vec<_>>()
    };
    let rows = matches(&a);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].url, "https://reading.example/chapter");
    assert_eq!(rows[0].sources[0].name, "B");
    b.engine.stop(false, true);
    a.cycle();
    assert!(matches(&a).is_empty());
}

#[test]
fn phone_admission_retries_after_losing_connectivity() {
    use bay_core::sync::pairing::Waiting;
    use futures::executor::block_on;
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("device");
    std::fs::create_dir_all(&data).unwrap();
    let relay = Arc::new(StandInRelay::default());
    let handle = crate::start(
        TestHost::new("A"),
        setup(
            root.path(),
            &data,
            Arc::new(MemoryKeys::default()),
            Some(relay.clone()),
        ),
    );
    block_on(handle.turn_on(&root.path().join("Bay Sync").to_string_lossy()))
        .unwrap()
        .unwrap();
    let phone = block_on(Waiting::start(relay.relay())).unwrap();
    assert_eq!(
        block_on(handle.find_phone(&phone.code)).unwrap().unwrap(),
        phone.digits
    );
    *relay.offline.lock().unwrap() = true;
    assert!(!block_on(handle.let_phone_in()).unwrap());
    *relay.offline.lock().unwrap() = false;
    assert!(block_on(handle.let_phone_in()).unwrap());
    assert!(!block_on(handle.let_phone_in()).unwrap());
    handle.close();
}

#[derive(Default)]
struct UnreliableRelay {
    relay: StandInRelay,
    puts: Mutex<Vec<String>>,
    fail_after_accepting: Mutex<Option<bool>>,
}

#[async_trait::async_trait]
impl HttpClient for UnreliableRelay {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, HttpError> {
        if request.method == "PUT" {
            self.puts
                .lock()
                .unwrap()
                .push(request.url.rsplit('/').next().unwrap().to_owned());
            let failure = *self.fail_after_accepting.lock().unwrap();
            if let Some(accepted) = failure {
                if accepted {
                    self.relay.send(request).await?;
                }
                return Err(HttpError::Offline {
                    reason: "connection dropped".into(),
                });
            }
        }
        self.relay.send(request).await
    }
}

#[test]
fn relay_cannot_publish_before_the_journal_write_succeeds() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("Bay Sync");
    let http = Arc::new(UnreliableRelay::default());
    let relay = Relay::new("https://relay.test", http.clone());
    let mut a = Device::new(root.path(), "A");
    a.engine.turn_on(&folder.to_string_lossy()).unwrap();
    assert!(a.restart_with_relay(root.path(), Some(relay)));
    a.engine.set_relay(true);
    a.cycle();
    a.cycle();
    http.puts.lock().unwrap().clear();
    let path = a.data.join(JOURNAL_FILE);
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    a.host
        .with(|b| b.update_settings([("searchEngine".into(), json!("duckduckgo"))]));
    for _ in 0..2 {
        assert!(a.engine.cycle(false).is_err());
        assert!(http.puts.lock().unwrap().is_empty());
    }
    std::fs::remove_dir(&path).unwrap();
    a.cycle();
    assert_eq!(http.puts.lock().unwrap().len(), 1);
}

#[test]
fn relay_retries_one_durable_name_per_edit_across_crash_quit_and_restart() {
    use bay_core::sync::scope::LogFile;
    use bay_core::sync::transport::{RelayTransport, Transport};
    use bay_sync::SyncKeys;
    use futures::executor::block_on;
    use std::collections::HashSet;

    for (accepted, second_edit) in [(false, false), (true, false), (false, true), (true, true)] {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("Bay Sync");
        let http = Arc::new(UnreliableRelay::default());
        let relay = Relay::new("https://relay.test", http.clone());
        let mut a = Device::new(root.path(), "A");
        a.engine.turn_on(&folder.to_string_lossy()).unwrap();
        a.cycle();
        a.cycle();
        assert!(a.restart_with_relay(root.path(), Some(relay.clone())));
        a.engine.set_relay(true);
        a.cycle();
        let keys = Arc::new(SyncKeys::new(a.engine.entropy().unwrap()));
        let vault = crate::Vault::new(&folder, keys.clone());
        let remote = RelayTransport::new(keys.clone(), relay.clone());
        let before = vault.read("app", &[]).unwrap().present;
        let initial_version = block_on(remote.state()).unwrap().unwrap().version;
        let saved_doc = a.file(SYNC_DOC);
        let saved_state = a.file(STATE_FILE);
        http.puts.lock().unwrap().clear();
        *http.fail_after_accepting.lock().unwrap() = Some(accepted);
        a.host
            .with(|b| b.update_settings([("searchEngine".into(), json!("duckduckgo"))]));
        assert!(a.engine.cycle(false).is_err());
        let first = http.puts.lock().unwrap()[0].clone();
        let file = folder
            .join(&keys.chain_tag)
            .join(keys.scope_tag("app"))
            .join(format!("{first}.nns"));
        let sealed = std::fs::read(&file).unwrap();

        // Simulate termination immediately after the PUT, before metadata or state could be saved.
        std::fs::write(a.data.join(SYNC_DOC), saved_doc).unwrap();
        std::fs::write(a.data.join(STATE_FILE), saved_state).unwrap();
        assert!(a.restart_with_relay(root.path(), Some(relay.clone())));
        for i in 0..20 {
            let before_retry = (a.file(STATE_FILE), a.file(JOURNAL_FILE));
            if second_edit && i == 5 {
                a.host
                    .with(|b| b.update_settings([("searchEngine".into(), json!("bing"))]));
            }
            assert!(a.engine.cycle(false).is_err());
            assert_eq!(a.ui().status, SyncStatus::Stalled);
            // Each seal uses a new nonce, so unchanged ciphertext rules out another state write.
            if i != 0 && i != 11 && !(second_edit && i == 5) {
                assert!(before_retry == (a.file(STATE_FILE), a.file(JOURNAL_FILE)));
            }
            if i == 10 {
                a.engine.prepare_quit().unwrap();
                assert!(a.restart_with_relay(root.path(), Some(relay.clone())));
            }
        }
        assert_eq!(vault.read("app", &before).unwrap().files.len(), 1);
        assert!(std::fs::read(&file).unwrap() == sealed);
        assert!(http.puts.lock().unwrap().iter().all(|id| id == &first));
        assert!(!a.file(JOURNAL_FILE).is_empty());
        http.puts.lock().unwrap().clear();
        *http.fail_after_accepting.lock().unwrap() = None;
        assert!(a.restart_with_relay(root.path(), Some(relay)));
        a.cycle();
        a.cycle();
        let puts = http.puts.lock().unwrap().clone();
        let expected = if second_edit { 2 } else { 1 };
        assert_eq!(puts.len(), expected);
        assert_eq!(puts[0], first);
        assert_eq!(puts.iter().collect::<HashSet<_>>().len(), expected);
        assert_eq!(
            block_on(remote.state()).unwrap().unwrap().version,
            initial_version + expected as u64
        );
        assert!(a.file(JOURNAL_FILE).is_empty());
        let remote_logs: HashMap<_, _> = block_on(remote.read("app", &before))
            .unwrap()
            .files
            .into_iter()
            .collect();
        let local_logs: HashMap<_, _> = vault
            .read("app", &before)
            .unwrap()
            .files
            .into_iter()
            .collect();
        assert_eq!(remote_logs, local_logs);
        assert_eq!(remote_logs.len(), expected);
        let logs: Vec<_> = puts
            .iter()
            .map(|id| {
                let payload = &remote_logs[id];
                assert!(!payload.contains("\"fileId\""));
                serde_json::from_str::<LogFile>(payload).unwrap()
            })
            .collect();
        assert_eq!(logs[0].ops[0].v, Some(json!({"v":"duckduckgo"})));
        if second_edit {
            assert_eq!(logs[1].seq, logs[0].seq + 1);
            assert_eq!(logs[1].ops[0].v, Some(json!({"v":"bing"})));
        }
    }
}

#[test]
fn recovery_reads_bypass_a_blocked_relay_but_never_a_queued_stop() {
    use futures::executor::block_on;
    use std::sync::mpsc;
    use std::time::Duration;

    struct BlockOnce {
        relay: StandInRelay,
        entered: mpsc::Sender<()>,
        release: Mutex<Option<mpsc::Receiver<()>>>,
    }

    #[async_trait::async_trait]
    impl HttpClient for BlockOnce {
        async fn send(&self, request: HttpRequest) -> Result<HttpResponse, HttpError> {
            if let Some(release) = self.release.lock().unwrap().take() {
                self.entered.send(()).unwrap();
                release.recv_timeout(Duration::from_secs(10)).unwrap();
            }
            self.relay.send(request).await
        }
    }

    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("A");
    std::fs::create_dir_all(&data).unwrap();
    let mut config = setup(root.path(), &data, Arc::new(MemoryKeys::default()), None);
    let (entered, blocked) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    config.relay = Some(Relay::new(
        "https://relay.test",
        Arc::new(BlockOnce {
            relay: StandInRelay::default(),
            entered,
            release: Mutex::new(Some(wait)),
        }),
    ));
    let handle = crate::start(TestHost::new("A"), config);
    let folder = root.path().join("Bay Sync");
    block_on(handle.turn_on(&folder.to_string_lossy()))
        .unwrap()
        .unwrap();
    let words = block_on(handle.recovery_words()).unwrap().unwrap();
    let key = block_on(handle.entropy()).unwrap().unwrap();
    assert!(bay_sync::phrase_words(&key) == words);
    handle.set_relay(true);
    blocked.recv_timeout(Duration::from_secs(10)).unwrap();
    // Both answers must already be ready while the worker is still blocked inside send().
    assert!(handle.recovery_words().try_recv().unwrap() == Some(Some(words)));
    assert!(handle.entropy().try_recv().unwrap() == Some(Some(key)));
    let stopped = handle.stop(false);
    let mut after_stop = handle.clone().recovery_words();
    assert!(after_stop.try_recv().unwrap().is_none());
    release.send(()).unwrap();
    block_on(stopped).unwrap();
    assert!(block_on(after_stop).unwrap().is_none());
    assert!(block_on(handle.entropy()).unwrap().is_none());
    block_on(handle.turn_on(&folder.to_string_lossy()))
        .unwrap()
        .unwrap();
    assert!(block_on(handle.entropy()).unwrap().unwrap() != key);
    block_on(handle.prepare_quit()).unwrap().unwrap();
    assert!(block_on(handle.recovery_words()).unwrap().is_none());
    handle.resume_after_quit();
    let current = block_on(handle.entropy()).unwrap().unwrap();
    block_on(handle.sync_now()).unwrap();
    crate::Vault::new(&folder, Arc::new(bay_sync::SyncKeys::new(current)))
        .delete_chain()
        .unwrap();
    block_on(handle.sync_now()).unwrap();
    assert_eq!(handle.ui().status, SyncStatus::Reset);
    assert!(block_on(handle.recovery_words()).unwrap().is_none());
    handle.close();
    assert!(block_on(handle.entropy()).is_err());
}
