//! The phone's sync against a stand-in computer on one chain. `fixtures/phone-sync.json` is what the former TypeScript
//! phone app ended with; the Rust phone
//! must end the same: the same spaces, bookmarks, history and pins, and the same records on the computer.

use std::sync::{Arc, Mutex};

use indexmap::{IndexMap, IndexSet};
use serde_json::{Value, json};

use super::adapters::StoreAccess;
use super::engine::{CycleDeps, SyncDoc, remote_tabs, run_cycle, synced_devices};
use crate::store::model::{HISTORY_LIMIT, create_tab, initial_browser_data, reduce};
use crate::store::{Action, BrowserData, BrowserPreferences};
use crate::sync::hlc::Clock;
use crate::sync::scope::{Adapter, Extraction, ScopeOptions, ScopeState, sync_scope, visible};
use crate::sync::transport::{Listing, Transport, TransportError};

struct MemStore(Mutex<BrowserData>);

impl StoreAccess for MemStore {
    fn data(&self) -> BrowserData {
        self.0.lock().unwrap().clone()
    }

    fn ready(&self) -> bool {
        true
    }

    fn reading_percent(&self, tab: &str, _url: &str) -> i32 {
        assert_ne!(
            tab, "private",
            "private tabs never enter the sync projection"
        );
        if tab == "article" { 54 } else { 0 }
    }

    fn dispatch(&self, action: Action) {
        let mut data = self.0.lock().unwrap();
        if let Some(next) = reduce(&data, &action) {
            *data = next;
        }
    }
}

/// One chain's files in memory, as the relay keeps them.
#[derive(Default)]
struct Chain {
    files: Mutex<IndexMap<String, String>>,
    counter: Mutex<u64>,
}

#[async_trait::async_trait]
impl Transport for Chain {
    async fn write(&self, scope: &str, payload: &str) -> Result<String, TransportError> {
        let mut counter = self.counter.lock().unwrap();
        *counter += 1;
        let id = format!("f{counter}");
        self.files
            .lock()
            .unwrap()
            .insert(format!("{scope}/{id}"), payload.into());
        Ok(id)
    }

    async fn read(&self, scope: &str, known: &[String]) -> Result<Listing, TransportError> {
        let mut listing = Listing::default();
        for (name, payload) in self.files.lock().unwrap().iter() {
            let Some(id) = name.strip_prefix(&format!("{scope}/")) else {
                continue;
            };
            listing.present.push(id.into());
            if !known.iter().any(|known| known == id) {
                listing.files.push((id.into(), payload.clone()));
            }
        }
        Ok(listing)
    }

    async fn remove(&self, scope: &str, ids: &[String]) -> Result<(), TransportError> {
        let mut files = self.files.lock().unwrap();
        for id in ids {
            files.shift_remove(&format!("{scope}/{id}"));
        }
        Ok(())
    }
}

/// A computer adapter: fixed records under a prefix, never applying anything.
struct Fixed {
    prefix: String,
    values: IndexMap<String, Value>,
}

impl Adapter for Fixed {
    fn prefix(&self) -> &str {
        &self.prefix
    }

    fn extract(&mut self, _base: &dyn Fn(&str) -> Option<Value>) -> Option<Extraction> {
        let values: IndexMap<String, Value> = self
            .values
            .iter()
            .filter(|(key, _)| key.starts_with(&self.prefix))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let all: Vec<String> = self.values.keys().cloned().collect();
        Some(Extraction {
            values,
            ignore: Some(Box::new(move |key: &str, _: Option<&Value>| {
                !all.iter().any(|known| known == key)
            })),
        })
    }

    fn apply(
        &mut self,
        _visible: &IndexMap<String, Value>,
        _changed: &IndexSet<String>,
        _base: &dyn Fn(&str) -> Option<Value>,
    ) -> bool {
        true
    }
}

struct Computer {
    now: i64,
    scopes: IndexMap<String, IndexMap<String, Value>>,
    states: IndexMap<String, ScopeState>,
    clock: Clock,
}

impl Computer {
    fn new() -> Self {
        let fixture: Value =
            serde_json::from_str(include_str!("../../../fixtures/phone-sync-computer.json"))
                .unwrap();
        let now = fixture["now"].as_i64().unwrap();
        let scopes = fixture["scopes"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(scope, records)| {
                (
                    scope.clone(),
                    records
                        .as_object()
                        .unwrap()
                        .iter()
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect(),
                )
            })
            .collect();
        Self {
            now,
            scopes,
            states: IndexMap::new(),
            clock: Clock::new("mac", None, Box::new(move || now)),
        }
    }

    fn sync(&mut self, chain: &Chain) {
        for (scope, values) in self.scopes.clone() {
            let prefixes: IndexSet<String> = values
                .keys()
                .map(|key| key[..=key.find(':').unwrap()].to_owned())
                .collect();
            let mut adapters: Vec<Box<dyn Adapter>> = prefixes
                .into_iter()
                .map(|prefix| {
                    Box::new(Fixed {
                        prefix,
                        values: values.clone(),
                    }) as Box<dyn Adapter>
                })
                .collect();
            let state = self.states.entry(scope.clone()).or_default();
            pollster::block_on(sync_scope(
                &scope,
                state,
                chain,
                &mut adapters,
                &mut self.clock,
                "mac",
                &ScopeOptions::default(),
            ))
            .unwrap();
        }
    }

    fn sees(&self) -> Value {
        Value::Object(
            self.states
                .iter()
                .map(|(scope, state)| {
                    (
                        scope.clone(),
                        Value::Object(visible(state, "").into_iter().collect()),
                    )
                })
                .collect(),
        )
    }
}

fn phone(now: i64) -> Arc<MemStore> {
    let tab = crate::store::BrowserTab {
        url: "https://phone.example/".into(),
        title: "On the phone".into(),
        ..create_tab("phone-tab", now, "", false, "personal")
    };
    let data = initial_browser_data(tab, BrowserPreferences::default());
    let store = Arc::new(MemStore(Mutex::new(data)));
    store.dispatch(Action::Visit {
        space_id: "personal".into(),
        url: "https://phone.example/".into(),
        title: "On the phone".into(),
        favicon: None,
        now: now - 1000,
    });
    store
}

fn deps(chain: &Arc<Chain>, store: &Arc<MemStore>, now: i64) -> CycleDeps {
    CycleDeps {
        transport: chain.clone(),
        device_name: "Krish's iPhone".into(),
        store: store.clone(),
        bar_title: "Bookmarks bar".into(),
        history_limit: HISTORY_LIMIT,
        save: Arc::new(|_, _| Ok(())),
        new_sync_id: Arc::new(|| "phone-space".into()),
        now: Arc::new(move || now),
    }
}

fn synced_pair() -> (Arc<Chain>, Computer, Arc<MemStore>, CycleDeps, SyncDoc) {
    let chain = Arc::new(Chain::default());
    let mut mac = Computer::new();
    let store = phone(mac.now);
    let deps = deps(&chain, &store, mac.now);
    let mut doc = SyncDoc::new("phone");

    mac.sync(&chain);
    pollster::block_on(run_cycle(&mut doc, &deps, false)).unwrap();
    pollster::block_on(run_cycle(&mut doc, &deps, false)).unwrap();
    (chain, mac, store, deps, doc)
}

#[test]
fn the_rust_phone_syncs_with_a_computer_as_the_typescript_one_does() {
    let vector: Value =
        serde_json::from_str(include_str!("../../../fixtures/phone-sync.json")).unwrap();
    let (chain, mut mac, store, deps, mut doc) = synced_pair();
    store.dispatch(Action::PinSite {
        tab_id: "phone-tab".into(),
        pin_id: "phone-pin".into(),
        kind: crate::store::PinKind::Essential,
        folder_id: None,
    });
    pollster::block_on(run_cycle(&mut doc, &deps, false)).unwrap();
    mac.sync(&chain);

    let data = store.data();
    let phone = &vector["phone"];
    assert_eq!(
        serde_json::to_value(&data.spaces).unwrap(),
        phone["spaces"],
        "spaces"
    );
    assert_eq!(
        serde_json::to_value(&data.bookmarks).unwrap(),
        phone["bookmarks"],
        "bookmarks"
    );
    assert_eq!(
        serde_json::to_value(&data.history).unwrap(),
        phone["history"],
        "history"
    );
    assert_eq!(
        serde_json::to_value(&data.pinned_sites).unwrap(),
        phone["pinnedSites"],
        "pins"
    );
    assert_eq!(
        serde_json::to_value(&data.folders).unwrap(),
        phone["folders"],
        "folders"
    );
    assert_eq!(
        serde_json::to_value(&doc.spaces).unwrap(),
        phone["links"],
        "links"
    );
    assert_eq!(json!(doc.profile), phone["profile"], "profile");
    assert_eq!(
        mac.sees(),
        vector["computerSees"],
        "what the computer reads"
    );

    // What Settings › Sync shows.
    let devices: Vec<(String, bool)> = synced_devices(&doc)
        .into_iter()
        .map(|device| (device.name, device.current))
        .collect();
    assert_eq!(
        devices,
        [
            ("Krish's iPhone".to_owned(), true),
            ("Krish's MacBook".to_owned(), false)
        ]
    );
    let tabs = remote_tabs(&doc);
    assert_eq!(tabs.len(), 1);
    assert_eq!(
        (tabs[0].name.as_str(), tabs[0].tabs[0].url.as_str()),
        ("Krish's MacBook", "https://bay.example/")
    );
}

#[test]
fn a_phone_leaving_the_chain_takes_its_name_and_tabs_with_it() {
    let (chain, mut mac, _, deps, mut doc) = synced_pair();
    mac.sync(&chain);
    assert!(mac.sees()["app"].get("dev:phone").is_some());
    pollster::block_on(run_cycle(&mut doc, &deps, true)).unwrap();
    mac.sync(&chain);
    assert!(mac.sees()["app"].get("dev:phone").is_none());
    assert!(mac.sees()["p:personal"].get("tabs:phone").is_none());
}

#[test]
fn only_public_tabs_in_the_active_profile_carry_reading_progress() {
    use super::adapters::DeviceTabsAdapter;
    let store = phone(100);
    store.dispatch(Action::SyncSpaces {
        added: vec![crate::store::BrowserSpace {
            id: "work".into(),
            name: "Work".into(),
            color: crate::store::SpaceColor::Violet,
            icon: None,
        }],
        changed: vec![],
    });
    for tab in [
        create_tab(
            "article",
            200,
            "https://example.test/post",
            false,
            "personal",
        ),
        create_tab(
            "private",
            300,
            "https://example.test/secret",
            true,
            "personal",
        ),
        create_tab("work", 400, "https://example.test/work", false, "work"),
    ] {
        store.dispatch(Action::NewTab {
            tab,
            background: true,
        });
    }
    let mut adapter = DeviceTabsAdapter {
        key: "tabs:phone".into(),
        name: "Phone".into(),
        space_id: "personal".into(),
        store,
    };
    let values = adapter.extract(&|_| None).unwrap().values;
    assert_eq!(
        values["tabs:phone"]["tabs"],
        json!([
            {"u": "https://example.test/post", "t": "", "at": 200, "r": 54},
            {"u": "https://phone.example/", "t": "On the phone", "at": 100},
        ])
    );
}

/// Removing rows from the Library and undoing it, with a cycle after each: the computer loses them, then has them again.
#[test]
fn a_removal_and_its_undo_reach_the_computer() {
    use crate::store::ListedKind;
    use crate::store::removal::Taken;

    let (chain, mut mac, store, deps, mut doc) = synced_pair();
    mac.sync(&chain);

    let before = store.data();
    let everything = mac.sees();
    let listed = |kind| -> Vec<String> {
        match kind {
            ListedKind::History => before.history.iter().map(|page| page.url.clone()).collect(),
            _ => before.bookmarks["personal"].keys().cloned().collect(),
        }
    };
    for kind in [ListedKind::Bookmarks, ListedKind::History] {
        let ids = listed(kind);
        let taken = {
            let mut data = store.0.lock().unwrap();
            Taken::take(&mut data, kind, "personal", &ids).unwrap()
        };
        pollster::block_on(run_cycle(&mut doc, &deps, false)).unwrap();
        let gone = store.data();
        match kind {
            ListedKind::History => assert!(gone.history.is_empty()),
            _ => assert_eq!(gone.bookmarks["personal"].len(), 1),
        }
        assert!(taken.put_back(&mut store.0.lock().unwrap()));
        for _ in 0..2 {
            pollster::block_on(run_cycle(&mut doc, &deps, false)).unwrap();
        }
        assert_eq!(store.data().bookmarks, before.bookmarks);
        assert_eq!(store.data().history, before.history);
    }
    let keys = |seen: &Value| -> std::collections::BTreeSet<String> {
        seen.as_object()
            .unwrap()
            .values()
            .flat_map(|records| records.as_object().unwrap().keys().cloned())
            .filter(|key| key.starts_with("bm:") || key.starts_with("h:"))
            .collect()
    };
    // The stand-in computer publishes its own records again on its next sync, so read the chain with a new one.
    let mut other = Computer::new();
    other.scopes.values_mut().for_each(IndexMap::clear);
    other.sync(&chain);
    assert!(keys(&everything).len() > 4);
    assert_eq!(keys(&other.sees()), keys(&everything));
}

#[test]
fn phone_idle_cycles_skip_disk_saves_while_updating_last_synced_at_and_catching_edits() {
    use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};

    let chain = Arc::new(Chain::default());
    let mut mac = Computer::new();
    let store = phone(mac.now);
    let saves = Arc::new(AtomicUsize::new(0));
    let saves_c = saves.clone();
    let clock_now = Arc::new(AtomicI64::new(mac.now));
    let clock_now_c = clock_now.clone();
    let deps = CycleDeps {
        save: Arc::new(move |_, _| {
            saves_c.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }),
        now: Arc::new(move || clock_now_c.load(Ordering::SeqCst)),
        ..deps(&chain, &store, mac.now)
    };
    let mut doc = SyncDoc::new("phone");

    mac.sync(&chain);
    pollster::block_on(run_cycle(&mut doc, &deps, false)).unwrap();
    pollster::block_on(run_cycle(&mut doc, &deps, false)).unwrap();
    assert!(saves.load(Ordering::SeqCst) > 0);

    // Idle cycles with advancing clock must NOT write sync/state.json, yet update in-memory last_synced_at.
    saves.store(0, Ordering::SeqCst);
    clock_now.store(mac.now + 15_000, Ordering::SeqCst);
    pollster::block_on(run_cycle(&mut doc, &deps, false)).unwrap();
    assert_eq!(saves.load(Ordering::SeqCst), 0);
    assert_eq!(doc.last_synced_at, Some(mac.now + 15_000));

    // A new local visit MUST save and propagate to the computer.
    store.dispatch(Action::Visit {
        space_id: "personal".into(),
        url: "https://fresh-from-phone.example/".into(),
        title: "Fresh".into(),
        favicon: None,
        now: mac.now + 15_000,
    });
    pollster::block_on(run_cycle(&mut doc, &deps, false)).unwrap();
    assert!(saves.load(Ordering::SeqCst) > 0);
    mac.sync(&chain);
    assert!(
        mac.sees()["p:personal"]
            .get("h:https://fresh-from-phone.example/")
            .is_some()
    );
}

#[test]
fn phone_transport_failure_mid_cycle_preserves_doc_and_recovers_on_retry() {
    use crate::sync::http::RelayError;
    use std::sync::atomic::{AtomicBool, Ordering};

    struct FlakyTransport {
        inner: Arc<Chain>,
        fail_reads: AtomicBool,
    }

    #[async_trait::async_trait]
    impl Transport for FlakyTransport {
        async fn write(&self, scope: &str, payload: &str) -> Result<String, TransportError> {
            self.inner.write(scope, payload).await
        }
        async fn read(&self, scope: &str, known: &[String]) -> Result<Listing, TransportError> {
            if self.fail_reads.load(Ordering::SeqCst) {
                return Err(RelayError::Offline.into());
            }
            self.inner.read(scope, known).await
        }
        async fn remove(&self, scope: &str, ids: &[String]) -> Result<(), TransportError> {
            self.inner.remove(scope, ids).await
        }
    }

    let chain = Arc::new(Chain::default());
    let flaky = Arc::new(FlakyTransport {
        inner: chain.clone(),
        fail_reads: AtomicBool::new(false),
    });
    let mut mac = Computer::new();
    let store = phone(mac.now);
    let deps = CycleDeps {
        transport: flaky.clone(),
        ..deps(&chain, &store, mac.now)
    };
    let mut doc = SyncDoc::new("phone");
    mac.sync(&chain);
    pollster::block_on(run_cycle(&mut doc, &deps, false)).unwrap();
    pollster::block_on(run_cycle(&mut doc, &deps, false)).unwrap();
    let scopes_before = doc.scopes.len();
    assert!(scopes_before >= 2);

    // Fail mid-cycle: DocGuard must restore all scopes cleanly (no empty/lost SyncDoc).
    flaky.fail_reads.store(true, Ordering::SeqCst);
    assert!(pollster::block_on(run_cycle(&mut doc, &deps, false)).is_err());
    assert_eq!(doc.scopes.len(), scopes_before);
    assert_eq!(doc.device_id, "phone");

    // Retry succeeds after transport recovers.
    flaky.fail_reads.store(false, Ordering::SeqCst);
    pollster::block_on(run_cycle(&mut doc, &deps, false)).unwrap();
    assert_eq!(doc.scopes.len(), scopes_before);
}

#[test]
fn personal_tracks_the_default_across_reorder_rename_and_restart() {
    for work_first in [false, true] {
        let chain = Arc::new(Chain::default());
        let mut mac = Computer::new();
        let store = phone(mac.now);
        store.dispatch(Action::CreateSpace {
            space: crate::store::BrowserSpace {
                id: "local-work".into(),
                name: "Work".into(),
                color: crate::store::SpaceColor::Violet,
                icon: None,
            },
            blank_tab: create_tab(
                "work-tab",
                mac.now,
                "https://work.example/",
                false,
                "local-work",
            ),
        });
        store.dispatch(Action::RenameSpace {
            id: "personal".into(),
            name: "Home".into(),
        });
        if work_first {
            store.dispatch(Action::ReorderSpace {
                id: "local-work".into(),
                to: 0,
            });
        }
        let deps = deps(&chain, &store, mac.now);
        let mut doc = SyncDoc::new("phone");
        mac.sync(&chain);
        for _ in 0..2 {
            pollster::block_on(run_cycle(&mut doc, &deps, false)).unwrap();
        }
        let links = json!({"personal":"personal","local-work":"work"});
        assert_eq!(json!(doc.spaces), links);
        doc = serde_json::from_value(json!(doc)).unwrap();
        store.dispatch(Action::ReorderSpace {
            id: "local-work".into(),
            to: i64::from(work_first),
        });
        store.dispatch(Action::RenameSpace {
            id: "local-work".into(),
            name: "Office".into(),
        });
        pollster::block_on(run_cycle(&mut doc, &deps, false)).unwrap();
        mac.sync(&chain);
        assert_eq!(store.data().spaces.len(), 2);
        assert_eq!(json!(doc.spaces), links);
        let seen = mac.sees();
        assert_eq!(
            seen["p:personal"]["tabs:phone"]["tabs"],
            json!([{"u":"https://phone.example/","t":"On the phone","at":mac.now}])
        );
        assert_eq!(
            seen["p:work"]["tabs:phone"]["tabs"],
            json!([{"u":"https://work.example/","t":"","at":mac.now}])
        );
        assert_eq!(
            seen["p:personal"]["h:https://phone.example/"],
            json!({"t":"On the phone","n":1,"vt":[mac.now-1000]})
        );
        assert!(seen["p:work"].get("h:https://phone.example/").is_none());
        assert!(
            store
                .data()
                .pinned_sites
                .iter()
                .any(|p| p.space_id == "local-work" && p.url == "https://mail.example/")
        );
    }
}

#[test]
fn join_waits_for_a_default_and_conflicting_links_are_preserved() {
    let chain = Arc::new(Chain::default());
    let mut mac = Computer::new();
    mac.scopes["app"].shift_remove("prof:personal");
    mac.sync(&chain);
    let store = phone(mac.now);
    let deps = deps(&chain, &store, mac.now);
    let mut doc = SyncDoc::new("phone");
    pollster::block_on(run_cycle(&mut doc, &deps, false)).unwrap();
    assert!(doc.profile.is_none() && doc.spaces.is_none());
    assert_eq!(store.data().spaces.len(), 1);
    doc.profile = Some("remote-default".into());
    doc.spaces = Some(IndexMap::new());
    assert_eq!(
        super::engine::space_profile(&doc, "personal"),
        doc.profile.as_ref()
    );
    doc.spaces = Some(IndexMap::from([
        ("work".into(), "remote-default".into()),
        ("personal".into(), "other".into()),
    ]));
    let saved = doc.clone();
    assert!(matches!(
        pollster::block_on(run_cycle(&mut doc, &deps, false)),
        Err(crate::sync::scope::ScopeError::InvalidSpaceLinks)
    ));
    assert_eq!(doc, saved);
    assert!(super::engine::space_profile(&doc, "work").is_none());
}

#[test]
fn phone_preserves_desktop_records_it_cannot_store() {
    let chain = Arc::new(Chain::default());
    let mut mac = Computer::new();
    let store = phone(mac.now);
    let deps = deps(&chain, &store, mac.now);
    let mut doc = SyncDoc::new("phone");
    let desktop = &mut mac.scopes["p:personal"];
    desktop.clear();
    for i in 0..5001 {
        desktop.insert(
            format!("bm:{i}"),
            json!({
                "k":"u", "p":"other", "t":"Page", "a":1, "pos":format!("V{i:04}V"),
                "u":format!("https://example.com/{i}")
            }),
        );
    }
    desktop.insert(
        "h:file:///tmp/report.pdf".into(),
        json!({"t":"Report","n":1,"vt":[mac.now]}),
    );
    let expected = desktop.clone();
    mac.sync(&chain);
    for _ in 0..3 {
        pollster::block_on(run_cycle(&mut doc, &deps, false)).unwrap();
        doc = serde_json::from_slice(&serde_json::to_vec(&doc).unwrap()).unwrap();
    }
    assert_eq!(store.data().bookmarks["personal"].len(), 5000); // Includes root.
    mac.sync(&chain);
    let actual = mac.sees();
    let changed: Vec<_> = expected
        .iter()
        .filter(|(k, v)| actual["p:personal"][*k] != **v)
        .map(|(k, _)| k)
        .collect();
    assert!(changed.is_empty(), "{changed:?}");
}

#[test]
fn device_activity_uses_the_latest_scope() {
    let chain = Arc::new(Chain::default());
    let mut mac = Computer::new();
    mac.sync(&chain);
    let mut doc = SyncDoc::new("phone");
    pollster::block_on(run_cycle(
        &mut doc,
        &deps(&chain, &phone(mac.now), mac.now),
        false,
    ))
    .unwrap();
    for (scope, time) in [("app", 200), ("p:personal", 100), ("p:work", 300)] {
        doc.scopes[scope].seen.insert("mac".into(), time);
    }
    assert_eq!(
        synced_devices(&doc)
            .iter()
            .find(|d| d.id == "mac")
            .unwrap()
            .last_seen,
        Some(300)
    );
}

#[test]
fn a_phone_joins_sixty_thousand_records_and_keeps_syncing_the_next_space() {
    use crate::sync::hlc::format_hlc;
    use crate::sync::http::{HttpClient, HttpError, HttpRequest, HttpResponse};
    use crate::sync::scope::{LogFile, LogKind, Op};
    use crate::sync::stand_in::StandInRelay;
    use crate::sync::transport::RelayTransport;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    #[derive(Default)]
    struct Counting {
        inner: StandInRelay,
        gets: AtomicUsize,
        reads: AtomicUsize,
        puts: AtomicUsize,
        downloaded: AtomicUsize,
    }
    #[async_trait::async_trait]
    impl HttpClient for Counting {
        async fn send(&self, request: HttpRequest) -> Result<HttpResponse, HttpError> {
            if request.method == "GET" {
                self.gets.fetch_add(1, Relaxed);
            }
            if request.method == "PUT" {
                assert!(request.body.as_ref().unwrap().len() <= bay_sync_protocol::MAX_FILE);
                self.puts.fetch_add(1, Relaxed);
            }
            let read = request.url.ends_with("/read");
            let answer = self.inner.send(request).await?;
            if read {
                self.reads.fetch_add(1, Relaxed);
                self.downloaded.fetch_add(answer.body.len(), Relaxed);
            }
            Ok(answer)
        }
    }
    pollster::block_on(async {
        let (_, mac, _, mut deps, mut doc) = synced_pair();
        let net = Arc::new(Counting::default());
        let relay = Arc::new(RelayTransport::new(
            Arc::new(bay_sync::SyncKeys::new([37; 32])),
            crate::sync::http::Relay::new("https://relay.test", net.clone()),
        ));
        deps.transport = relay.clone();
        // Keep the two established space links, but join both data scopes from scratch.
        doc.scopes.shift_remove("p:personal");
        doc.scopes.shift_remove("p:work");
        let batch = |seq: i64, count: i64| {
            serde_json::to_string(&LogFile {
                v: 1,
                kind: LogKind::Log,
                device: "writer".into(),
                seq,
                at: mac.now,
                ops: (0..count)
                    .map(|i| Op {
                        k: format!("other:{seq:03}:{i:03}"),
                        h: format_hlc(mac.now, i as u64, "writer"),
                        v: Some(json!("v".repeat(128))),
                    })
                    .collect(),
            })
            .unwrap()
        };
        for seq in 1..=600 {
            relay.write("p:personal", &batch(seq, 100)).await.unwrap();
        }
        relay.write("p:work", &batch(1, 1)).await.unwrap();
        let size = relay.state().await.unwrap().unwrap().size;
        run_cycle(&mut doc, &deps, false).await.unwrap();
        let personal = &doc.scopes["p:personal"];
        assert_eq!(personal.vv["writer"], 600);
        assert_eq!(
            personal
                .records
                .keys()
                .filter(|key| key.starts_with("other:"))
                .count(),
            60_000
        );
        assert_eq!(personal.snapshot_deferred_at, Some(mac.now));
        assert_eq!(personal.snapshot_at, 0);
        assert_eq!(doc.scopes["p:work"].vv["writer"], 1);
        assert_eq!(net.reads.load(Relaxed), 4);
        eprintln!(
            "first join: {size} sealed bytes, {} response bytes",
            net.downloaded.load(Relaxed)
        );

        run_cycle(&mut doc, &deps, false).await.unwrap();
        let puts = net.puts.load(Relaxed);
        run_cycle(&mut doc, &deps, false).await.unwrap();
        assert_eq!(net.puts.load(Relaxed), puts);
        // All scopes are caught up. One chain check covers this idle cycle.
        net.gets.store(0, Relaxed);
        run_cycle(&mut doc, &deps, false).await.unwrap();
        assert_eq!(net.gets.load(Relaxed), 1);
        relay.write("p:work", &batch(2, 1)).await.unwrap();
        run_cycle(&mut doc, &deps, false).await.unwrap();
        assert_eq!(doc.scopes["p:work"].vv["writer"], 2);
        assert_eq!(doc.scopes["p:personal"].vv["writer"], 600);
    });
}

#[test]
fn randomized_cycles_replay_like_a_full_document_at_every_save() {
    use super::saved::SavedDoc;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.json");
    let (mut saved, _) = SavedDoc::load(path.clone());
    let mut doc = SyncDoc::new("phone");
    saved.start(doc.clone()).unwrap();
    let saved = Mutex::new(saved);
    let chain = Arc::new(Chain::default());
    let mut mac = Computer::new();
    mac.sync(&chain);
    let store = phone(mac.now);
    let deps = CycleDeps {
        save: Arc::new(move |doc, turn| {
            let mut saved = saved.lock().unwrap();
            saved.save(doc, turn, doc.types).unwrap();
            let mut expected = doc.clone();
            if let Some((name, scope)) = turn {
                expected.scopes.insert(name.to_owned(), scope.clone());
            }
            let (reopened, actual) = SavedDoc::load(path.clone());
            assert_eq!(
                serde_json::to_vec(&actual.unwrap()).unwrap(),
                serde_json::to_vec(&expected).unwrap()
            );
            *saved = reopened;
            Ok(())
        }),
        ..deps(&chain, &store, mac.now)
    };
    let mut seed = 193u32;
    for step in 0..48 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        store.dispatch(Action::Visit {
            space_id: "personal".into(),
            url: format!("https://example.test/{}", seed % 13),
            title: seed.to_string(),
            favicon: None,
            now: mac.now + step,
        });
        doc.types.tabs = seed & 16 == 0;
        if seed & 32 == 0 {
            mac.sync(&chain);
        }
        pollster::block_on(run_cycle(&mut doc, &deps, false)).unwrap();
    }
}
