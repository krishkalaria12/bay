//! Sync's state and its cycle (sync/engine.ts): sync.json, the sealed state and journal beside it, the chain's key,
//! setting up, joining, leaving, and one cycle through the folder (and the relay). Everything here runs on sync's own
//! thread (`worker`), one thing at a time, so nothing in it races: a request waits for the cycle under way.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use bay_core::sync::bytes::{base64, from_base64};
use bay_core::sync::hlc::Clock;
use bay_core::sync::http::Relay;
use bay_core::sync::keys::{SyncKeys, random_bytes};
use bay_core::sync::pairing::{FindProblem, Joining};
use bay_core::sync::phrase::{PhraseProblem, phrase_entropy, phrase_words};
use bay_core::sync::scope::{
    Adapter, LogFile, Persist, ScopeOptions, ScopeState, restore_journal, sync_scope, visible,
    written_seq,
};
use bay_core::sync::transport::{RelayTransport, Transport};
use bay_state::store::{DEFAULT_SPACE_ID, is_incognito_space};
use bay_state::{Browser, DataDir};
use futures::executor::block_on;
use indexmap::IndexMap;
use serde_json::Value;

use crate::adapters::{
    BookmarksAdapter, BoostsAdapter, DeviceAdapter, DeviceTabsAdapter, HistoryAdapter,
    LinkRulesAdapter, Links, LocalFilesAdapter, PasswordsAdapter, PasswordsState, PinnedAdapter,
    ProfileRecord, SettingsAdapter, SpacesAdapter, history_expired, resolve_link_rule_spaces,
};
use crate::doc::{
    APP_SCOPE, DataTypes, JOURNAL_FILE, MirrorState, ProfileLink, STATE_FILE, SYNC_DOC, SyncDoc,
};
use crate::folder::{FolderInfo, Folders, has_sync_data};
use crate::host::{Host, on_store};
use crate::mirror::MirrorTransport;
use crate::vault::{FolderTransport, Vault};

pub const LOCKED: &str = "Enter your recovery phrase to keep syncing on this device.";
pub const KEYRING_LOCKED: &str =
    "Your secret store is locked. Unlock it to keep syncing on this device.";
pub const KEYRING_UNAVAILABLE: &str =
    "Your secret store is unavailable. Existing sync files have been preserved.";
pub const RESET: &str = "This device is out of sync. Sync may have been reset from another device.";
const METADATA: &str =
    "Couldn't read the saved sync metadata. Existing sync files have been preserved.";
const SAVED_DATA: &str = "Invalid saved sync data. Existing sync files have been preserved.";
const NOT_SET_UP: &str = "Sync isn't set up on this Mac.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SyncStatus {
    #[default]
    Off,
    Starting,
    Updating,
    Updated,
    Stalled,
    Offline,
    Locked,
    Reset,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncedDevice {
    pub id: String,
    pub name: String,
    pub last_seen: Option<i64>,
    pub current: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteTab {
    pub url: String,
    pub title: String,
}

/// Another device's open tabs in a space, for the tab overflow menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteTabs {
    pub device_id: String,
    pub name: String,
    pub tabs: Vec<RemoteTab>,
}

/// A space another device syncs that this one doesn't have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteProfile {
    pub sync_id: String,
    pub name: String,
    pub color: String,
    pub icon: Option<String>,
}

/// What Settings › Sync and the menus show (useSync).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SyncUi {
    pub status: SyncStatus,
    pub enabled: bool,
    pub folder: Option<String>,
    pub types: DataTypes,
    pub profiles: IndexMap<String, ProfileLink>,
    pub last_synced_at: Option<i64>,
    pub error: Option<String>,
    pub pending: i64,
    pub devices: Vec<SyncedDevice>,
    pub remote_tabs: IndexMap<String, Vec<RemoteTabs>>,
    pub remote_profiles: Vec<RemoteProfile>,
    /// Syncing through the relay too, so phones can join.
    pub relay: bool,
    /// Whether this app may reach a relay at all (a test instance reaches only a stand-in).
    pub relay_available: bool,
}

/// How entering the recovery phrase went (PhraseResult and the engine's own refusals).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PhraseOutcome {
    Ok,
    WordCount(usize),
    UnknownWord(String),
    Checksum,
    /// No chain in that folder.
    NoData,
    /// A chain is there, but not this phrase's.
    Mismatch,
    /// The key couldn't be kept.
    Keychain,
    Unavailable,
    Quitting,
    /// The phrase was right but this device's saved state couldn't be read.
    SavedData,
}

/// Where the chain's key is kept: the Keychain, or a test instance's data folder (SyncKeyStore).
pub trait KeyStore: Send + Sync {
    fn load(&self, account: &str) -> Result<Option<Vec<u8>>, bay_secrets::SecretError>;
    fn save(&self, account: &str, secret: &[u8]) -> bool;
    fn delete(&self, account: &str);
}

impl KeyStore for bay_secrets::Secrets {
    fn load(&self, account: &str) -> Result<Option<Vec<u8>>, bay_secrets::SecretError> {
        self.try_sync_key(account)
    }

    fn save(&self, account: &str, secret: &[u8]) -> bool {
        self.save_sync_key(account, secret)
    }

    fn delete(&self, account: &str) {
        self.delete_sync_key(account);
    }
}

/// What sync is given to run: where its files go, where the key is kept, and the relay it may reach.
pub struct Setup {
    pub dir: DataDir,
    pub folders: Folders,
    pub keys: Arc<dyn KeyStore>,
    /// None: no relay at all (a test instance without a stand-in).
    pub relay: Option<Relay>,
}

/// Batches numbered since the sealed state was last saved, kept until a saved state has them: a batch is in here, on
/// disk, before it's written to the folder, so a crash can't reuse its seq.
type JournalMap = IndexMap<String, Vec<LogFile>>;

/// The mirror's files seen on both sides, as a cycle changes them.
type Mirror = Arc<Mutex<MirrorState>>;

struct Journal {
    dir: DataDir,
    entries: Mutex<JournalMap>,
    on_disk: Mutex<bool>,
}

impl Journal {
    fn entries(&self) -> std::sync::MutexGuard<'_, JournalMap> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set_on_disk(&self, on: bool) {
        *self.on_disk.lock().unwrap_or_else(PoisonError::into_inner) = on;
    }

    fn on_disk(&self) -> bool {
        *self.on_disk.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Seals text for this device's own files (SyncNative.sealLocal), base64.
fn seal_local(keys: &SyncKeys, text: &str) -> String {
    base64(&keys.seal(text.as_bytes(), "local", "state"))
}

fn open_local(keys: &SyncKeys, sealed: &str) -> Option<String> {
    let bytes = from_base64(sealed)?;
    String::from_utf8(keys.open(&bytes, "local", "state").ok()?).ok()
}

pub(crate) struct Engine {
    host: Arc<dyn Host>,
    setup: Setup,
    doc: SyncDoc,
    scopes: IndexMap<String, ScopeState>,
    keys: Option<Arc<SyncKeys>>,
    journal: Arc<Journal>,
    state_loaded: bool,
    metadata_error: Option<String>,
    saved_json: String,
    saved_state: Option<String>,
    quit_paused: bool,
    started: bool,
    ui: Arc<Mutex<SyncUi>>,
    passwords: HashMap<String, Arc<Mutex<PasswordsState>>>,
    /// The spaces linked to the chain, as the adapters read them during a cycle.
    links: Arc<Mutex<IndexMap<String, ProfileLink>>>,
    pub force_passwords: bool,
}

impl Engine {
    pub fn new(host: Arc<dyn Host>, setup: Setup, ui: Arc<Mutex<SyncUi>>) -> Self {
        let journal = Arc::new(Journal {
            dir: setup.dir.clone(),
            entries: Mutex::new(IndexMap::new()),
            on_disk: Mutex::new(false),
        });
        Self {
            host,
            setup,
            doc: SyncDoc::default(),
            scopes: IndexMap::new(),
            keys: None,
            journal,
            state_loaded: true,
            metadata_error: None,
            saved_json: String::new(),
            saved_state: None,
            quit_paused: false,
            started: false,
            ui,
            passwords: HashMap::new(),
            links: Arc::new(Mutex::new(IndexMap::new())),
            force_passwords: false,
        }
    }

    pub fn ui(&self) -> SyncUi {
        self.ui
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn status(&self) -> SyncStatus {
        self.ui().status
    }

    /// Whether a cycle may run now.
    pub fn runs(&self) -> bool {
        self.started && self.doc.enabled && self.state_loaded && !self.quit_paused
    }

    // MARK: Launch

    /// Reads sync.json and, with sync on, the key and the sealed state. True when a cycle should follow soon.
    pub fn start(&mut self) -> bool {
        self.started = true;
        self.load();
        self.state_loaded = self.metadata_error.is_none() && !self.doc.enabled;
        let (status, error) = match (&self.metadata_error, self.doc.enabled) {
            (Some(error), _) => (SyncStatus::Locked, Some(error.clone())),
            (None, true) => (SyncStatus::Starting, None),
            (None, false) => (SyncStatus::Off, None),
        };
        self.publish(Some(status), Some(error));
        if self.metadata_error.is_some() || !self.doc.enabled {
            return false;
        }
        let Some(device) = self.doc.device_id.clone() else {
            return false;
        };
        if let Err(error) = self.unlock(&device) {
            self.publish(Some(SyncStatus::Locked), Some(Some(error.into())));
            return false;
        }
        match self.load_state() {
            Ok(()) => {
                self.publish(None, None);
                true
            }
            Err(error) => {
                self.state_loaded = false;
                self.scopes.clear();
                self.publish(Some(SyncStatus::Locked), Some(Some(error)));
                false
            }
        }
    }

    fn load(&mut self) {
        let json = match self.setup.dir.read(SYNC_DOC) {
            Ok(json) => json,
            Err(error) => {
                self.metadata_error = Some(METADATA.into());
                eprintln!("[sync] couldn't read sync.json: {error}");
                return;
            }
        };
        match SyncDoc::parse(json.as_deref()) {
            Ok(doc) => {
                self.doc = doc;
                self.metadata_error = None;
                self.saved_json = json.unwrap_or_default();
            }
            Err(error) => {
                self.metadata_error = Some(METADATA.into());
                eprintln!("[sync] couldn't read sync.json: {error}");
            }
        }
    }

    fn unlock(&mut self, account: &str) -> Result<(), &'static str> {
        match self.setup.keys.load(account) {
            Ok(Some(mut bytes)) => {
                let entropy = <[u8; 32]>::try_from(bytes.as_slice());
                zeroize::Zeroize::zeroize(&mut bytes);
                match entropy {
                    Ok(entropy) => {
                        self.keys = Some(Arc::new(SyncKeys::new(entropy)));
                        Ok(())
                    }
                    Err(_) => Err(LOCKED),
                }
            }
            Ok(None) | Err(bay_secrets::SecretError::Invalid) => Err(LOCKED),
            Err(bay_secrets::SecretError::Locked) => Err(KEYRING_LOCKED),
            Err(bay_secrets::SecretError::Unavailable) => Err(KEYRING_UNAVAILABLE),
        }
    }

    fn forget(&mut self, account: &str) {
        self.setup.keys.delete(account);
        self.keys = None;
    }

    fn open_sealed(&self, name: &str) -> Result<Option<Value>, String> {
        let sealed = self.setup.dir.read(name).map_err(|e| e.to_string())?;
        let Some(sealed) = sealed.filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        let keys = self.keys.as_ref().ok_or(NOT_SET_UP)?;
        let json = open_local(keys, &sealed).ok_or_else(|| {
            format!("Couldn't open {name}. Existing sync files have been preserved.")
        })?;
        match serde_json::from_str(&json) {
            Ok(Value::Object(map)) => Ok(Some(Value::Object(map))),
            _ => Err(format!("Invalid saved sync data in {name}")),
        }
    }

    fn load_state(&mut self) -> Result<(), String> {
        let scopes: IndexMap<String, ScopeState> = match self.open_sealed(STATE_FILE)? {
            None => IndexMap::new(),
            Some(value) => serde_json::from_value(value).map_err(|_| SAVED_DATA.to_owned())?,
        };
        let journal: JournalMap = match self.open_sealed(JOURNAL_FILE)? {
            None => IndexMap::new(),
            Some(mut value) => match value.get_mut("journal").map(Value::take) {
                None | Some(Value::Null) => IndexMap::new(),
                Some(journal) => {
                    serde_json::from_value(journal).map_err(|_| SAVED_DATA.to_owned())?
                }
            },
        };
        if scopes.values().any(|s| s.seq < 0) {
            return Err(SAVED_DATA.into());
        }
        let mut scopes = scopes;
        let device = self.doc.device_id.clone().unwrap_or_default();
        let mut clock = Clock::new(&device, self.doc.clock.as_deref(), now_fn(&self.host));
        let seqs = self.doc.seqs.clone().unwrap_or_default();
        let names: Vec<String> = seqs.keys().chain(journal.keys()).cloned().collect();
        let mut done = HashSet::new();
        for scope in names {
            if !done.insert(scope.clone()) {
                continue;
            }
            let mine: Vec<LogFile> = journal
                .get(&scope)
                .into_iter()
                .flatten()
                .filter(|f| f.device == device)
                .cloned()
                .collect();
            let state = scopes.entry(scope.clone()).or_default();
            restore_journal(
                state,
                &mine,
                &mut clock,
                seqs.get(&scope).copied().unwrap_or(0),
            );
        }
        if !device.is_empty() && !journal.is_empty() {
            self.doc.clock = Some(clock.last());
        }
        self.journal.set_on_disk(!journal.is_empty());
        *self.journal.entries() = journal;
        self.scopes = scopes;
        self.state_loaded = true;
        Ok(())
    }

    /// The scope's persist: its batches join the journal, which is sealed to disk.
    fn persist_scope(&self, scope: &str) -> Option<Persist> {
        let keys = self.keys.clone()?;
        let journal = self.journal.clone();
        let scope = scope.to_owned();
        Some(Arc::new(move |state: &ScopeState| {
            let text = {
                let mut entries = journal.entries();
                let list = entries.entry(scope.clone()).or_default();
                for file in state.journal.iter().flatten() {
                    if !list.iter().any(|f| f.seq == file.seq) {
                        list.push(file.clone());
                    }
                }
                serde_json::to_string(&serde_json::json!({ "journal": &*entries }))
                    .map_err(|e| e.to_string())?
            };
            // On disk before the batches are written: after a crash it's how this device knows the seqs it used.
            journal
                .dir
                .write(JOURNAL_FILE, &seal_local(&keys, &text))
                .map_err(|e| e.to_string())?;
            journal.set_on_disk(true);
            Ok(())
        }))
    }

    fn prune_journal(&self, saved: &IndexMap<String, i64>) {
        let empty = {
            let mut entries = self.journal.entries();
            entries.retain(|scope, list| {
                let floor = saved.get(scope).copied().unwrap_or(0);
                list.retain(|f| f.seq > floor);
                !list.is_empty()
            });
            entries.is_empty()
        };
        if self.journal.on_disk() && empty {
            self.clear_journal();
        }
    }

    fn clear_journal(&self) {
        self.journal.entries().clear();
        self.journal.set_on_disk(false);
        if !self.quit_paused && self.metadata_error.is_none() {
            let _ = self.setup.dir.write(JOURNAL_FILE, "");
        }
    }

    fn metadata_json(&self) -> String {
        let mut doc = self.doc.clone();
        doc.seqs = Some(if self.state_loaded {
            self.scopes
                .iter()
                .map(|(k, s)| (k.clone(), written_seq(s)))
                .collect()
        } else {
            self.doc.seqs.clone().unwrap_or_default()
        });
        doc.to_json()
    }

    fn scopes_json(&self) -> String {
        serde_json::to_string(&self.scopes).unwrap_or_default()
    }

    /// Saves sync.json and, once the state's loaded, the sealed state; the journal entries it covers go.
    pub fn save(&mut self) {
        if self.quit_paused || self.metadata_error.is_some() || !self.started {
            return;
        }
        let json = self.metadata_json();
        if json != self.saved_json {
            match self.setup.dir.write(SYNC_DOC, &json) {
                Ok(()) => self.saved_json = json,
                Err(error) => eprintln!("[sync] couldn't save sync.json: {error}"),
            }
        }
        // Until the state's loaded, the sealed file is the only copy of it: never replace it with nothing.
        if !self.state_loaded {
            return;
        }
        let state = if self.doc.enabled {
            self.scopes_json()
        } else {
            String::new()
        };
        if self.saved_state.as_deref() == Some(state.as_str()) {
            return;
        }
        if state.is_empty() {
            if self.setup.dir.write(STATE_FILE, "").is_ok() {
                self.saved_state = Some(String::new());
            }
            return;
        }
        let Some(keys) = self.keys.clone() else {
            return;
        };
        let seqs: IndexMap<String, i64> = self
            .scopes
            .iter()
            .map(|(k, s)| (k.clone(), s.seq))
            .collect();
        match self.setup.dir.write(STATE_FILE, &seal_local(&keys, &state)) {
            // Only once the state is on disk may the journal entries it covers go.
            Ok(()) => {
                self.saved_state = Some(state);
                self.prune_journal(&seqs);
            }
            Err(error) => eprintln!("[sync] couldn't save the sync state: {error}"),
        }
    }

    // MARK: Quitting

    /// Everything sync has accepted, on disk, before Bay quits; nothing more is written until `resume_after_quit`.
    pub fn prepare_quit(&mut self) -> Result<(), String> {
        self.quit_paused = true;
        // Unopened or unreadable sync files stay untouched when quitting.
        if !self.started || self.metadata_error.is_some() || self.doc.enabled && !self.state_loaded
        {
            return Ok(());
        }
        let metadata = self.metadata_json();
        let loaded = self.doc.enabled && self.state_loaded;
        let state = if loaded {
            self.scopes_json()
        } else {
            String::new()
        };
        let remaining: JournalMap = if loaded {
            self.journal
                .entries()
                .iter()
                .map(|(scope, files)| {
                    let floor = self.scopes.get(scope).map_or(0, |s| s.seq);
                    let left: Vec<LogFile> =
                        files.iter().filter(|f| f.seq > floor).cloned().collect();
                    (scope.clone(), left)
                })
                .filter(|(_, files)| !files.is_empty())
                .collect()
        } else {
            self.journal.entries().clone()
        };
        let mut sealed_state = String::new();
        let mut sealed_journal = String::new();
        if !state.is_empty() {
            let keys = self
                .keys
                .clone()
                .ok_or("Couldn't encrypt the sync state before quitting")?;
            sealed_state = seal_local(&keys, &state);
            if !remaining.is_empty() {
                let text = serde_json::to_string(&serde_json::json!({ "journal": &remaining }))
                    .map_err(|e| e.to_string())?;
                sealed_journal = seal_local(&keys, &text);
            }
        }
        let write = |name: &str, text: &str| {
            self.setup
                .dir
                .write(name, text)
                .map_err(|e| format!("Couldn't save {name}: {e}"))
        };
        // The state must be on disk before the journal entries it covers can go.
        write(STATE_FILE, &sealed_state)?;
        write(JOURNAL_FILE, &sealed_journal)?;
        write(SYNC_DOC, &metadata)?;
        self.saved_json = metadata;
        if self.state_loaded {
            self.saved_state = Some(state);
            let journal = if self.doc.enabled {
                remaining
            } else {
                IndexMap::new()
            };
            self.journal.set_on_disk(!journal.is_empty());
            *self.journal.entries() = journal;
        }
        Ok(())
    }

    /// The quit was called off: sync saves and runs again.
    pub fn resume_after_quit(&mut self) {
        self.quit_paused = false;
        if self.started {
            self.save();
        }
    }

    // MARK: What it shows

    /// Updates what the windows show; `status` and `error` only when given.
    pub fn publish(&mut self, status: Option<SyncStatus>, error: Option<Option<String>>) {
        let summary = if self.doc.enabled {
            Some(self.summarize())
        } else {
            None
        };
        {
            let mut ui = self.ui.lock().unwrap_or_else(PoisonError::into_inner);
            ui.enabled = self.doc.enabled;
            ui.folder = self.doc.folder.clone();
            ui.types = self.doc.types.clone();
            ui.profiles = self.doc.profiles.clone();
            ui.last_synced_at = self.doc.last_synced_at;
            ui.relay = self.doc.relay == Some(true);
            ui.relay_available = self.setup.relay.is_some();
            match summary {
                Some((devices, remote_tabs, remote_profiles)) => {
                    ui.devices = devices;
                    ui.remote_tabs = remote_tabs;
                    ui.remote_profiles = remote_profiles;
                }
                None => {
                    ui.devices.clear();
                    ui.remote_tabs.clear();
                    ui.remote_profiles.clear();
                    ui.pending = 0;
                }
            }
            if let Some(status) = status {
                ui.status = status;
            }
            if let Some(error) = error {
                ui.error = error;
            }
        }
        self.host.changed();
    }

    fn publish_pending(&mut self, pending: i64) {
        self.ui
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pending = pending;
    }

    /// Shows "updating" when called, if sync shows "updated": for a cycle that's taking a while.
    pub fn updating_marker(&self) -> impl Fn() + Send + 'static {
        let (ui, host) = (self.ui.clone(), self.host.clone());
        move || {
            let mut shown = ui.lock().unwrap_or_else(PoisonError::into_inner);
            if shown.status == SyncStatus::Updated {
                shown.status = SyncStatus::Updating;
                drop(shown);
                host.changed();
            }
        }
    }

    #[allow(clippy::type_complexity)]
    fn summarize(
        &self,
    ) -> (
        Vec<SyncedDevice>,
        IndexMap<String, Vec<RemoteTabs>>,
        Vec<RemoteProfile>,
    ) {
        let Some(app) = self.scopes.get(APP_SCOPE) else {
            return Default::default();
        };
        let mut last_seen: HashMap<&str, i64> = HashMap::new();
        for scope in self.scopes.values() {
            for (device, at) in &scope.seen {
                let seen = last_seen.entry(device).or_insert(0);
                *seen = (*seen).max(*at);
            }
        }
        let names: IndexMap<String, String> = visible(app, "dev:")
            .into_iter()
            .map(|(k, v)| {
                let name = v.get("n").and_then(Value::as_str).unwrap_or_default();
                (k["dev:".len()..].to_owned(), name.to_owned())
            })
            .collect();
        let me = self.doc.device_id.as_deref();
        let mut devices: Vec<SyncedDevice> = names
            .iter()
            .map(|(id, name)| SyncedDevice {
                id: id.clone(),
                name: name.clone(),
                last_seen: last_seen.get(id.as_str()).copied(),
                current: Some(id.as_str()) == me,
            })
            .collect();
        devices.sort_by(|a, b| {
            b.current
                .cmp(&a.current)
                .then(b.last_seen.unwrap_or(0).cmp(&a.last_seen.unwrap_or(0)))
        });
        let mut remote_tabs = IndexMap::new();
        for (space, link) in &self.doc.profiles {
            let Some(scope) = self.scopes.get(&format!("p:{}", link.sync_id)) else {
                continue;
            };
            if !link.enabled {
                continue;
            }
            // A device that stopped syncing took its record away; one without a name record is on its way out.
            let tabs: Vec<RemoteTabs> = visible(scope, "tabs:")
                .into_iter()
                .filter_map(|(k, v)| {
                    let device = &k["tabs:".len()..];
                    let tabs: Vec<RemoteTab> = v
                        .get("tabs")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .map(|t| RemoteTab {
                            url: t
                                .get("u")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .into(),
                            title: t
                                .get("t")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .into(),
                        })
                        .collect();
                    if Some(device) == me || !names.contains_key(device) || tabs.is_empty() {
                        return None;
                    }
                    let name = names
                        .get(device)
                        .filter(|n| !n.is_empty())
                        .cloned()
                        .or_else(|| {
                            v.get("n")
                                .and_then(Value::as_str)
                                .filter(|n| !n.is_empty())
                                .map(str::to_owned)
                        })
                        .unwrap_or_else(|| "Unknown Device".into());
                    Some(RemoteTabs {
                        device_id: device.to_owned(),
                        name,
                        tabs,
                    })
                })
                .collect();
            remote_tabs.insert(space.clone(), tabs);
        }
        let linked = self.doc.linked();
        let remote_profiles = visible(app, "prof:")
            .into_iter()
            .filter_map(|(k, v)| {
                let sync_id = k["prof:".len()..].to_owned();
                let record = ProfileRecord::of(&v)?;
                (!linked.contains(&sync_id)).then_some(RemoteProfile {
                    sync_id,
                    name: record.n,
                    color: record.c,
                    icon: record.i,
                })
            })
            .collect();
        (devices, remote_tabs, remote_profiles)
    }

    // MARK: Adapters

    fn links(&self, enabled_only: bool) -> Links {
        let links = self.links.clone();
        Arc::new(move || {
            links
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .filter(|(_, l)| !enabled_only || l.enabled)
                .map(|(id, l)| (id.clone(), l.sync_id.clone()))
                .collect()
        })
    }

    fn share_links(&self) {
        *self.links.lock().unwrap_or_else(PoisonError::into_inner) = self.doc.profiles.clone();
    }

    fn app_adapters(&self, retiring: bool) -> Vec<Box<dyn Adapter>> {
        let device = self.doc.device_id.clone().unwrap_or_default();
        let host = self.host.clone();
        let device_adapter = DeviceAdapter {
            host: host.clone(),
            device,
            retired: retiring,
        };
        if retiring {
            return vec![Box::new(device_adapter)];
        }
        let mut adapters: Vec<Box<dyn Adapter>> = Vec::new();
        if self.doc.types.settings {
            adapters.push(Box::new(SettingsAdapter::new(host.clone())));
            adapters.push(Box::new(LinkRulesAdapter::new(
                host.clone(),
                self.links(false),
            )));
            adapters.push(Box::new(BoostsAdapter::new(
                host.clone(),
                self.setup.dir.clone(),
            )));
        }
        adapters.push(Box::new(SpacesAdapter::new(host, self.links(true))));
        adapters.push(Box::new(device_adapter));
        adapters
    }

    fn profile_adapters(
        &mut self,
        space: &str,
        retiring: bool,
        owns: bool,
    ) -> Vec<Box<dyn Adapter>> {
        let device = self.doc.device_id.clone().unwrap_or_default();
        let host = self.host.clone();
        let t = self.doc.types.clone();
        let tabs = |retired| DeviceTabsAdapter {
            host: host.clone(),
            space: space.to_owned(),
            device: device.clone(),
            retired,
        };
        if retiring {
            return vec![Box::new(tabs(true))];
        }
        let state = self.passwords.entry(space.to_owned()).or_default().clone();
        let mut adapters: Vec<Box<dyn Adapter>> = Vec::new();
        if t.pinned {
            adapters.push(Box::new(PinnedAdapter::new(host.clone(), space)));
            adapters.push(Box::new(LocalFilesAdapter::new(host.clone(), space)));
        }
        // Spaces sharing sign-ins share one profile's bookmarks, history and passwords: one of them syncs those.
        if t.bookmarks && owns {
            adapters.push(Box::new(BookmarksAdapter::new(host.clone(), space)));
        }
        if t.history && owns {
            adapters.push(Box::new(HistoryAdapter::new(host.clone(), space)));
        }
        adapters.push(Box::new(tabs(!t.tabs)));
        if t.passwords && owns {
            adapters.push(Box::new(PasswordsAdapter {
                host: host.clone(),
                space: space.to_owned(),
                forced: self.force_passwords,
                state,
            }));
        }
        adapters
    }

    // MARK: The cycle

    fn vault(&self, folder: &str) -> Result<Vault, String> {
        let keys = self.keys.clone().ok_or(NOT_SET_UP)?;
        if !self.setup.folders.allows(Path::new(folder)) {
            return Err("This copy of Bay can't use that folder.".into());
        }
        Ok(Vault::new(folder, keys))
    }

    fn chain_status(&self, folder: &str) -> Result<&'static str, String> {
        let vault = self.vault(folder)?;
        if !Path::new(folder).is_dir() {
            return Ok("unavailable");
        }
        Ok(if vault.chain_exists() {
            "ok"
        } else {
            "missing"
        })
    }

    /// The folder, and with the relay on, the folder mirrored to the relay so phones read the same chain.
    fn transport(&self, folder: &str) -> Result<(Box<dyn Transport>, Option<Mirror>), String> {
        let on_folder = FolderTransport(self.vault(folder)?);
        match (&self.setup.relay, self.doc.relay == Some(true), &self.keys) {
            (Some(relay), true, Some(keys)) => {
                let state = Arc::new(Mutex::new(self.doc.mirror.clone().unwrap_or_default()));
                Ok((
                    Box::new(MirrorTransport {
                        folder: on_folder,
                        relay: RelayTransport::new(keys.clone(), relay.clone()),
                        state: state.clone(),
                    }),
                    Some(state),
                ))
            }
            _ => Ok((Box::new(on_folder), None)),
        }
    }

    /// One cycle: the app scope, then each linked space's. Errors show as "stalled".
    pub fn cycle(&mut self, retiring: bool) -> Result<(), String> {
        if (self.quit_paused && !retiring) || !self.state_loaded {
            return Ok(());
        }
        let (Some(folder), Some(device)) = (self.doc.folder.clone(), self.doc.device_id.clone())
        else {
            return Ok(());
        };
        if !self.doc.enabled {
            return Ok(());
        }
        let mut clock = Clock::new(&device, self.doc.clock.as_deref(), now_fn(&self.host));
        let result = self.run_cycle(retiring, &folder, &device, &mut clock);
        self.doc.clock = Some(clock.last());
        let result = match result {
            Ok(()) => Ok(()),
            Err(error) => {
                eprintln!("[sync] cycle failed: {error}");
                self.publish(Some(SyncStatus::Stalled), Some(Some(error.clone())));
                Err(error)
            }
        };
        self.save();
        result
    }

    fn run_cycle(
        &mut self,
        retiring: bool,
        folder: &str,
        device: &str,
        clock: &mut Clock,
    ) -> Result<(), String> {
        match self.chain_status(folder)? {
            "unavailable" => {
                self.publish(Some(SyncStatus::Offline), Some(None));
                return Ok(());
            }
            "missing" => {
                self.reset_from_elsewhere();
                return Ok(());
            }
            _ => {}
        }
        let (transport, mirror) = self.transport(folder)?;
        self.share_links();
        let joining = self.doc.joining;
        if self.doc.types.settings {
            self.resolve_link_rules();
        }
        let adapters = self.app_adapters(retiring);
        let options = ScopeOptions {
            persist: self.persist_scope(APP_SCOPE),
            ..ScopeOptions::default()
        };
        let mut app = self.scopes.shift_remove(APP_SCOPE).unwrap_or_else(|| {
            if joining {
                ScopeState::awaiting_remote()
            } else {
                ScopeState::default()
            }
        });
        let result = run_scope(
            APP_SCOPE,
            &mut app,
            &*transport,
            adapters,
            clock,
            device,
            &options,
        );
        let joined = app.joined;
        let mut pending = app.pending;
        self.scopes.insert(APP_SCOPE.into(), app);
        self.keep_mirror(&mirror);
        result?;
        if joined {
            self.link_profiles();
        }
        self.share_links();
        if self.doc.types.settings {
            self.resolve_link_rules();
        }
        let spaces = on_store(&self.host, |b: &mut Browser| {
            b.spaces
                .keys()
                .map(|id| (id.clone(), b.owns_profile_data(id)))
                .collect::<HashMap<String, bool>>()
        })
        .ok_or("Bay is quitting")?;
        for (space, link) in self.doc.profiles.clone() {
            let exists = spaces.contains_key(&space);
            let retire = retiring || link.retire == Some(true) || !exists;
            if !retire && !link.enabled {
                continue;
            }
            let scope = format!("p:{}", link.sync_id);
            let owns = spaces.get(&space).copied().unwrap_or(false);
            let adapters = self.profile_adapters(&space, retire, owns);
            let options = ScopeOptions {
                expired: Some(Arc::new(history_expired)),
                persist: self.persist_scope(&scope),
                ..ScopeOptions::default()
            };
            let mut state = self.scopes.shift_remove(&scope).unwrap_or_default();
            let result = run_scope(
                &scope,
                &mut state,
                &*transport,
                adapters,
                clock,
                device,
                &options,
            );
            pending += state.pending;
            self.scopes.insert(scope.clone(), state);
            self.keep_mirror(&mirror);
            result?;
            if retire {
                if let Some(link) = self.doc.profiles.get_mut(&space) {
                    link.retire = None;
                }
                if !exists {
                    self.scopes.shift_remove(&scope);
                    self.doc.profiles.shift_remove(&space);
                }
            }
        }
        self.doc.last_synced_at = Some(self.host.now());
        if joined {
            self.doc.joining = false;
        }
        self.force_passwords = false;
        self.publish_pending(pending);
        self.publish(Some(SyncStatus::Updated), Some(None));
        Ok(())
    }

    fn keep_mirror(&mut self, mirror: &Option<Mirror>) {
        if let Some(state) = mirror {
            self.doc.mirror = Some(state.lock().unwrap_or_else(PoisonError::into_inner).clone());
        }
    }

    fn resolve_link_rules(&self) {
        let links = (self.links(false))();
        let _ = on_store(&self.host, move |b| resolve_link_rule_spaces(b, &links));
    }

    /// Links each local space to the chain: on joining, to the profile of its name (the default space to the other's
    /// default) so it merges; otherwise to a new one. Spaces gone retire theirs.
    fn link_profiles(&mut self) {
        let Some(app) = self.scopes.get(APP_SCOPE) else {
            return;
        };
        let remote: Vec<(String, ProfileRecord)> = visible(app, "prof:")
            .into_iter()
            .filter_map(|(k, v)| Some((k["prof:".len()..].to_owned(), ProfileRecord::of(&v)?)))
            .collect();
        let Some(spaces) = on_store(&self.host, |b: &mut Browser| {
            b.space_order
                .iter()
                .filter_map(|id| Some((id.clone(), b.spaces.get(id)?.name.clone())))
                .collect::<Vec<_>>()
        }) else {
            return;
        };
        let mut taken = self.doc.linked();
        for (id, name) in &spaces {
            if is_incognito_space(id) || self.doc.profiles.contains_key(id) {
                continue;
            }
            let found = self
                .doc
                .joining
                .then(|| {
                    remote.iter().find(|(sync_id, r)| {
                        !taken.contains(sync_id)
                            && if id == DEFAULT_SPACE_ID {
                                r.d == Some(true)
                            } else {
                                &r.n == name
                            }
                    })
                })
                .flatten()
                .map(|(sync_id, _)| sync_id.clone());
            let sync_id = found.clone().unwrap_or_else(SyncKeys::new_file_id);
            self.doc.profiles.insert(
                id.clone(),
                ProfileLink {
                    sync_id: sync_id.clone(),
                    enabled: true,
                    retire: None,
                },
            );
            taken.insert(sync_id.clone());
            // Read the chain's space before publishing this one's.
            if found.is_some() {
                self.scopes
                    .insert(format!("p:{sync_id}"), ScopeState::awaiting_remote());
            }
        }
        let present: HashSet<&String> = spaces.iter().map(|(id, _)| id).collect();
        for (id, link) in self.doc.profiles.iter_mut() {
            if !present.contains(id) && link.retire != Some(true) {
                link.retire = Some(true);
            }
        }
    }

    fn reset_from_elsewhere(&mut self) {
        self.saved_state = None;
        if let Some(device) = self.doc.device_id.clone() {
            self.forget(&device);
        }
        self.doc = self.doc.turned_off();
        self.scopes.clear();
        self.state_loaded = true;
        self.clear_journal();
        self.save();
        self.publish(Some(SyncStatus::Reset), Some(Some(RESET.into())));
    }

    // MARK: Setup

    pub fn folder_info(&self, path: Option<&str>) -> FolderInfo {
        self.setup.folders.info(path.or(self.doc.folder.as_deref()))
    }

    pub fn set_folder(&mut self, path: &str) {
        if self.doc.enabled || self.quit_paused {
            return;
        }
        self.doc.folder = Some(path.to_owned());
        self.save();
        self.publish(None, None);
    }

    fn begin(&mut self, folder: &str, device: String, joining: bool) {
        self.saved_state = None;
        self.metadata_error = None;
        self.doc = SyncDoc {
            types: self.doc.types.clone(),
            enabled: true,
            folder: Some(folder.to_owned()),
            device_id: Some(device),
            setup_at: Some(self.host.now()),
            joining,
            ..SyncDoc::default()
        };
        self.scopes.clear();
        self.state_loaded = true;
        self.clear_journal();
        self.save();
        self.publish(Some(SyncStatus::Starting), Some(None));
    }

    /// Starts a new chain in the folder, with a new key.
    pub fn turn_on(&mut self, folder: &str) -> Result<(), String> {
        if self.quit_paused {
            return Err("Sync is paused while Bay is quitting. Cancel quit to try again.".into());
        }
        if !self.setup.folders.allows(Path::new(folder)) {
            return Err("Couldn’t use that folder: this copy of Bay can't use it.".into());
        }
        let device = SyncKeys::new_file_id();
        let entropy = random_bytes::<32>();
        if !self.setup.keys.save(&device, &entropy) {
            return Err("Couldn’t save the sync key in the Keychain.".into());
        }
        self.keys = Some(Arc::new(SyncKeys::new(entropy)));
        let made = std::fs::create_dir_all(folder)
            .map_err(|e| e.to_string())
            .and_then(|()| {
                self.vault(folder)?
                    .create_chain()
                    .map_err(|e| e.to_string())
            });
        if let Err(error) = made {
            self.forget(&device);
            return Err(format!("Couldn’t use that folder: {error}"));
        }
        self.begin(folder, device, false);
        Ok(())
    }

    /// Joins the chain in the folder with its recovery phrase, or unlocks this device's when it's locked.
    pub fn enter_phrase(&mut self, folder: &str, text: &str) -> PhraseOutcome {
        if self.quit_paused {
            return PhraseOutcome::Quitting;
        }
        let entropy = match phrase_entropy(text) {
            Ok(entropy) => entropy,
            Err(PhraseProblem::WordCount { count }) => {
                return PhraseOutcome::WordCount(count as usize);
            }
            Err(PhraseProblem::UnknownWord { word }) => return PhraseOutcome::UnknownWord(word),
            Err(PhraseProblem::Checksum) => return PhraseOutcome::Checksum,
        };
        let unlocking = self.doc.enabled && self.status() == SyncStatus::Locked;
        let folder = if unlocking {
            self.doc.folder.clone().unwrap_or_else(|| folder.to_owned())
        } else {
            folder.to_owned()
        };
        if !self.setup.folders.allows(Path::new(&folder)) {
            return PhraseOutcome::NoData;
        }
        let keys = Arc::new(SyncKeys::new(entropy));
        if !Vault::new(&folder, keys.clone()).chain_exists() {
            return if has_sync_data(Path::new(&folder)) {
                PhraseOutcome::Mismatch
            } else {
                PhraseOutcome::NoData
            };
        }
        let device = match (&self.doc.device_id, unlocking) {
            (Some(device), true) => device.clone(),
            _ => SyncKeys::new_file_id(),
        };
        if !self.setup.keys.save(&device, &entropy) {
            return PhraseOutcome::Keychain;
        }
        self.keys = Some(keys);
        if !unlocking {
            self.begin(&folder, device, true);
            return PhraseOutcome::Ok;
        }
        match self.load_state() {
            Ok(()) => {
                self.publish(Some(SyncStatus::Starting), Some(None));
                PhraseOutcome::Ok
            }
            Err(error) => {
                self.state_loaded = false;
                self.scopes.clear();
                self.publish(Some(SyncStatus::Locked), Some(Some(error)));
                PhraseOutcome::SavedData
            }
        }
    }

    /// Leaves the chain: this device's records go first (`retire`), then its key and state; `delete_data` removes
    /// the chain from the folder for every device.
    pub fn stop(&mut self, delete_data: bool, retire: bool) {
        if !self.doc.enabled || self.quit_paused {
            return;
        }
        if retire && self.runs() && self.status() != SyncStatus::Locked {
            let _ = self.cycle(true);
        }
        let folder = self.doc.folder.clone();
        if delete_data
            && let Some(folder) = &folder
            && let Ok(vault) = self.vault(folder)
            && let Err(error) = vault.delete_chain()
        {
            eprintln!("[sync] deleting sync data failed: {error}");
        }
        self.saved_state = None;
        if let Some(device) = self.doc.device_id.clone() {
            self.forget(&device);
        }
        self.doc = self.doc.turned_off();
        self.scopes.clear();
        self.state_loaded = true;
        self.passwords.clear();
        self.clear_journal();
        self.save();
        self.publish(Some(SyncStatus::Off), Some(None));
    }

    pub fn set_type(&mut self, kind: &str, on: bool) {
        if self.quit_paused {
            return;
        }
        self.doc.types.set(kind, on);
        self.save();
        self.publish(None, None);
    }

    pub fn set_profile(&mut self, space: &str, on: bool) {
        if self.quit_paused {
            return;
        }
        let Some(link) = self.doc.profiles.get(space).cloned() else {
            return;
        };
        let next = ProfileLink {
            sync_id: link.sync_id,
            enabled: on,
            retire: (!on).then_some(true),
        };
        self.doc.profiles.insert(space.to_owned(), next);
        self.save();
        self.publish(None, None);
    }

    /// Makes a space for a profile another device syncs; its id.
    pub fn add_remote_profile(&mut self, sync_id: &str) -> Option<String> {
        if self.quit_paused {
            return None;
        }
        let record = self
            .scopes
            .get(APP_SCOPE)?
            .records
            .get(&format!("prof:{sync_id}"))?
            .v
            .as_ref()
            .and_then(ProfileRecord::of)?;
        let id = on_store(&self.host, move |b| {
            let id = b.create_space(&record.n, Some(&record.c), None, record.i.as_deref(), None);
            if let Some(folded) = record.f {
                b.update_space(
                    &id,
                    bay_state::store::SpacePatch {
                        folded: Some(folded),
                        ..Default::default()
                    },
                );
            }
            id
        })?;
        self.doc.profiles.insert(
            id.clone(),
            ProfileLink {
                sync_id: sync_id.to_owned(),
                enabled: true,
                retire: None,
            },
        );
        self.share_links();
        if self.doc.types.settings {
            self.resolve_link_rules();
        }
        self.scopes
            .insert(format!("p:{sync_id}"), ScopeState::awaiting_remote());
        self.save();
        self.publish(None, None);
        Some(id)
    }

    /// Syncs through the relay too, or stops; off, the relay keeps the chain's files until it's on again.
    pub fn set_relay(&mut self, on: bool) {
        self.doc.relay = Some(on);
        if !on {
            self.doc.mirror = None;
        }
        self.save();
        self.publish(None, None);
    }

    // MARK: Phones

    fn relay(&self) -> Option<Relay> {
        self.setup.relay.clone()
    }

    /// The phone waiting under the code it shows.
    pub fn find_phone(&self, code: &str) -> Result<Joining, Found> {
        if self.keys.is_none() || !self.doc.enabled {
            return Err(Found::Locked);
        }
        let relay = self.relay().ok_or(Found::Offline)?;
        match block_on(Joining::find(code, relay)) {
            Ok(Ok(joining)) => Ok(joining),
            Ok(Err(FindProblem::NotFound)) => Err(Found::NotFound),
            Ok(Err(FindProblem::NotVerified)) => Err(Found::NotVerified),
            Ok(Err(FindProblem::Taken)) => Err(Found::Taken),
            Err(_) => Err(Found::Offline),
        }
    }

    /// Lets the phone in once its digits matched, and syncs through the relay from now on.
    pub fn let_phone_in(&mut self, phone: &Joining) -> bool {
        let Some(keys) = self.keys.clone() else {
            return false;
        };
        if block_on(phone.let_in(keys.entropy())).is_err() {
            return false;
        }
        if self.doc.relay != Some(true) {
            self.set_relay(true);
        }
        true
    }

    // MARK: Recovery kit

    /// The recovery phrase's words, while the key is here.
    pub fn recovery_words(&self) -> Option<Vec<String>> {
        Some(phrase_words(self.keys.as_ref()?.entropy()))
    }

    pub fn entropy(&self) -> Option<[u8; 32]> {
        self.keys.as_ref().map(|k| *k.entropy())
    }

    /// Stops for good, as the app goes (stopSyncEngine).
    pub fn close(&mut self) {
        self.started = false;
    }
}

/// How finding a phone went, when it found none to let in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    NotFound,
    NotVerified,
    Taken,
    Locked,
    Offline,
}

fn now_fn(host: &Arc<dyn Host>) -> Box<dyn Fn() -> i64 + Send + Sync> {
    let host = host.clone();
    Box::new(move || host.now())
}

fn run_scope(
    scope: &str,
    state: &mut ScopeState,
    transport: &dyn Transport,
    mut adapters: Vec<Box<dyn Adapter>>,
    clock: &mut Clock,
    device: &str,
    options: &ScopeOptions,
) -> Result<(), String> {
    block_on(sync_scope(
        scope,
        state,
        transport,
        &mut adapters,
        clock,
        device,
        options,
    ))
    .map(|_| ())
    .map_err(|error| error.to_string())
}
