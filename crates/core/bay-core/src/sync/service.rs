//! The phone's sync, running: the chain's key in the secure store, the cycle's doc in the app's documents
//! (`sync/state.json`), joining by a code or the recovery phrase, and leaving. The apps call `sync_now` on their own
//! schedule (every half minute while Bay is in front, a few seconds after a change) and show `view`.

use futures::future::{AbortHandle, Abortable};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
#[cfg(test)]
use std::{fs, path::PathBuf};

use super::handoff::{HandoffChoice, HandoffOffer};
use super::http::{DEFAULT_RELAY, HttpClient, Relay, RelayError};
use super::pairing::{Poll, Waiting};
use super::phone::adapters::StoreAccess;
use super::phone::engine::{
    CycleDeps, RemoteTabs, SyncDoc, SyncTypes, SyncedDevice, run_cycle, synced_devices,
};
use super::phone::saved::SavedDoc;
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
    doc: SyncDoc,
    away: bool,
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
    // Lock saved before inner. Never hold inner across disk writes.
    saved: Arc<Mutex<SavedDoc>>,
    #[cfg(test)]
    doc_file: PathBuf,
    relay_url: String,
    device_name: String,
    bar_title: String,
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
        let (saved, doc) = SavedDoc::load(doc_file.clone());
        let joined = secrets
            .read(KEY.into())
            .ok()
            .flatten()
            .and_then(|stored| from_base64(&stored))
            .and_then(|entropy| <[u8; 32]>::try_from(entropy).ok())
            .map(|entropy| Joined {
                keys: Arc::new(SyncKeys::new(entropy)),
                doc: doc.unwrap_or_else(|| SyncDoc::new(&new_device_id())),
                away: false,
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
            saved: Arc::new(Mutex::new(saved)),
            #[cfg(test)]
            doc_file,
            relay_url: relay_url.unwrap_or_else(|| DEFAULT_RELAY.into()),
            device_name,
            bar_title,
            cycle_lock: Default::default(),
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
        let mut saved = lock(&self.saved);
        let mut inner = lock(&self.inner);
        let Some(joined) = inner.joined.as_mut() else {
            return;
        };
        match kind {
            SyncType::Tabs => joined.doc.types.tabs = on,
            SyncType::Bookmarks => joined.doc.types.bookmarks = on,
            SyncType::History => joined.doc.types.history = on,
        }
        let types = joined.doc.types;
        let result = if joined.away {
            drop(inner);
            saved.save_types(types)
        } else {
            // Holding saved prevents a cycle or another edit from taking this view.
            let mut doc = joined.take_doc();
            drop(inner);
            let result = saved.save(&doc, None, types);
            if result.is_ok() {
                doc.saved();
            }
            lock(&self.inner).joined.as_mut().unwrap().restore(&mut doc);
            result
        };
        if result.is_err() {
            let mut inner = lock(&self.inner);
            if let Some(joined) = &mut inner.joined {
                joined.doc.needs_save = true;
            }
            inner.status = SyncStatus::Failed;
        }
        drop(saved);
        if let Ok(written) = result {
            self.record_bytes(written);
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
        let Some(mut guard) = self.begin(None) else {
            return;
        };
        let deps = self.deps(&guard.keys, Arc::new(ReadOnly(self.store.clone())));
        let _ = run_cycle(&mut guard.doc, &deps, true).await;
        if self.secrets.delete(KEY.into()).is_err() {
            guard.status = SyncStatus::Failed;
            return;
        }
        let mut saved = lock(&self.saved);
        saved.forget();
        let mut inner = lock(&self.inner);
        inner.joined = None;
        inner.status = SyncStatus::Off;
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
        let mut saved = lock(&self.saved);
        if lock(&self.inner).joined.is_some()
            || self
                .secrets
                .read(KEY.into())
                .map_err(|error| error.to_string())?
                .is_some()
        {
            return Err("Already joined".into());
        }
        let written = saved
            .start(doc.clone())
            .map_err(|error| error.to_string())?;
        if let Err(error) = self.secrets.write(KEY.into(), base64(&entropy)) {
            saved.forget();
            return Err(error.to_string());
        }
        let mut inner = lock(&self.inner);
        inner.joined = Some(Joined {
            keys: Arc::new(SyncKeys::new(entropy)),
            doc,
            away: false,
        });
        inner.status = SyncStatus::Waiting;
        drop(inner);
        drop(saved);
        self.record_bytes(written);
        self.notify();
        Ok(())
    }

    fn record_bytes(&self, written: u64) {
        if let Some(telemetry) = self.telemetry.get() {
            telemetry.sync_state_bytes(written, now());
        }
    }

    fn deps(&self, keys: &Arc<SyncKeys>, store: Arc<dyn StoreAccess>) -> CycleDeps {
        let saved = self.saved.clone();
        let telemetry = self.telemetry.get().cloned();
        let inner = self.inner.clone();
        let generation = keys.clone();
        CycleDeps {
            transport: Arc::new(RelayTransport::new(keys.clone(), self.relay())),
            device_name: self.device_name.clone(),
            store,
            bar_title: self.bar_title.clone(),
            history_limit: HISTORY_LIMIT,
            save: Arc::new(move |doc, turn| {
                let mut saved = lock(&saved);
                let types = lock(&inner)
                    .joined
                    .as_ref()
                    .filter(|j| Arc::ptr_eq(&j.keys, &generation))
                    .ok_or("Sync has ended")?
                    .doc
                    .types;
                let written = saved
                    .save(doc, turn, types)
                    .map_err(|error| error.to_string())?;
                drop(saved);
                if let Some(telemetry) = &telemetry {
                    telemetry.sync_state_bytes(written, now());
                }
                Ok(())
            }),
            new_sync_id: Arc::new(new_device_id),
            now: Arc::new(now),
        }
    }

    fn begin(&self, abort: Option<AbortHandle>) -> Option<CycleGuard<'_>> {
        let _saved = lock(&self.saved);
        let mut inner = lock(&self.inner);
        let joined = inner.joined.as_mut()?;
        let guard = CycleGuard {
            sync: self,
            keys: joined.keys.clone(),
            doc: joined.take_doc(),
            status: SyncStatus::Waiting,
        };
        inner.running = abort;
        inner.status = SyncStatus::Syncing;
        Some(guard)
    }

    async fn cycle(&self) {
        let Some(_turn) = self.cycle_lock.try_lock() else {
            return;
        };
        let (abort, registration) = AbortHandle::new_pair();
        let Some(mut guard) = self.begin(Some(abort)) else {
            return;
        };
        self.notify();
        let deps = self.deps(
            &guard.keys,
            Arc::new(StoreForSync(
                self.store.clone(),
                self.reading.get().cloned(),
                self.telemetry.get().cloned(),
            )),
        );
        if let Ok(result) =
            Abortable::new(run_cycle(&mut guard.doc, &deps, false), registration).await
        {
            guard.status = match result {
                Ok(outcome) if outcome.profile => SyncStatus::Synced,
                Ok(_) => SyncStatus::Waiting,
                Err(ScopeError::Relay(RelayError::Offline)) => SyncStatus::Offline,
                Err(_) => SyncStatus::Failed,
            };
        }
    }
}

impl Joined {
    fn take_doc(&mut self) -> SyncDoc {
        let view = self.doc.for_views();
        self.away = true;
        std::mem::replace(&mut self.doc, view)
    }

    fn restore(&mut self, doc: &mut SyncDoc) {
        doc.types = self.doc.types;
        doc.needs_save |= self.doc.needs_save;
        std::mem::swap(&mut self.doc, doc);
        self.away = false;
    }
}

/// Always return the full document, including when the host cancels a suspended relay request.
struct CycleGuard<'a> {
    sync: &'a PhoneSync,
    keys: Arc<SyncKeys>,
    doc: SyncDoc,
    status: SyncStatus,
}

impl Drop for CycleGuard<'_> {
    fn drop(&mut self) {
        let mut inner = lock(&self.sync.inner);
        inner.running = None;
        if let Some(joined) = inner
            .joined
            .as_mut()
            .filter(|j| Arc::ptr_eq(&j.keys, &self.keys))
        {
            joined.restore(&mut self.doc);
            inner.status = self.status;
        }
        drop(inner);
        self.sync.notify();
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

    fn paused(name: &str, method: &'static str) -> Arc<PhoneSync> {
        let relay = Arc::new(StandInRelay::default());
        let mut sync = phone(name, &relay, &Arc::new(Secrets::default()));
        Arc::get_mut(&mut sync).unwrap().http = Arc::new(Pause {
            relay,
            method,
            paused: Default::default(),
        });
        sync.join([7; 32]).unwrap();
        sync
    }

    #[test]
    fn changing_preferences_preserves_an_accepted_batch() {
        let sync = paused("preferences", "PUT");
        let mut cycle = Box::pin(sync.sync_now());
        assert!(
            cycle
                .as_mut()
                .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
                .is_pending()
        );
        let file = sync.doc_file.clone();
        let disk = || SavedDoc::load(file.clone()).1.unwrap();
        let pending = disk();
        assert!(pending.scopes["app"].journal.is_some());
        sync.set_type(SyncType::History, false);
        drop(cycle);
        let saved = disk();
        assert!(!saved.types.history);
        assert_eq!(saved.scopes, pending.scopes);
        assert!(!sync.view().types.history);
        let (store, http, secrets) = (sync.store.clone(), sync.http.clone(), sync.secrets.clone());
        drop(sync);
        let sync = PhoneSync::new(
            store,
            http,
            secrets,
            file.parent()
                .unwrap()
                .parent()
                .unwrap()
                .to_string_lossy()
                .into(),
            "Test phone".into(),
            "Bar".into(),
            Some("https://relay.test".into()),
        );
        assert!(!sync.view().types.history);
        pollster::block_on(sync.sync_now());
        let retried = disk();
        assert_eq!(retried.scopes["app"].seq, pending.scopes["app"].seq);
        assert!(retried.scopes["app"].journal.is_none());
        assert!(!retried.types.history);
    }

    #[test]
    fn a_switch_during_a_successful_cycle_survives_the_final_save() {
        let sync = paused("switch", "GET");
        let mut cycle = Box::pin(sync.sync_now());
        assert!(
            cycle
                .as_mut()
                .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
                .is_pending()
        );
        sync.set_type(SyncType::Tabs, false);
        pollster::block_on(cycle);
        assert!(!sync.view().types.tabs);
        assert!(!SavedDoc::load(sync.doc_file.clone()).1.unwrap().types.tabs);
    }

    #[test]
    fn persistence_failure_blocks_upload_and_retries_the_same_batch() {
        let sync = paused("blocked", "PUT");
        let log = sync.doc_file.with_file_name("changes.log");
        fs::create_dir(&log).unwrap();
        // The first PUT would suspend. A failed append must return before it.
        let mut cycle = Box::pin(sync.sync_now());
        assert!(
            cycle
                .as_mut()
                .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
                .is_ready()
        );
        assert_eq!(sync.view().status, SyncStatus::Failed);
        let pending = lock(&sync.inner).joined.as_ref().unwrap().doc.scopes["app"]
            .journal
            .clone()
            .unwrap();
        fs::remove_dir(log).unwrap();

        let mut retry = Box::pin(sync.sync_now());
        assert!(
            retry
                .as_mut()
                .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
                .is_pending()
        );
        let disk = SavedDoc::load(sync.doc_file.clone()).1.unwrap();
        assert_eq!(disk.scopes["app"].journal.as_ref().unwrap(), &pending);
        drop(retry);
        pollster::block_on(sync.sync_now());
        let synced = SavedDoc::load(sync.doc_file.clone()).1.unwrap();
        assert_eq!(synced.scopes["app"].seq, pending[0].seq);
        assert!(synced.scopes["app"].journal.is_none());
    }

    #[test]
    fn offline_retries_do_not_rewrite_a_pending_batch_and_new_edits_advance_the_sequence() {
        let relay = Arc::new(StandInRelay::default());
        let mut sync = phone("retry", &relay, &Arc::new(Secrets::default()));
        sync.join([8; 32]).unwrap();
        *lock(&relay.offline) = true;
        pollster::block_on(sync.sync_now());
        let first = SavedDoc::load(sync.doc_file.clone()).1.unwrap();
        let batch = &first.scopes["app"].journal.as_ref().unwrap()[0];
        let files = || {
            ["state.json", "changes.log", "changes.head"]
                .map(|name| fs::read(sync.doc_file.with_file_name(name)).unwrap())
        };
        let before = files();
        for _ in 0..3 {
            pollster::block_on(sync.sync_now());
            assert_eq!(sync.view().status, SyncStatus::Offline);
            assert_eq!(files(), before);
        }
        Arc::get_mut(&mut sync).unwrap().device_name = "Renamed".into();
        pollster::block_on(sync.sync_now());
        let second = SavedDoc::load(sync.doc_file.clone()).1.unwrap();
        let queue = second.scopes["app"].journal.as_ref().unwrap();
        assert_eq!(queue.len(), 2);
        assert_eq!(&queue[0], batch);
        assert_eq!(queue[1].seq, batch.seq + 1);
        *lock(&relay.offline) = false;
        pollster::block_on(sync.sync_now());
        let synced = SavedDoc::load(sync.doc_file.clone()).1.unwrap();
        assert_eq!(synced.scopes["app"].seq, queue[1].seq);
        assert!(synced.scopes["app"].journal.is_none());
    }

    #[test]
    fn leaving_during_a_read_retires_the_cycle() {
        let sync = paused("leaving", "GET");
        let mut cycle = Box::pin(sync.sync_now());
        assert!(
            cycle
                .as_mut()
                .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
                .is_pending()
        );
        // A second request must leave the suspended cycle in charge, and a save must not hold up the sync view.
        pollster::block_on(sync.sync_now());
        let saving = lock(&sync.saved);
        assert_eq!(sync.view().status, SyncStatus::Syncing);
        drop(saving);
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
        assert!(!sync.doc_file.with_file_name("changes.log").exists());
        assert!(!sync.doc_file.with_file_name("changes.head").exists());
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
            let doc = &mut inner.joined.as_mut().unwrap().doc;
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
        lock(&sync.inner).joined.as_mut().unwrap().doc.scopes["app"].records["dev:mac"].v = None;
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
        let sync = paused("dropped", "PUT");
        let mut cycle = Box::pin(sync.sync_now());
        assert!(
            cycle
                .as_mut()
                .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
                .is_pending()
        );
        drop(cycle);
        let disk = SavedDoc::load(sync.doc_file.clone()).1.unwrap();
        assert!(disk.scopes["app"].journal.is_some());
        assert_eq!(
            lock(&sync.inner).joined.as_ref().unwrap().doc.scopes,
            disk.scopes
        );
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
