//! The phone's sync, running: the chain's key in the secure store, the cycle's doc in the app's documents
//! (`sync/state.json`), joining by a code or the recovery phrase, and leaving. The apps call `sync_now` on their own
//! schedule (every half minute while Bay is in front, a few seconds after a change) and show `view`.

use futures::future::{AbortHandle, Abortable};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use super::handoff::{HandoffChoice, HandoffOffer};
use super::http::{DEFAULT_RELAY, HttpClient, Relay, RelayError};
use super::pairing::{Poll, Waiting};
use super::phone::adapters::StoreAccess;
use super::phone::engine::{
    CycleDeps, RemoteTabs, SyncDoc, SyncTypes, SyncedDevice, run_cycle, synced_devices,
};
use super::scope::ScopeError;
use super::transport::RelayTransport;
use crate::store::handle::BrowserStore;
use crate::store::model::HISTORY_LIMIT;
use crate::store::{Action, BrowserData};
use bay_sync::{PhraseProblem, phrase_entropy, phrase_words};
use bay_sync::{SyncKeys, random_bytes};
use bay_sync::{base32, base64, from_base64};

/// Why a phrase didn't read, as the apps see it (bay-sync owns the type).
#[uniffi::remote(Error)]
pub enum PhraseProblem {
    WordCount { count: u32 },
    UnknownWord { word: String },
    Checksum,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum JoinError {
    #[error(transparent)]
    Phrase(#[from] PhraseProblem),
    #[error("Couldn’t save sync settings")]
    Storage,
}

/// The chain's key, base64, in the secure store.
pub const KEY: &str = "bay.sync.key";

/// The cycle's doc, in the app's documents.
const DOC: &str = "sync/state.json";

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum SecretError {
    #[error("The secure store is unavailable")]
    Unavailable,
}

impl From<uniffi::UnexpectedUniFFICallbackError> for SecretError {
    fn from(_: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Unavailable
    }
}

/// The device's keychain or keystore, where the chain's key lives.
#[uniffi::export(with_foreign)]
pub trait SecretStore: Send + Sync {
    fn read(&self, key: String) -> Result<Option<String>, SecretError>;
    fn write(&self, key: String, value: String) -> Result<(), SecretError>;
    fn delete(&self, key: String) -> Result<(), SecretError>;
}

/// Hears that what Settings › Sync shows changed.
#[uniffi::export(with_foreign)]
pub trait SyncObserver: Send + Sync {
    fn changed(&self, view: SyncView);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, uniffi::Enum)]
#[serde(rename_all = "lowercase")]
pub enum SyncStatus {
    /// Not syncing: no key on this phone.
    Off,
    Syncing,
    Synced,
    /// Joined, but the computer hasn't listed a profile yet.
    Waiting,
    /// The relay didn't answer; the next cycle tries again.
    Offline,
    Failed,
}

/// A pairing under way: the code this phone shows and the digits to compare, or how it ended.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum Pairing {
    Starting,
    Waiting { code: String, digits: String },
    Expired,
    Failed,
}

/// What Settings › Sync shows.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct SyncView {
    pub status: SyncStatus,
    pub last_synced_at: Option<i64>,
    pub devices: Vec<SyncedDevice>,
    pub remote_tabs: Vec<RemoteTabs>,
    pub types: SyncTypes,
    #[serde(skip)]
    pub pairing: Option<Pairing>,
}

/// What can sync on its own: tabs, bookmarks, history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SyncType {
    Tabs,
    Bookmarks,
    History,
}

struct Joined {
    keys: Arc<SyncKeys>,
    doc: Arc<SyncDoc>,
}

struct Inner {
    joined: Option<Joined>,
    running: Option<AbortHandle>,
    status: SyncStatus,
    pairing: Option<Pairing>,
}

#[derive(uniffi::Object)]
pub struct PhoneSync {
    store: Arc<BrowserStore>,
    telemetry: std::sync::OnceLock<Arc<crate::telemetry::PhoneTelemetry>>,
    reading: std::sync::OnceLock<Arc<crate::reading::ReadingProgress>>,
    http: Arc<dyn HttpClient>,
    secrets: Arc<dyn SecretStore>,
    doc_file: PathBuf,
    relay_url: String,
    device_name: String,
    bar_title: String,
    // Writers take this before inner. UI reads only take inner, never the lock covering
    // a full document copy, key storage or a flushed replacement.
    writer: Arc<Mutex<()>>,
    inner: Arc<Mutex<Inner>>,
    cycle_lock: futures::lock::Mutex<()>,
    waiting: Mutex<Option<Arc<Waiting>>>,
    observers: Mutex<Vec<Arc<dyn SyncObserver>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

fn new_device_id() -> String {
    base32(&random_bytes::<16>())
}

/// Writes the doc aside, then moves it over: a crash mid-write leaves the last whole state.
fn save_doc(file: &Path, doc: &SyncDoc) -> Result<(), String> {
    let bytes = serde_json::to_vec(doc).map_err(|error| error.to_string())?;
    crate::disk::replace_file(file, &bytes).map_err(|error| error.to_string())
}

/// The browser store as sync reads and changes it.
struct StoreForSync(
    Arc<BrowserStore>,
    Option<Arc<crate::reading::ReadingProgress>>,
    Option<Arc<crate::telemetry::PhoneTelemetry>>,
);

impl StoreAccess for StoreForSync {
    fn skipped(&self, kind: &'static str, count: usize) {
        if let Some(telemetry) = &self.2 {
            telemetry.sync_records_skipped(kind, count, now());
        }
    }

    fn reading_percent(&self, tab: &str, url: &str) -> i32 {
        self.1
            .as_ref()
            .map_or(0, |reading| reading.percent(tab, url, false, true))
    }

    fn data(&self) -> BrowserData {
        self.0.snapshot()
    }

    fn ready(&self) -> bool {
        !matches!(
            self.0.load_outcome(),
            crate::store::handle::LoadOutcome::Unreadable { .. }
        )
    }

    fn dispatch(&self, action: Action) {
        self.0.dispatch(action);
    }
}

/// A store that reads but never changes: leaving takes the phone's records out without touching its browsing.
struct ReadOnly(Arc<BrowserStore>);

impl StoreAccess for ReadOnly {
    fn data(&self) -> BrowserData {
        self.0.snapshot()
    }

    fn ready(&self) -> bool {
        false
    }

    fn dispatch(&self, _action: Action) {}
}

#[uniffi::export]
impl PhoneSync {
    /// Loads the chain's key and the cycle's doc. `relay_url` is the default relay's unless given.
    #[uniffi::constructor]
    pub fn new(
        store: Arc<BrowserStore>,
        http: Arc<dyn HttpClient>,
        secrets: Arc<dyn SecretStore>,
        documents_dir: String,
        device_name: String,
        bar_title: String,
        relay_url: Option<String>,
    ) -> Arc<Self> {
        let doc_file = Path::new(&documents_dir).join(DOC);
        let joined = secrets
            .read(KEY.into())
            .ok()
            .flatten()
            .and_then(|stored| from_base64(&stored))
            .and_then(|entropy| <[u8; 32]>::try_from(entropy).ok())
            .map(|entropy| {
                let doc = fs::read_to_string(&doc_file)
                    .ok()
                    .and_then(|text| serde_json::from_str::<SyncDoc>(&text).ok())
                    .unwrap_or_else(|| SyncDoc::new(&new_device_id()));
                Joined {
                    keys: Arc::new(SyncKeys::new(entropy)),
                    doc: Arc::new(doc),
                }
            });
        let status = if joined.is_some() {
            SyncStatus::Waiting
        } else {
            SyncStatus::Off
        };
        Arc::new(Self {
            store,
            telemetry: Default::default(),
            reading: Default::default(),
            http,
            secrets,
            doc_file,
            relay_url: relay_url.unwrap_or_else(|| DEFAULT_RELAY.into()),
            device_name,
            bar_title,
            cycle_lock: Default::default(),
            writer: Default::default(),
            inner: Arc::new(Mutex::new(Inner {
                joined,
                running: None,
                status,
                pairing: None,
            })),
            waiting: Mutex::new(None),
            observers: Mutex::new(Vec::new()),
        })
    }

    pub fn attach_reading(
        &self,
        reading: Arc<crate::reading::ReadingProgress>,
        telemetry: Arc<crate::telemetry::PhoneTelemetry>,
    ) {
        let _ = self.telemetry.set(telemetry);
        let _ = self.reading.set(reading);
    }

    pub fn tab_matches(
        &self,
        space: &str,
        query: &str,
        now_ms: i64,
    ) -> Vec<super::tab_search::SyncedTabMatch> {
        let inner = lock(&self.inner);
        let Some(tabs) = inner
            .joined
            .as_ref()
            .map(|joined| super::phone::engine::space_tabs(&joined.doc, space))
        else {
            return Vec::new();
        };
        let offline = inner.status == SyncStatus::Offline;
        drop(inner);
        super::tab_search::space_matches(
            &tabs,
            space,
            query,
            now_ms,
            self.reading.get().is_some_and(|reading| reading.enabled()),
            offline,
        )
    }

    /// The widget's opaque key is the only way to request a destination outside the active Space.
    pub fn handoff(
        &self,
        space: &str,
        device: &str,
        url: &str,
        widget_key: Option<String>,
        now_ms: i64,
    ) -> Option<HandoffOffer> {
        let reading = self.reading.get().is_some_and(|r| r.enabled());
        let inner = lock(&self.inner);
        let doc = &inner.joined.as_ref()?.doc;
        let mut offer = self.store.read_state(|data, _| {
            HandoffOffer::review(data, doc, space, device, url, now_ms, reading)
        })?;
        offer.offline = inner.status == SyncStatus::Offline;
        if let Some(key) = widget_key {
            if key != offer.key {
                return None;
            }
            offer.widget = true;
        } else if offer.origin_id != space {
            return None;
        }
        Some(offer)
    }

    pub fn handoff_action(
        &self,
        offer: HandoffOffer,
        choice: HandoffChoice,
        new_id: &str,
        now_ms: i64,
    ) -> Option<Action> {
        let current = self.handoff(
            &offer.space_id,
            &offer.source.device_id,
            &offer.source.url,
            offer.widget.then(|| offer.key.clone()),
            now_ms,
        )?;
        offer.action(&current, choice, new_id, now_ms)
    }

    /// None means sync or tab sharing is off. An empty list means no other device is paired.
    pub fn widget_groups(&self, now_ms: i64) -> Option<Vec<super::widget::WidgetGroup>> {
        let spaces = self.store.spaces();
        let reading = self.reading.get().is_some_and(|reading| reading.enabled());
        let inner = lock(&self.inner);
        let doc = &inner.joined.as_ref()?.doc;
        doc.types
            .tabs
            .then(|| super::widget::project(doc, &spaces, now_ms, reading, None).0)
    }

    pub fn resolve_widget_tab(
        &self,
        key: &str,
        now_ms: i64,
    ) -> Option<super::widget::WidgetTarget> {
        let spaces = self.store.spaces();
        let reading = self.reading.get().is_some_and(|reading| reading.enabled());
        let inner = lock(&self.inner);
        let doc = &inner.joined.as_ref()?.doc;
        super::widget::project(doc, &spaces, now_ms, reading, Some(key)).1
    }

    pub fn observe(&self, observer: Arc<dyn SyncObserver>) {
        lock(&self.observers).push(observer);
    }

    /// What Settings › Sync shows now.
    pub fn view(&self) -> SyncView {
        self.view_for_space(crate::store::model::PERSONAL_SPACE_ID)
    }

    pub fn view_for_space(&self, space: &str) -> SyncView {
        let inner = lock(&self.inner);
        match &inner.joined {
            Some(joined) => SyncView {
                status: inner.status,
                last_synced_at: joined.doc.last_synced_at,
                devices: synced_devices(&joined.doc),
                remote_tabs: super::phone::engine::space_tabs(&joined.doc, space),
                types: joined.doc.types,
                pairing: inner.pairing.clone(),
            },
            None => SyncView {
                status: SyncStatus::Off,
                last_synced_at: None,
                devices: Vec::new(),
                remote_tabs: Vec::new(),
                types: SyncTypes::default(),
                pairing: inner.pairing.clone(),
            },
        }
    }

    pub fn is_joined(&self) -> bool {
        lock(&self.inner).joined.is_some()
    }

    /// The chain's recovery phrase, to join another device by it.
    pub fn recovery_phrase(&self) -> Option<Vec<String>> {
        lock(&self.inner)
            .joined
            .as_ref()
            .map(|joined| phrase_words(joined.keys.entropy()))
    }

    /// One cycle, if the phone syncs; a cycle under way already is enough.
    pub async fn sync_now(&self) {
        self.cycle().await;
    }

    /// Shows a code and waits under it for a computer to let this phone in; `poll_pairing` asks whether it has.
    pub async fn start_pairing(&self) -> Pairing {
        self.set_pairing(Some(Pairing::Starting));
        let pairing = match Waiting::start(self.relay()).await {
            Ok(waiting) => {
                let pairing = Pairing::Waiting {
                    code: waiting.code.clone(),
                    digits: waiting.digits.clone(),
                };
                *lock(&self.waiting) = Some(Arc::new(waiting));
                pairing
            }
            Err(_) => Pairing::Failed,
        };
        self.set_pairing(Some(pairing.clone()));
        pairing
    }

    /// Asks the relay whether the computer has let this phone in, and joins when it has. The apps call it every two
    /// seconds while the code shows.
    pub async fn poll_pairing(&self) -> Option<Pairing> {
        let Some(waiting) = lock(&self.waiting).clone() else {
            return lock(&self.inner).pairing.clone();
        };
        match waiting.poll().await {
            Ok(Poll::Joined(entropy)) => {
                *lock(&self.waiting) = None;
                self.set_pairing(None);
                if self.join(*entropy).is_err() {
                    self.set_pairing(Some(Pairing::Failed));
                } else {
                    self.cycle().await;
                }
            }
            Ok(Poll::Expired) => {
                *lock(&self.waiting) = None;
                self.set_pairing(Some(Pairing::Expired));
            }
            // Still waiting, or no answer this time: ask again.
            Ok(Poll::Waiting) | Err(_) => {}
        }
        lock(&self.inner).pairing.clone()
    }

    pub fn cancel_pairing(&self) {
        *lock(&self.waiting) = None;
        self.set_pairing(None);
    }

    /// Joins with the recovery phrase, or says why the phrase doesn't read.
    pub async fn join_with_phrase(&self, text: String) -> Result<(), JoinError> {
        let entropy = phrase_entropy(&text)?;
        self.join(entropy).map_err(|_| JoinError::Storage)?;
        self.cycle().await;
        Ok(())
    }

    pub fn set_type(&self, kind: SyncType, on: bool) {
        {
            let _writer = lock(&self.writer);
            let doc = {
                let mut inner = lock(&self.inner);
                let Some(joined) = inner.joined.as_mut() else {
                    return;
                };
                // Only writers retain a reference outside inner, so the document is unique here.
                let types = &mut Arc::make_mut(&mut joined.doc).types;
                match kind {
                    SyncType::Tabs => types.tabs = on,
                    SyncType::Bookmarks => types.bookmarks = on,
                    SyncType::History => types.history = on,
                }
                joined.doc.clone()
            };
            let _ = save_doc(&self.doc_file, &doc);
        }
        self.notify();
    }

    /// Takes this phone out of the chain and forgets the key; what it synced stays.
    pub async fn leave(&self) {
        // Stop any suspended relay call and wait for its store and journal writes to finish.
        if let Some(running) = &lock(&self.inner).running {
            running.abort();
        }
        let _turn = self.cycle_lock.lock().await;
        let Some((keys, mut doc)) = self.cycle_doc(None) else {
            return;
        };
        let deps = self.deps(&keys, Arc::new(ReadOnly(self.store.clone())), false);
        let _ = run_cycle(&mut doc, &deps, true).await;
        let writer = lock(&self.writer);
        if self.secrets.delete(KEY.into()).is_err() {
            drop(writer);
            lock(&self.inner).status = SyncStatus::Failed;
            self.notify();
            return;
        }
        let _ = fs::remove_file(&self.doc_file);
        let mut inner = lock(&self.inner);
        let retired = inner.joined.take();
        inner.status = SyncStatus::Off;
        drop(inner);
        drop(writer);
        drop(retired);
        self.notify();
    }
}

impl PhoneSync {
    fn relay(&self) -> Relay {
        Relay::new(self.relay_url.clone(), self.http.clone())
    }

    fn notify(&self) {
        let view = self.view();
        let observers = lock(&self.observers).clone();
        for observer in observers {
            observer.changed(view.clone());
        }
    }

    fn set_pairing(&self, pairing: Option<Pairing>) {
        lock(&self.inner).pairing = pairing;
        self.notify();
    }

    /// Starts syncing with a chain's key.
    fn join(&self, entropy: [u8; 32]) -> Result<(), String> {
        let doc = SyncDoc::new(&new_device_id());
        let writer = lock(&self.writer);
        if self.is_joined()
            || self
                .secrets
                .read(KEY.into())
                .map_err(|error| error.to_string())?
                .is_some()
        {
            return Err("Already joined".into());
        }
        save_doc(&self.doc_file, &doc)?;
        if let Err(error) = self.secrets.write(KEY.into(), base64(&entropy)) {
            let _ = fs::remove_file(&self.doc_file);
            return Err(error.to_string());
        }
        let joined = Joined {
            keys: Arc::new(SyncKeys::new(entropy)),
            doc: Arc::new(doc),
        };
        let mut inner = lock(&self.inner);
        inner.joined = Some(joined);
        inner.status = SyncStatus::Waiting;
        drop(inner);
        drop(writer);
        self.notify();
        Ok(())
    }

    /// Briefly borrow the published snapshot. Copy history after releasing the UI lock.
    fn cycle_doc(&self, abort: Option<AbortHandle>) -> Option<(Arc<SyncKeys>, SyncDoc)> {
        let _writer = lock(&self.writer);
        let mut inner = lock(&self.inner);
        let joined = inner.joined.as_ref()?;
        let keys = joined.keys.clone();
        let doc = joined.doc.clone();
        if let Some(abort) = abort {
            inner.running = Some(abort);
            inner.status = SyncStatus::Syncing;
        }
        drop(inner);
        Some((keys, (*doc).clone()))
    }

    fn deps(&self, keys: &Arc<SyncKeys>, store: Arc<dyn StoreAccess>, save: bool) -> CycleDeps {
        let file = self.doc_file.clone();
        let inner = self.inner.clone();
        let writer = self.writer.clone();
        let generation = keys.clone();
        CycleDeps {
            transport: Arc::new(RelayTransport::new(keys.clone(), self.relay())),
            device_name: self.device_name.clone(),
            store,
            bar_title: self.bar_title.clone(),
            history_limit: HISTORY_LIMIT,
            save: Arc::new(move |doc: &SyncDoc| {
                if !save {
                    return Ok(());
                }
                // Publish the journal before upload, even if the caller drops the future.
                publish_cycle(&writer, &inner, &generation, doc.clone(), None, |doc| {
                    save_doc(&file, doc)
                })
            }),
            new_sync_id: Arc::new(new_device_id),
            now: Arc::new(now),
        }
    }

    async fn cycle(&self) {
        let Some(_turn) = self.cycle_lock.try_lock() else {
            return;
        };
        let (abort, registration) = AbortHandle::new_pair();
        let Some((keys, mut doc)) = self.cycle_doc(Some(abort)) else {
            return;
        };
        self.notify();
        // A caller that gives up on the cycle drops it mid-way (a Kotlin job cancelled, say); the guard still lets the
        // next one run.
        let guard = CycleGuard(self);
        let deps = self.deps(
            &keys,
            Arc::new(StoreForSync(
                self.store.clone(),
                self.reading.get().cloned(),
                self.telemetry.get().cloned(),
            )),
            true,
        );
        let Ok(result) = Abortable::new(run_cycle(&mut doc, &deps, false), registration).await
        else {
            return;
        };
        std::mem::forget(guard);
        let status = match result {
            Ok(outcome) if outcome.profile => SyncStatus::Synced,
            Ok(_) => SyncStatus::Waiting,
            Err(ScopeError::Relay(RelayError::Offline)) => SyncStatus::Offline,
            Err(_) => SyncStatus::Failed,
        };
        let _ = publish_cycle(&self.writer, &self.inner, &keys, doc, Some(status), |doc| {
            save_doc(&self.doc_file, doc)
        });
        self.notify();
    }
}

/// Called for each checkpoint and once more at completion. Keep
/// preference edits made during a relay call. Drop old history and save outside the UI lock.
fn publish_cycle(
    writer: &Mutex<()>,
    inner: &Mutex<Inner>,
    keys: &Arc<SyncKeys>,
    mut doc: SyncDoc,
    completed: Option<SyncStatus>,
    save: impl FnOnce(&SyncDoc) -> Result<(), String>,
) -> Result<(), String> {
    let _writer = lock(writer);
    let mut inner = lock(inner);
    let joined = inner
        .joined
        .as_mut()
        .filter(|joined| Arc::ptr_eq(&joined.keys, keys))
        .ok_or("Sync has ended")?;
    let needs_save = completed.is_none() || doc.types != joined.doc.types;
    doc.types = joined.doc.types;
    let doc = Arc::new(doc);
    let old = std::mem::replace(&mut joined.doc, doc.clone());
    if let Some(status) = completed {
        inner.running = None;
        inner.status = status;
    }
    drop(inner);
    drop(old);
    if needs_save {
        save(&doc)?;
    }
    Ok(())
}

/// Releases a cancelled cycle. Its journal is already part of the joined document.
struct CycleGuard<'a>(&'a PhoneSync);

impl Drop for CycleGuard<'_> {
    fn drop(&mut self) {
        {
            let mut inner = lock(&self.0.inner);
            inner.running = None;
            if inner.status == SyncStatus::Syncing {
                inner.status = SyncStatus::Waiting;
            }
        }
        self.0.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::stand_in::StandInRelay;
    use std::collections::HashMap;

    #[derive(Default)]
    struct Secrets(Mutex<HashMap<String, String>>, bool);

    impl SecretStore for Secrets {
        fn read(&self, key: String) -> Result<Option<String>, SecretError> {
            Ok(lock(&self.0).get(&key).cloned())
        }

        fn write(&self, key: String, value: String) -> Result<(), SecretError> {
            if self.1 {
                return Err(SecretError::Unavailable);
            }
            lock(&self.0).insert(key, value);
            Ok(())
        }

        fn delete(&self, key: String) -> Result<(), SecretError> {
            lock(&self.0).remove(&key);
            Ok(())
        }
    }

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bay-sync-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn phone(name: &str, relay: &Arc<StandInRelay>, secrets: &Arc<Secrets>) -> Arc<PhoneSync> {
        let dir = dir(name);
        let store = BrowserStore::open(dir.to_string_lossy().into(), "tab".into(), 1);
        PhoneSync::new(
            store,
            relay.clone(),
            secrets.clone(),
            dir.to_string_lossy().into(),
            "Test phone".into(),
            "Bar".into(),
            Some("https://relay.test".into()),
        )
    }

    struct Pause {
        relay: Arc<StandInRelay>,
        method: &'static str,
        paused: std::sync::atomic::AtomicBool,
    }

    #[async_trait::async_trait]
    impl HttpClient for Pause {
        async fn send(
            &self,
            request: crate::sync::http::HttpRequest,
        ) -> Result<crate::sync::http::HttpResponse, crate::sync::http::HttpError> {
            let pause = request.method == self.method
                && !self.paused.swap(true, std::sync::atomic::Ordering::SeqCst);
            let response = self.relay.send(request).await;
            if pause {
                let mut first = true;
                std::future::poll_fn(|_| {
                    if std::mem::take(&mut first) {
                        std::task::Poll::Pending
                    } else {
                        std::task::Poll::Ready(())
                    }
                })
                .await;
            }
            response
        }
    }

    fn paused(method: &'static str) -> Arc<PhoneSync> {
        let relay = Arc::new(StandInRelay::default());
        let mut sync = phone(method, &relay, &Arc::new(Secrets::default()));
        Arc::get_mut(&mut sync).unwrap().http = Arc::new(Pause {
            relay,
            method,
            paused: Default::default(),
        });
        sync.join([7; 32]).unwrap();
        sync
    }

    #[test]
    fn checkpoint_excludes_writers_but_allows_ui_reads() {
        let sync = phone(
            "checkpoint",
            &Arc::new(StandInRelay::default()),
            &Arc::new(Secrets::default()),
        );
        sync.join([7; 32]).unwrap();
        let (keys, mut doc) = sync.cycle_doc(None).unwrap();
        doc.last_synced_at = Some(42);
        sync.set_type(SyncType::Tabs, false);
        publish_cycle(&sync.writer, &sync.inner, &keys, doc, None, |saved| {
            assert!(sync.writer.try_lock().is_err());
            assert!(sync.inner.try_lock().is_ok());
            let view = sync.view();
            assert_eq!(view.last_synced_at, Some(42));
            assert!(!view.types.tabs);
            assert_eq!(view.types, saved.types);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn changing_preferences_preserves_an_accepted_batch() {
        let sync = paused("PUT");
        let mut cycle = Box::pin(sync.sync_now());
        assert!(
            cycle
                .as_mut()
                .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
                .is_pending()
        );
        let disk =
            || serde_json::from_slice::<SyncDoc>(&fs::read(&sync.doc_file).unwrap()).unwrap();
        let pending = disk();
        assert!(pending.scopes["app"].journal.is_some());
        sync.set_type(SyncType::History, false);
        drop(cycle);
        let saved = disk();
        assert!(!saved.types.history);
        assert_eq!(saved.scopes, pending.scopes);

        // Reopen from the checkpoint as after an interruption, before another cycle runs.
        let docs = sync
            .doc_file
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let secrets = sync.secrets.clone();
        drop(sync);
        let reopened = PhoneSync::new(
            BrowserStore::open(docs.clone(), "new".into(), 2),
            Arc::new(StandInRelay::default()),
            secrets,
            docs,
            "Test phone".into(),
            "Bar".into(),
            Some("https://relay.test".into()),
        );
        assert_eq!(reopened.cycle_doc(None).unwrap().1, saved);
    }

    #[test]
    fn leaving_during_a_read_retires_the_cycle() {
        let sync = paused("GET");
        let mut cycle = Box::pin(sync.sync_now());
        assert!(
            cycle
                .as_mut()
                .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
                .is_pending()
        );
        // A second request must leave the suspended cycle in charge.
        pollster::block_on(sync.sync_now());
        assert_eq!(sync.view().status, SyncStatus::Syncing);
        let mut leave = Box::pin(sync.leave());
        if leave
            .as_mut()
            .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
            .is_pending()
        {
            pollster::block_on(cycle);
            pollster::block_on(leave);
        } else {
            pollster::block_on(cycle);
        }
        assert!(!sync.doc_file.exists());
        assert!(!sync.is_joined());
    }

    #[test]
    fn offline_handoff_rechecks_the_widget_key_and_removed_peer_before_dispatch() {
        use crate::sync::{hlc::format_hlc, scope::SyncRecord};
        use serde_json::json;

        let sync = phone(
            "handoff",
            &Arc::new(StandInRelay::default()),
            &Arc::new(Secrets::default()),
        );
        sync.join([3; 32]).unwrap();
        let now = 1_794_830_400_000;
        let url = "https://example.test/read?x=1#part";
        let record = |value| SyncRecord {
            h: format_hlc(now, 0, "mac"),
            v: Some(value),
            o: ("mac".into(), 1),
        };
        {
            let mut inner = lock(&sync.inner);
            inner.status = SyncStatus::Offline;
            let doc = Arc::make_mut(&mut inner.joined.as_mut().unwrap().doc);
            doc.profile = Some("main".into());
            doc.scopes
                .entry("app".into())
                .or_default()
                .records
                .insert("dev:mac".into(), record(json!({"n":"Laptop"})));
            doc.scopes
                .entry("p:main".into())
                .or_default()
                .records
                .insert(
                    "tabs:mac".into(),
                    record(json!({"tabs":[{"u":url,"r":99}]})),
                );
        }
        let rows = sync.tab_matches("personal", url, now);
        assert!(rows[0].offline);
        assert_eq!(rows[0].space_id, "personal");
        assert!(sync.view_for_space("work").remote_tabs.is_empty());
        let key = sync.widget_groups(now).unwrap()[0].rows[0].key.clone();
        let offer = sync
            .handoff("personal", "mac", url, Some(key.clone()), now)
            .unwrap();
        assert!(offer.offline && offer.widget);
        assert_eq!(offer.source.percent, 0);
        assert!(
            sync.handoff("personal", "mac", url, Some("stale".into()), now)
                .is_none()
        );
        assert!(
            sync.handoff_action(offer.clone(), HandoffChoice::Resume, "new", now)
                .is_none()
        );
        assert!(matches!(
            sync.handoff_action(offer.clone(), HandoffChoice::FromStart, "new", now),
            Some(Action::NewTab { .. })
        ));
        {
            let mut inner = lock(&sync.inner);
            let doc = Arc::make_mut(&mut inner.joined.as_mut().unwrap().doc);
            doc.scopes["app"].records["dev:mac"].v = None;
        }
        assert!(sync.resolve_widget_tab(&key, now).is_none());
        assert!(
            sync.handoff_action(offer, HandoffChoice::FromStart, "new", now)
                .is_none()
        );
        assert_eq!(sync.store.active_tab_id(), "tab");
        assert_eq!(sync.store.tabs().len(), 1);
        assert!(sync.store.tabs()[0].url.is_empty());
    }

    #[test]
    fn a_failed_document_write_does_not_join() {
        let secrets = Arc::new(Secrets::default());
        let sync = phone("no-write", &Arc::new(StandInRelay::default()), &secrets);
        fs::create_dir_all(&sync.doc_file).unwrap();
        let result = pollster::block_on(sync.join_with_phrase(phrase_words(&[6; 32]).join(" ")));
        assert!(result.is_err());
        assert!(!sync.is_joined());
        assert!(lock(&secrets.0).is_empty());
    }

    #[test]
    fn a_failed_key_write_does_not_join() {
        let secrets = Arc::new(Secrets(Default::default(), true));
        let sync = phone("no-key", &Arc::new(StandInRelay::default()), &secrets);
        let result = pollster::block_on(sync.join_with_phrase(phrase_words(&[6; 32]).join(" ")));
        assert_eq!(result, Err(JoinError::Storage));
        assert!(!sync.is_joined());
        assert!(!sync.doc_file.exists());
    }

    #[test]
    fn a_phone_joins_by_phrase_syncs_and_leaves() {
        pollster::block_on(async {
            let relay = Arc::new(StandInRelay::default());
            let secrets = Arc::new(Secrets::default());
            let sync = phone("phrase", &relay, &secrets);
            assert_eq!(sync.view().status, SyncStatus::Off);
            assert_eq!(
                sync.join_with_phrase("too short".into()).await,
                Err(JoinError::Phrase(PhraseProblem::WordCount { count: 2 }))
            );

            let words = phrase_words(&[5; 32]).join(" ");
            sync.join_with_phrase(words.clone()).await.unwrap();
            assert!(sync.is_joined());
            assert_eq!(sync.recovery_phrase().unwrap().join(" "), words);
            // No computer has listed a profile yet: the phone waits, having named itself.
            assert_eq!(sync.view().status, SyncStatus::Waiting);
            assert_eq!(
                sync.view()
                    .devices
                    .iter()
                    .map(|device| device.name.as_str())
                    .collect::<Vec<_>>(),
                ["Test phone"]
            );
            assert!(secrets.read(KEY.into()).unwrap().is_some());

            // A relaunch reads the key and the doc back.
            let again = phone("phrase-again", &relay, &secrets);
            assert!(again.is_joined());

            sync.leave().await;
            assert!(!sync.is_joined());
            assert_eq!(secrets.read(KEY.into()).unwrap(), None);
        });
    }

    #[test]
    fn a_cycle_given_up_mid_way_lets_the_next_one_run() {
        let relay = Arc::new(StandInRelay::default());
        let sync = phone("dropped", &relay, &Arc::new(Secrets::default()));
        pollster::block_on(sync.join_with_phrase(phrase_words(&[6; 32]).join(" "))).unwrap();
        {
            let mut inner = lock(&sync.inner);
            inner.running = Some(AbortHandle::new_pair().0);
            inner.status = SyncStatus::Syncing;
        }
        drop(CycleGuard(&sync));
        assert!(lock(&sync.inner).running.is_none());
        assert_eq!(sync.view().status, SyncStatus::Waiting);
        pollster::block_on(sync.sync_now());
        assert_ne!(sync.view().status, SyncStatus::Syncing);
    }

    #[test]
    fn a_phone_pairs_by_code_with_a_device_already_syncing() {
        pollster::block_on(async {
            let relay = Arc::new(StandInRelay::default());
            let sync = phone("code", &relay, &Arc::new(Secrets::default()));
            let Pairing::Waiting { code, digits } = sync.start_pairing().await else {
                panic!("no code")
            };
            assert_eq!(
                sync.poll_pairing().await,
                Some(Pairing::Waiting {
                    code: code.clone(),
                    digits: digits.clone()
                })
            );
            let computer = crate::sync::pairing::Joining::find(&code, relay.relay())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(computer.digits, digits);
            computer.let_in(&[7; 32]).await.unwrap();
            assert_eq!(sync.poll_pairing().await, None);
            assert!(sync.is_joined());
            assert_eq!(sync.recovery_phrase(), Some(phrase_words(&[7; 32])));
        });
    }

    #[test]
    fn no_answer_reads_as_offline() {
        pollster::block_on(async {
            let relay = Arc::new(StandInRelay::default());
            let sync = phone("offline", &relay, &Arc::new(Secrets::default()));
            sync.join_with_phrase(phrase_words(&[3; 32]).join(" "))
                .await
                .unwrap();
            *relay.offline.lock().unwrap() = true;
            sync.sync_now().await;
            assert_eq!(sync.view().status, SyncStatus::Offline);
        });
    }
}
