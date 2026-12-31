//! The scope merge's tests, ported from `packages/sync/src/scope.test.ts`: devices on one folder converge whatever
//! order they sync in, through deletes, clock skew, late and cut-short files, crashes and compaction.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use indexmap::{IndexMap, IndexSet};
use serde_json::{Value, json};

use super::hlc::Clock;
use super::http::RelayError;
use super::scope::*;
use super::transport::{Listing, Transport, TransportError};

struct Entry {
    payload: String,
    hidden_from: HashSet<String>,
    partial_for: HashSet<String>,
}

#[derive(Default)]
struct Folder {
    scopes: Mutex<IndexMap<String, IndexMap<String, Entry>>>,
    counter: AtomicI64,
    now: Arc<AtomicI64>,
    fail_remove: AtomicBool,
    listings: AtomicUsize,
    listed_files: AtomicUsize,
    peak_files: AtomicUsize,
}

impl Folder {
    fn now(&self) -> i64 {
        self.now.load(Ordering::SeqCst)
    }

    fn advance(&self, by: i64) {
        self.now.fetch_add(by, Ordering::SeqCst);
    }

    fn with_scope<T>(&self, scope: &str, f: impl FnOnce(&mut IndexMap<String, Entry>) -> T) -> T {
        f(self.scopes.lock().unwrap().entry(scope.into()).or_default())
    }
}

/// One device's view of the folder, with a write that can fail before or after it lands and a hook after reads.
/// Runs once, after the next read.
type ReadHook = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

struct FolderTransport {
    folder: Arc<Folder>,
    device: String,
    fail_write: Arc<Mutex<Option<&'static str>>>,
    on_read: ReadHook,
}

#[async_trait::async_trait]
impl Transport for FolderTransport {
    async fn write(&self, scope: &str, payload: &str) -> Result<String, TransportError> {
        let fail = self.fail_write.lock().unwrap().take();
        if fail == Some("before") {
            return Err(RelayError::Offline.into());
        }
        let id = format!(
            "f{}",
            self.folder.counter.fetch_add(1, Ordering::SeqCst) + 1
        );
        self.folder.with_scope(scope, |files| {
            files.insert(
                id.clone(),
                Entry {
                    payload: payload.into(),
                    hidden_from: HashSet::new(),
                    partial_for: HashSet::new(),
                },
            )
        });
        if fail == Some("after") {
            return Err(RelayError::Offline.into());
        }
        Ok(id)
    }

    async fn read(&self, scope: &str, known: &[String]) -> Result<Listing, TransportError> {
        self.folder.listings.fetch_add(1, Ordering::SeqCst);
        let listing = self.folder.with_scope(scope, |files| {
            self.folder
                .listed_files
                .fetch_add(files.len(), Ordering::SeqCst);
            self.folder
                .peak_files
                .fetch_max(files.len(), Ordering::SeqCst);
            let mut listing = Listing::default();
            for (id, entry) in files.iter() {
                listing.present.push(id.clone());
                if known.contains(id) {
                    continue;
                }
                if entry.hidden_from.contains(&self.device) {
                    listing.pending.push(id.clone());
                } else if entry.partial_for.contains(&self.device) {
                    listing.damaged.push((id.clone(), 0));
                } else {
                    listing.files.push((id.clone(), entry.payload.clone()));
                }
            }
            listing
        });
        if let Some(hook) = self.on_read.lock().unwrap().take() {
            hook();
        }
        Ok(listing)
    }

    async fn remove(&self, scope: &str, ids: &[String]) -> Result<(), TransportError> {
        if self.folder.fail_remove.swap(false, Ordering::SeqCst) {
            return Err(RelayError::Offline.into());
        }
        self.folder.with_scope(scope, |files| {
            for id in ids {
                files.shift_remove(id);
            }
        });
        Ok(())
    }
}

type Store = Arc<Mutex<IndexMap<String, Value>>>;

struct MapAdapter {
    prefix: &'static str,
    store: Store,
    adopt: bool,
}

impl Adapter for MapAdapter {
    fn prefix(&self) -> &str {
        self.prefix
    }

    fn extract(&mut self, _base: &dyn Fn(&str) -> Option<Value>) -> Option<Extraction> {
        Some(Extraction {
            values: self.store.lock().unwrap().clone(),
            ignore: None,
        })
    }

    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        changed: &IndexSet<String>,
        _base: &dyn Fn(&str) -> Option<Value>,
    ) -> bool {
        let mut store = self.store.lock().unwrap();
        for key in changed {
            match visible.get(key) {
                Some(value) => {
                    store.insert(key.clone(), value.clone());
                }
                // Settings are adopted, never deleted.
                None if !self.adopt => {
                    store.shift_remove(key);
                }
                None => {}
            }
        }
        true
    }

    fn adopt_remote_on_join(&self) -> bool {
        self.adopt
    }
}

struct Device {
    id: String,
    folder: Arc<Folder>,
    store: Store,
    settings: Store,
    state: ScopeState,
    clock: Clock,
    offset: Arc<AtomicI64>,
    options: ScopeOptions,
    fail_write: Arc<Mutex<Option<&'static str>>>,
    on_read: ReadHook,
    saved: String,
    saved_clock: Option<String>,
    journal: Arc<Mutex<IndexMap<i64, LogFile>>>,
}

fn device_clock(
    id: &str,
    last: Option<&str>,
    folder: &Arc<Folder>,
    offset: &Arc<AtomicI64>,
) -> Clock {
    let (now, offset) = (folder.now.clone(), offset.clone());
    Clock::new(
        id,
        last,
        Box::new(move || now.load(Ordering::SeqCst) + offset.load(Ordering::SeqCst)),
    )
}

impl Device {
    fn new(id: &str, folder: &Arc<Folder>, options: ScopeOptions) -> Self {
        let offset = Arc::new(AtomicI64::new(0));
        let journal: Arc<Mutex<IndexMap<i64, LogFile>>> = Arc::default();
        let persisted = journal.clone();
        let persist: Persist = Arc::new(move |state: &ScopeState| {
            for file in state.journal.iter().flatten() {
                persisted.lock().unwrap().insert(file.seq, file.clone());
            }
            Ok(())
        });
        Self {
            id: id.into(),
            clock: device_clock(id, None, folder, &offset),
            folder: folder.clone(),
            store: Store::default(),
            settings: Store::default(),
            state: ScopeState::default(),
            offset,
            options: ScopeOptions {
                prune_grace: 0,
                persist: Some(persist),
                ..options
            },
            fail_write: Arc::default(),
            on_read: Arc::default(),
            saved: serde_json::to_string(&ScopeState::default()).unwrap(),
            saved_clock: None,
            journal,
        }
    }

    fn set(&self, key: &str, value: Value) {
        self.store.lock().unwrap().insert(key.into(), value);
    }

    fn delete(&self, key: &str) {
        self.store.lock().unwrap().shift_remove(key);
    }

    fn get(&self, key: &str) -> Option<Value> {
        self.store.lock().unwrap().get(key).cloned()
    }

    fn snapshot(&self) -> Vec<(String, Value)> {
        let mut entries: Vec<(String, Value)> = self
            .store
            .lock()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        entries
    }

    fn transport(&self) -> FolderTransport {
        FolderTransport {
            folder: self.folder.clone(),
            device: self.id.clone(),
            fail_write: self.fail_write.clone(),
            on_read: self.on_read.clone(),
        }
    }

    fn sync(&mut self) -> Result<CycleResult, ScopeError> {
        let transport = self.transport();
        let mut adapters: Vec<Box<dyn Adapter>> = vec![
            Box::new(MapAdapter {
                prefix: "x:",
                store: self.store.clone(),
                adopt: false,
            }),
            Box::new(MapAdapter {
                prefix: "set:",
                store: self.settings.clone(),
                adopt: true,
            }),
        ];
        pollster::block_on(sync_scope(
            "s",
            &mut self.state,
            &transport,
            &mut adapters,
            &mut self.clock,
            &self.id,
            &self.options,
        ))
    }

    fn relaunch(&mut self) {
        self.state = serde_json::from_str(&serde_json::to_string(&self.state).unwrap()).unwrap();
        self.clock = device_clock(
            &self.id,
            Some(&self.clock.last()),
            &self.folder,
            &self.offset,
        );
    }

    fn save(&mut self) {
        self.saved = serde_json::to_string(&self.state).unwrap();
        self.saved_clock = Some(self.clock.last());
        let seq = self.state.seq;
        self.journal.lock().unwrap().retain(|saved, _| *saved > seq);
    }

    /// Quits without saving: back to what's on disk; the store keeps its edits.
    fn crash(&mut self) {
        self.state = serde_json::from_str(&self.saved).unwrap();
        self.clock = device_clock(
            &self.id,
            self.saved_clock.as_deref(),
            &self.folder,
            &self.offset,
        );
        let batches: Vec<LogFile> = self.journal.lock().unwrap().values().cloned().collect();
        restore_journal(&mut self.state, &batches, &mut self.clock, 0);
    }
}

fn sync_all(devices: &mut [&mut Device], rounds: usize) {
    for _ in 0..rounds {
        for device in devices.iter_mut() {
            device.sync().unwrap();
        }
    }
}

#[test]
fn concurrent_edits_converge_on_the_newest_whatever_order_devices_sync_in() {
    for a_first in [true, false] {
        let folder = Arc::new(Folder::default());
        let mut a = Device::new("devA", &folder, ScopeOptions::default());
        let mut b = Device::new("devB", &folder, ScopeOptions::default());
        a.set("x:k", json!("base"));
        sync_all(&mut [&mut a, &mut b], 2);
        folder.advance(10);
        a.set("x:k", json!("A's edit"));
        folder.advance(10);
        b.set("x:k", json!("B's edit (later)"));
        if a_first {
            sync_all(&mut [&mut a, &mut b], 3);
        } else {
            sync_all(&mut [&mut b, &mut a], 3);
        }
        assert_eq!(a.snapshot(), b.snapshot());
        assert_eq!(a.get("x:k"), Some(json!("B's edit (later)")));
        assert_eq!(a.state.records, b.state.records);
    }
}

#[test]
fn deletes_propagate_and_a_later_add_or_edit_wins() {
    let folder = Arc::new(Folder::default());
    let mut a = Device::new("devA", &folder, ScopeOptions::default());
    let mut b = Device::new("devB", &folder, ScopeOptions::default());
    a.set("x:1", json!("one"));
    a.set("x:2", json!("two"));
    sync_all(&mut [&mut a, &mut b], 2);
    folder.advance(5);
    b.delete("x:1");
    sync_all(&mut [&mut b, &mut a], 2);
    assert_eq!(a.get("x:1"), None);
    folder.advance(5);
    a.set("x:1", json!("one again"));
    sync_all(&mut [&mut a, &mut b], 2);
    assert_eq!(b.get("x:1"), Some(json!("one again")));
    folder.advance(5);
    a.delete("x:2");
    folder.advance(5);
    b.set("x:2", json!("two, edited"));
    sync_all(&mut [&mut a, &mut b], 2);
    a.sync().unwrap();
    a.sync().unwrap();
    assert_eq!(a.get("x:2"), Some(json!("two, edited")));
    assert_eq!(a.snapshot(), b.snapshot());
}

#[test]
fn an_edit_made_after_seeing_anothers_wins_even_with_a_slow_clock() {
    let folder = Arc::new(Folder::default());
    folder.advance(10_000_000);
    let mut a = Device::new("devA", &folder, ScopeOptions::default());
    let mut b = Device::new("devB", &folder, ScopeOptions::default());
    b.offset.store(-3_600_000, Ordering::SeqCst);
    a.set("x:k", json!("A"));
    sync_all(&mut [&mut a, &mut b], 2);
    assert_eq!(b.get("x:k"), Some(json!("A")));
    folder.advance(1000);
    b.set("x:k", json!("B, after seeing A"));
    sync_all(&mut [&mut b, &mut a], 2);
    assert_eq!(a.get("x:k"), Some(json!("B, after seeing A")));
    let mut c = Device::new("devC", &folder, ScopeOptions::default());
    c.offset.store(3 * 86_400_000, Ordering::SeqCst);
    c.set("x:k", json!("C from the future"));
    sync_all(&mut [&mut c, &mut a, &mut b], 2);
    assert_eq!(a.get("x:k"), Some(json!("C from the future")));
    folder.advance(1000);
    a.set("x:k", json!("A, after C"));
    sync_all(&mut [&mut a, &mut b, &mut c], 2);
    for device in [&a, &b, &c] {
        assert_eq!(device.get("x:k"), Some(json!("A, after C")));
    }
}

#[test]
fn files_arriving_late_out_of_order_or_cut_short_are_read_when_whole() {
    let folder = Arc::new(Folder::default());
    let mut a = Device::new("devA", &folder, ScopeOptions::default());
    let mut b = Device::new("devB", &folder, ScopeOptions::default());
    a.set("x:1", json!("v1"));
    a.sync().unwrap();
    a.set("x:1", json!("v2"));
    a.set("x:2", json!("second"));
    a.sync().unwrap();
    let ids: Vec<String> = folder.with_scope("s", |files| files.keys().cloned().collect());
    folder.with_scope("s", |files| {
        files[&ids[0]].hidden_from.insert("devB".into());
        files[&ids[1]].partial_for.insert("devB".into());
    });
    let result = b.sync().unwrap();
    assert_eq!(result.pending, 1);
    assert!(b.snapshot().is_empty());
    assert_eq!(b.state.damaged.len(), 1);
    folder.with_scope("s", |files| files[&ids[1]].partial_for.clear());
    b.sync().unwrap();
    assert_eq!(
        b.snapshot(),
        vec![("x:1".into(), json!("v2")), ("x:2".into(), json!("second"))]
    );
    assert_eq!(b.state.vv.get("devA").copied().unwrap_or(0), 0);
    assert_eq!(b.state.extra.get("devA"), Some(&vec![2]));
    folder.with_scope("s", |files| files[&ids[0]].hidden_from.clear());
    b.sync().unwrap();
    assert_eq!(
        b.snapshot(),
        vec![("x:1".into(), json!("v2")), ("x:2".into(), json!("second"))]
    );
    assert_eq!(b.state.vv.get("devA"), Some(&2));
    assert_eq!(b.state.extra.get("devA"), None);
}

#[test]
fn a_local_edit_made_while_files_are_read_is_not_overwritten() {
    let folder = Arc::new(Folder::default());
    let mut a = Device::new("devA", &folder, ScopeOptions::default());
    let mut b = Device::new("devB", &folder, ScopeOptions::default());
    a.set("x:k", json!("old"));
    sync_all(&mut [&mut a, &mut b], 2);
    folder.advance(10);
    a.set("x:k", json!("A remote"));
    a.sync().unwrap();
    folder.advance(10);
    let store = b.store.clone();
    *b.on_read.lock().unwrap() = Some(Box::new(move || {
        store
            .lock()
            .unwrap()
            .insert("x:k".into(), json!("B, typed during the read"));
    }));
    b.sync().unwrap();
    assert_eq!(b.get("x:k"), Some(json!("B, typed during the read")));
    sync_all(&mut [&mut a, &mut b], 2);
    assert_eq!(a.get("x:k"), Some(json!("B, typed during the read")));
}

#[test]
fn three_devices_with_random_edits_orders_and_crashes_converge() {
    let mut seed = 7.0_f64;
    let mut random = move || {
        seed = (seed * 1_103_515_245.0 + 12345.0) % 2f64.powi(31);
        seed / 2f64.powi(31)
    };
    let mut compactions = 0;
    for run in 0..40 {
        let folder = Arc::new(Folder::default());
        let options = || ScopeOptions {
            compact_after_files: 6,
            compact_interval: 0,
            ..ScopeOptions::default()
        };
        let mut devices: Vec<Device> = ["devA", "devB", "devC"]
            .iter()
            .map(|id| Device::new(id, &folder, options()))
            .collect();
        for step in 0..40 {
            folder.advance((random() * 50.0).floor() as i64);
            let index = (random() * 3.0).floor() as usize;
            let key = format!("x:{}", (random() * 6.0).floor());
            let r = random();
            let device = &mut devices[index];
            if r < 0.5 {
                device.set(&key, json!(format!("{}-{step}", device.id)));
            } else if r < 0.7 {
                device.delete(&key);
            } else if r < 0.75 {
                device.relaunch();
            } else if r < 0.8 {
                device.crash();
            } else {
                let _ = device.sync();
            }
            if random() < 0.4 {
                devices[index].save();
            }
            if random() < 0.3 {
                let other = (random() * 3.0).floor() as usize;
                let _ = devices[other].sync();
            }
            let ids: Vec<String> = folder.with_scope("s", |files| files.keys().cloned().collect());
            for id in ids {
                let (hide, cut) = (random() < 0.15, random() < 0.1);
                let hide_from = (random() * 3.0).floor() as usize;
                let cut_for = (random() * 3.0).floor() as usize;
                let (clear_hidden, clear_partial) = (random() < 0.3, random() < 0.3);
                folder.with_scope("s", |files| {
                    let entry = &mut files[&id];
                    if hide {
                        entry
                            .hidden_from
                            .insert(["devA", "devB", "devC"][hide_from].into());
                    }
                    if cut {
                        entry
                            .partial_for
                            .insert(["devA", "devB", "devC"][cut_for].into());
                    }
                    if clear_hidden {
                        entry.hidden_from.clear();
                    }
                    if clear_partial {
                        entry.partial_for.clear();
                    }
                });
            }
        }
        folder.with_scope("s", |files| {
            for entry in files.values_mut() {
                entry.hidden_from.clear();
                entry.partial_for.clear();
            }
        });
        for _ in 0..3 {
            for device in devices.iter_mut() {
                device.sync().unwrap();
            }
        }
        compactions += folder.with_scope("s", |files| {
            files
                .values()
                .filter(|entry| entry.payload.contains("\"snapshot\""))
                .count()
        });
        assert_eq!(devices[0].snapshot(), devices[1].snapshot(), "run {run}");
        assert_eq!(devices[1].snapshot(), devices[2].snapshot(), "run {run}");
        assert_eq!(
            devices[0].state.records, devices[1].state.records,
            "run {run}"
        );
    }
    assert!(compactions > 0);
}

#[test]
fn an_old_snapshot_put_back_after_its_tombstones_went_does_not_bring_records_back() {
    let folder = Arc::new(Folder::default());
    let day = 86_400_000;
    let options = || ScopeOptions {
        compact_after_files: 1000,
        compact_interval: 0,
        tombstone_ttl: 7 * day,
        ..ScopeOptions::default()
    };
    let mut a = Device::new("devA", &folder, options());
    let mut b = Device::new("devB", &folder, options());
    a.set("x:keep", json!(1));
    a.set("x:secret", json!("hunter2"));
    sync_all(&mut [&mut a, &mut b], 2);
    let force = |device: &mut Device| {
        let transport = device.transport();
        let options = device.options.clone();
        pollster::block_on(compact(
            &mut device.state,
            &transport,
            "s",
            &device.id.clone(),
            device.folder.now(),
            &options,
            true,
        ))
        .unwrap();
    };
    force(&mut a);
    let (old_id, old_payload) = folder.with_scope("s", |files| {
        files
            .iter()
            .find(|(_, entry)| entry.payload.contains("\"snapshot\""))
            .map(|(id, entry)| (id.clone(), entry.payload.clone()))
            .unwrap()
    });
    assert!(old_payload.contains("hunter2"));
    folder.advance(day);
    a.delete("x:secret");
    sync_all(&mut [&mut a, &mut b], 2);
    assert_eq!(b.get("x:secret"), None);
    folder.advance(30 * day);
    a.set("x:later", json!(3));
    sync_all(&mut [&mut a, &mut b], 2);
    force(&mut a);
    force(&mut b);
    for device in [&a, &b] {
        assert!(
            !device.state.records.contains_key("x:secret"),
            "{} collected the tombstone",
            device.id
        );
    }
    assert!(!folder.with_scope("s", |files| files.contains_key(&old_id)));

    let put_back = |folder: &Folder| {
        folder.with_scope("s", |files| {
            files.insert(
                old_id.clone(),
                Entry {
                    payload: old_payload.clone(),
                    hidden_from: HashSet::new(),
                    partial_for: HashSet::new(),
                },
            )
        });
    };
    put_back(&folder);
    sync_all(&mut [&mut a, &mut b], 2);
    assert_eq!(a.get("x:secret"), None, "A");
    assert_eq!(b.get("x:secret"), None, "B");
    // A new device reading the old snapshot after the current ones.
    let mut c = Device::new("devC", &folder, options());
    folder.with_scope("s", |files| {
        let old = files.shift_remove(&old_id).unwrap();
        files.insert(old_id.clone(), old);
    });
    c.sync().unwrap();
    assert_eq!(c.get("x:secret"), None, "C");
    assert_eq!(c.snapshot(), a.snapshot());
}

#[test]
fn snapshots_fill_every_gap_without_reintroducing_expired_records() {
    // 08d773683 (scope.ts). An applied batch may be beyond a gap in the version vector.
    let mut writer = Device::new("writer", &Arc::default(), ScopeOptions::default());
    for i in 0..6 {
        writer.set(&format!("x:{i}"), json!(i));
        writer.sync().unwrap();
    }
    let snapshot = SnapshotFile {
        v: 1,
        kind: SnapshotKind::Snapshot,
        device: writer.id.clone(),
        at: writer.folder.now(),
        vv: writer.state.vv.clone(),
        seen: writer.state.seen.clone(),
        records: writer.state.records.clone(),
    };
    let logs = writer.journal.lock().unwrap();
    assert_eq!(logs.len(), 6);
    for mask in 0..1 << logs.len() {
        let mut reader = Device::new("reader", &Arc::default(), ScopeOptions::default());
        let mut changed = IndexSet::new();
        let mut expected = writer.store.lock().unwrap().clone();
        for (i, log) in logs.values().enumerate().rev() {
            if mask & (1 << i) != 0 {
                ingest_log(&mut reader.state, log, &mut reader.clock, &mut changed);
                expected.shift_remove(&format!("x:{i}"));
            }
        }
        // Expire just the records this reader has received, then deliver the old snapshot.
        reader.options.expired = Some(Arc::new(|_, _, _| true));
        let transport = reader.transport();
        pollster::block_on(compact(
            &mut reader.state,
            &transport,
            "s",
            &reader.id,
            1,
            &reader.options,
            true,
        ))
        .unwrap();
        assert!(reader.state.records.is_empty());
        changed.clear();
        ingest_snapshot(
            &mut reader.state,
            &snapshot,
            &mut reader.clock,
            &mut changed,
        );
        assert_eq!(
            visible(&reader.state, "x:"),
            expected,
            "received={mask:06b}"
        );
        changed.clear();
        for log in logs.values() {
            ingest_log(&mut reader.state, log, &mut reader.clock, &mut changed);
        }
        assert!(changed.is_empty(), "received={mask:06b}");
    }
}

#[test]
fn journal_recovery_retries_only_the_unconfirmed_suffix_at_every_checkpoint() {
    // 08d773683. A crash can leave the saved scope behind both the journal and the writes.
    let mut writer = Device::new("writer", &Arc::default(), ScopeOptions::default());
    let mut checkpoints = vec![writer.state.clone()];
    for i in 0..8 {
        let key = format!("x:{}", i % 3);
        if i % 4 == 3 {
            writer.delete(&key);
        } else {
            writer.set(&key, json!(i));
        }
        writer.sync().unwrap();
        checkpoints.push(writer.state.clone());
    }
    let batches: Vec<_> = writer.journal.lock().unwrap().values().cloned().collect();
    assert_eq!(batches.len(), 8);
    for (saved, checkpoint) in checkpoints.iter().enumerate() {
        for written in saved..=batches.len() {
            let mut state = checkpoint.clone();
            let mut clock = Clock::new("writer", None, Box::new(|| 0));
            let mut recovered = batches.clone();
            recovered.reverse();
            restore_journal(&mut state, &recovered, &mut clock, written as i64);
            restore_journal(&mut state, &recovered, &mut clock, written as i64);
            let case = format!("saved={saved} written={written}");
            assert_eq!(state.seq, writer.state.seq, "{case}");
            assert_eq!(written_seq(&state), written as i64, "{case}");
            assert_eq!(
                state.journal.as_deref().unwrap_or_default(),
                &batches[written..],
                "{case}"
            );
            assert_eq!(state.records, writer.state.records, "{case}");
            assert_eq!(state.base, writer.state.base, "{case}");
        }
    }
}

#[test]
fn a_failed_write_is_retried_as_the_same_batch() {
    let folder = Arc::new(Folder::default());
    let mut a = Device::new("devA", &folder, ScopeOptions::default());
    let mut b = Device::new("devB", &folder, ScopeOptions::default());
    for fail in ["after", "before"] {
        a.set(&format!("x:{fail}"), json!(1));
        *a.fail_write.lock().unwrap() = Some(fail);
        assert!(a.sync().is_err());
        a.set(&format!("x:{fail}-next"), json!(2));
        sync_all(&mut [&mut a, &mut b], 2);
        assert_eq!(b.snapshot(), a.snapshot(), "{fail}");
    }
    assert_eq!(b.get("x:after-next"), Some(json!(2)));
    let payloads: Vec<String> = folder.with_scope("s", |files| {
        files.values().map(|entry| entry.payload.clone()).collect()
    });
    let distinct: HashSet<&String> = payloads.iter().collect();
    assert_eq!(
        payloads.len(),
        distinct.len() + 1,
        "only the batch whose write threw after landing is there twice"
    );
}

#[test]
fn settings_are_adopted_on_join_not_published() {
    let folder = Arc::new(Folder::default());
    let mut a = Device::new("devA", &folder, ScopeOptions::default());
    a.settings
        .lock()
        .unwrap()
        .insert("set:theme".into(), json!("dark"));
    a.sync().unwrap();
    a.sync().unwrap();
    let mut b = Device {
        state: ScopeState::awaiting_remote(),
        ..Device::new("devB", &folder, ScopeOptions::default())
    };
    b.settings
        .lock()
        .unwrap()
        .insert("set:theme".into(), json!("light"));
    b.sync().unwrap();
    assert_eq!(
        b.settings.lock().unwrap().get("set:theme"),
        Some(&json!("dark")),
        "joining adopts the chain's"
    );
}

#[test]
fn sustained_edits_compact_new_batches_without_extra_listings() {
    let folder = Arc::new(Folder::default());
    let mut writer = Device::new("writer", &folder, ScopeOptions::default());
    writer.options.prune_grace = ScopeOptions::default().prune_grace;
    let mut snapshots = 0;
    for poll in 0..1920 {
        folder.advance(15_000);
        if poll % 4 == 0 {
            writer.set("x:title", json!(poll));
        }
        let result = writer.sync().unwrap();
        snapshots += usize::from(result.compacted);
        if poll % 47 == 0 {
            writer.relaunch();
        }
    }
    // 480 edits over eight hours, one regular listing per poll. Raw file counts trigger
    // every ten minutes after the first snapshot while grace keeps the folder full.
    assert_eq!(snapshots, 480 / 41);
    assert_eq!(folder.listings.load(Ordering::SeqCst), 1920);
    assert_eq!(folder.peak_files.load(Ordering::SeqCst), 103);
    assert_eq!(folder.listed_files.load(Ordering::SeqCst), 144_049);
    folder.advance(writer.options.prune_grace);
    let cleanup = writer.sync().unwrap();
    assert!(cleanup.mutated && !cleanup.compacted);
    assert!(!writer.sync().unwrap().mutated);
    let mut fresh = Device::new("fresh", &folder, ScopeOptions::default());
    fresh.sync().unwrap();
    assert_eq!(fresh.snapshot(), writer.snapshot());
}

#[test]
fn delayed_pruning_rechecks_recovery_and_keeps_uncovered_edits() {
    let folder = Arc::new(Folder::default());
    let mut a = Device::new("devA", &folder, ScopeOptions::default());
    let mut b = Device::new("devB", &folder, ScopeOptions::default());
    a.options.compact_after_files = 2;
    a.options.compact_interval = 0;
    a.options.prune_grace = 100;
    a.set("x:deleted", json!("old"));
    a.sync().unwrap();
    b.sync().unwrap();
    folder.advance(1);
    a.set("x:retained", json!(1));
    a.sync().unwrap();
    a.delete("x:deleted");
    assert!(a.sync().unwrap().compacted);
    let snapshot = a
        .state
        .files
        .iter()
        .find(|(_, file)| file.k == FileKind::Snapshot)
        .unwrap()
        .0
        .clone();
    assert_eq!(a.state.files.len(), 4);
    a.set("x:after", json!(2));
    assert!(!a.sync().unwrap().compacted);
    folder.advance(100);
    // A listed snapshot that can't be read must never authorize pruning the original logs.
    folder.with_scope("s", |files| {
        files[&snapshot].hidden_from.insert(a.id.clone());
    });
    a.relaunch();
    assert_eq!(a.sync().unwrap().pending, 1);
    assert_eq!(a.state.files.len(), 5);
    folder.with_scope("s", |files| {
        files[&snapshot].hidden_from.clear();
    });
    folder.fail_remove.store(true, Ordering::SeqCst);
    assert!(a.sync().is_err());
    a.relaunch();
    let result = a.sync().unwrap();
    assert!(result.mutated && !result.compacted);
    assert_eq!(a.state.files.len(), 2);
    assert!(a.state.files.contains_key(&snapshot));
    assert_eq!(folder.counter.load(Ordering::SeqCst), 5);
    // A stale device writes a concurrent change before learning about the delete and compaction.
    b.set("x:concurrent", json!(3));
    let mut c = Device::new("new", &folder, ScopeOptions::default());
    sync_all(&mut [&mut b, &mut c, &mut a], 2);
    assert_eq!(
        a.snapshot(),
        vec![
            ("x:after".into(), json!(2)),
            ("x:concurrent".into(), json!(3)),
            ("x:retained".into(), json!(1))
        ]
    );
    assert_eq!(a.snapshot(), b.snapshot());
    assert_eq!(a.snapshot(), c.snapshot());
}

#[test]
fn duplicate_files_and_logs_beyond_a_gap_do_not_repeat_compaction() {
    let folder = Arc::new(Folder::default());
    let mut a = Device::new("writer", &folder, ScopeOptions::default());
    let mut b = Device::new("reader", &folder, ScopeOptions::default());
    b.options.compact_after_files = 1;
    b.options.compact_interval = 0;
    for i in 0..3 {
        a.set(&format!("x:{i}"), json!(i));
        a.sync().unwrap();
    }
    let duplicate = folder.with_scope("s", |files| {
        files["f2"].hidden_from.insert(b.id.clone());
        files["f1"].payload.clone()
    });
    pollster::block_on(a.transport().write("s", &duplicate)).unwrap();
    for _ in 0..3 {
        assert!(!b.sync().unwrap().compacted);
        b.relaunch();
    }
    folder.with_scope("s", |files| {
        files["f2"].hidden_from.clear();
    });
    assert!(b.sync().unwrap().compacted);
    assert_eq!(b.snapshot(), a.snapshot());
    assert_eq!(b.state.files.len(), 1);
}

#[test]
fn recovering_a_partial_folder_preserves_the_v1_merge_for_random_log_subsets() {
    let mut seed = 1729u64;
    for case in 0..32 {
        let mut clock = Clock::new("reader", None, Box::new(|| 123));
        let mut writer = ScopeState::default();
        let mut reader = ScopeState::default();
        let mut mirrored = Listing::default();
        let mut changed = IndexSet::new();
        for seq in 1..=20 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let log = LogFile {
                v: 1,
                kind: LogKind::Log,
                device: "old".into(),
                seq,
                at: seq,
                ops: vec![Op {
                    k: format!("key:{}", seed % 8),
                    h: super::hlc::format_hlc(seq, 0, "old"),
                    v: (seed & 8 != 0).then(|| json!(seed)),
                }],
            };
            ingest_log(&mut writer, &log, &mut clock, &mut changed);
            if case == 0 || seed & 16 != 0 {
                ingest_log(&mut reader, &log, &mut clock, &mut changed);
                mirrored.present.push(seq.to_string());
                mirrored
                    .files
                    .push((seq.to_string(), serde_json::to_string(&log).unwrap()));
            }
        }
        let snapshot = SnapshotFile {
            v: 1,
            kind: SnapshotKind::Snapshot,
            device: "old".into(),
            at: 100,
            vv: writer.vv,
            seen: writer.seen,
            records: writer.records,
        };
        let mut expected = reader.clone();
        ingest_snapshot(&mut expected, &snapshot, &mut clock, &mut changed);
        let missing = snapshot.missing_from(mirrored);
        if case == 0 {
            assert!(missing.is_none());
        }
        if let Some(delta) = missing {
            assert!(delta.vv.is_empty());
            ingest_snapshot(&mut reader, &delta, &mut clock, &mut changed);
        }
        assert_eq!(reader.records, expected.records, "case {case}");
    }
}

fn snapshot_a_large_record(writer: &mut Device, folder: &Folder) {
    writer.set("x:large", json!("v".repeat(128_000)));
    writer.sync().unwrap();
    let transport = writer.transport();
    assert!(
        pollster::block_on(compact(
            &mut writer.state,
            &transport,
            "s",
            &writer.id,
            folder.now(),
            &writer.options,
            true,
        ))
        .unwrap()
    );
}

#[test]
fn a_large_snapshot_waits_for_its_weight_in_new_batches_or_the_file_cap() {
    let folder = Arc::new(Folder::default());
    folder.advance(86_400_000);
    let mut writer = Device::new("writer", &folder, ScopeOptions::default());
    writer.options.prune_grace = 3_600_000;
    snapshot_a_large_record(&mut writer, &folder);
    let mut reader = Device::new("reader", &folder, ScopeOptions::default());
    reader.sync().unwrap();
    reader.relaunch();
    assert_eq!(reader.state.files, writer.state.files);
    // The large original log is still in the grace period but is already covered.
    for batch in 1..=500 {
        folder.advance(15_000);
        writer.set("x:small", json!(batch));
        let saved = writer.sync().unwrap().compacted;
        assert_eq!(saved, batch == 500, "batch {batch}");
        if batch == 120 {
            writer.relaunch();
        }
    }
    // One snapshot and the last hour of logs survive compaction.
    assert_eq!(writer.state.files.len(), 241);
    // Larger batches reach the byte budget well before 500.
    let size = writer
        .state
        .files
        .values()
        .filter(|f| f.k == FileKind::Snapshot)
        .map(|f| f.bytes)
        .max()
        .unwrap();
    let mut bytes = 0;
    for batch in 1..=100 {
        folder.advance(15_000);
        writer.set("x:note", json!(format!("{batch}{}", "w".repeat(2400))));
        let saved = writer.sync().unwrap().compacted;
        bytes += writer
            .state
            .files
            .values()
            .find(|f| f.s == Some(writer.state.seq))
            .unwrap()
            .bytes;
        assert_eq!(saved, bytes >= size);
        if saved {
            assert!(batch > 41 && batch < 100);
            return;
        }
    }
    panic!("new batches did not trigger a snapshot");
}

#[test]
fn a_few_changes_a_day_never_upload_a_large_space_more_often() {
    const DAY: i64 = 86_400_000;
    let folder = Arc::new(Folder::default());
    folder.advance(DAY);
    let mut writer = Device::new("writer", &folder, ScopeOptions::default());
    snapshot_a_large_record(&mut writer, &folder);
    // Only the 41st batch is worth a new snapshot.
    for batch in 1..=82 {
        folder.advance(DAY);
        writer.set("x:note", json!(batch));
        assert_eq!(writer.sync().unwrap().compacted, batch % 41 == 0, "{batch}");
    }
}

#[test]
fn day_old_batches_compact_once_even_after_an_interrupted_upload() {
    const DAY: i64 = 86_400_000;
    for failure in ["before", "after"] {
        let folder = Arc::new(Folder::default());
        folder.advance(DAY);
        let mut writer = Device::new("writer", &folder, ScopeOptions::default());
        writer.options.prune_grace = 3_600_000;
        snapshot_a_large_record(&mut writer, &folder);
        let snapshot_at = writer.state.snapshot_at;
        for batch in 1..=41 {
            folder.advance(15_000);
            writer.set("x:note", json!(batch));
            assert!(!writer.sync().unwrap().compacted);
        }
        folder.advance(DAY - 40 * 15_000 - 1);
        assert!(!writer.sync().unwrap().compacted);
        folder.advance(1);
        *writer.fail_write.lock().unwrap() = Some(failure);
        assert!(writer.sync().is_err());
        assert_eq!(writer.state.snapshot_at, snapshot_at);
        writer.relaunch();
        assert_eq!(writer.sync().unwrap().compacted, failure == "before");
        folder.advance(DAY);
        assert!(!writer.sync().unwrap().compacted);
        let mut fresh = Device::new("fresh", &folder, ScopeOptions::default());
        fresh.sync().unwrap();
        assert_eq!(fresh.snapshot(), writer.snapshot());
    }
}

#[test]
fn five_browsers_and_a_month_offline_converge_with_either_schedule() {
    fn browse(old_peers: usize) -> Vec<(String, Value)> {
        let folder = Arc::new(Folder::default());
        let mut away = Device::new("away", &folder, ScopeOptions::default());
        away.set("x:old", json!("old"));
        away.sync().unwrap();
        let mut peers: Vec<_> = (0..5)
            .map(|i| {
                let mut peer = Device::new(&format!("peer{i}"), &folder, ScopeOptions::default());
                peer.options.prune_grace = 3_600_000;
                if i < old_peers {
                    peer.options.compact_after_files = 40;
                }
                peer.sync().unwrap();
                peer
            })
            .collect();
        let mut seed = 1729u64;
        for step in 0..100 {
            folder.advance(15_000);
            for peer in &peers {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let key = format!("x:page-{}-{}", peer.id, seed % 8);
                if seed.is_multiple_of(5) {
                    peer.delete(&key);
                } else {
                    peer.set(&key, json!(step));
                }
            }
            if step == 20 {
                peers[0].delete("x:old");
            }
            peers.rotate_left((seed % 5) as usize);
            for peer in &mut peers {
                peer.sync().unwrap();
            }
        }
        folder.advance(30 * 86_400_000);
        for peer in &mut peers {
            peer.sync().unwrap();
        }
        away.set("x:away", json!("back"));
        away.relaunch();
        away.sync().unwrap();
        for peer in &mut peers {
            peer.sync().unwrap();
            assert_eq!(peer.snapshot(), away.snapshot());
        }
        assert_eq!(away.get("x:old"), None);
        assert_eq!(away.get("x:away"), Some(json!("back")));
        away.snapshot()
    }
    let expected = browse(5);
    assert_eq!(browse(0), expected);
    assert_eq!(browse(2), expected);
}

#[test]
fn a_saved_index_without_sizes_keeps_its_snapshot_coverage() {
    let folder = Arc::new(Folder::default());
    folder.advance(86_400_000);
    let mut writer = Device::new("writer", &folder, ScopeOptions::default());
    writer.options.prune_grace = 3_600_000;
    for batch in 1..=41 {
        writer.set("x:title", json!(batch));
        assert_eq!(writer.sync().unwrap().compacted, batch == 41);
    }
    let mut saved = serde_json::to_value(&writer.state).unwrap();
    for file in saved["files"].as_object_mut().unwrap().values_mut() {
        file.as_object_mut().unwrap().remove("bytes");
    }
    writer.state = serde_json::from_value(saved).unwrap();
    folder.advance(600_000);
    assert!(!writer.sync().unwrap().compacted);
    for batch in 1..=41 {
        writer.set("x:title", json!(batch + 41));
        assert_eq!(writer.sync().unwrap().compacted, batch == 41);
    }
    assert!(
        writer
            .state
            .files
            .values()
            .any(|f| f.k == FileKind::Snapshot && f.bytes > 0)
    );
}
