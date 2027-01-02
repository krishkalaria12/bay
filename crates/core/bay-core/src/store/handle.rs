//! `BrowserStore`: the object both apps hold. It keeps the browsing state, applies actions through the reducer,
//! tells the app what changed, and saves `browser.json`: written to a
//! temporary file and moved over the saved one after a quiet moment, periodically during continuous edits,
//! and at once on `flush`.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use indexmap::IndexMap;
use serde::Serialize;
use serde_json::Value;

use super::bookmarks::{
    BOOKMARKS_ROOT, BookmarkFolderChoice, BookmarkListing, bookmark_folders, bookmark_listing,
    bookmark_of, empty_bookmarks, folder_children, is_bookmarked,
};
use super::importing::new_id;
use super::model::{PERSONAL_SPACE_ID, apply_in_place, create_tab, initial_browser_data};
use super::parse::parse_browser_data;
use super::revisions::{Parts, StoreRevisions, parts_of};
use super::types::*;
use super::{Action, TabClose, TabEdit};
use crate::js::site_host;
use crate::settings::transfer::{PreferencePlan, Snapshot};
use crate::tab_trail::TabTrail;
use crate::translation::{TranslationPlan, TranslationRules};

/// Engines supply serialized URLs. Only fragments are local to the browser.
/// Keep the query (including its order and signatures) byte-for-byte intact.
pub fn download_url(address: &str) -> Option<&str> {
    let url = url::Url::parse(address).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    Some(address.split('#').next().unwrap_or_default())
}

/// The saved browsing state, in the app's documents.
pub const STATE_FILE: &str = "browser.json";

/// The version of the document this store writes.
const VERSION: u64 = 2;

/// How long the store has to stay still before its state is written.
const SAVE_DELAY: Duration = Duration::from_millis(400);
/// Five 400 ms windows cap the wait during continuous edits, such as download progress.
const MAX_SAVE_WINDOWS: u32 = 5;

/// Hears that the state changed. Called on the thread that dispatched; the apps hop to their main thread.
#[uniffi::export(with_foreign)]
pub trait StoreObserver: Send + Sync {
    fn changed(&self, revision: u64);
}

/// How the saved state was found when the store opened.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum LoadOutcome {
    /// Read from `browser.json`.
    Loaded,
    /// No saved state: a fresh install.
    Fresh,
    /// A file was there but couldn't be read or decoded; the store starts fresh and leaves it in place.
    Unreadable { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum StoreError {
    #[error("Couldn’t save the browsing state: {reason}")]
    Save { reason: String },
}

struct State {
    // Only the latest toast can undo a close. The store never owns the closed pages.
    latest_close: std::sync::Weak<TabClose>,
    latest_edit: std::sync::Weak<TabEdit>,
    /// Moves on when something is cleared for good: what was taken off a list before can't come back.
    era: u64,
    // Only while there is an undo handle: totals restored by a peer already include older visits.
    pending_history: Vec<std::sync::Weak<super::removal::ListedRemoval>>,
    data: BrowserData,
    trails: HashMap<(String, bool), TabTrail>,
    private_translation: HashMap<String, TranslationRules>,
    revisions: StoreRevisions,
    saved_revision: u64,
    last_saved_bytes: usize,
    /// The state at the last counted change, to check that its parts were the ones named.
    #[cfg(test)]
    counted: BrowserData,
}

impl State {
    fn context(&self) -> Option<(String, bool)> {
        let tab = self.data.shown_tab()?;
        // An empty Private shows no tab, so there is nowhere to jump from.
        (tab.private == self.data.private.showing).then(|| (tab.space_id.clone(), tab.private))
    }

    fn record_visit(&mut self) {
        // The last private tab closing destroys that session's history.
        self.trails.retain(|(space, private), _| {
            self.data
                .all_tabs()
                .any(|tab| tab.space_id == *space && tab.private == *private)
        });
        if let Some(context) = self.context() {
            self.trails
                .entry(context)
                .or_default()
                .record(self.data.shown_tab_id());
        }
    }

    /// Applies an action and says which parts it can have changed, or nothing when it changed none.
    fn apply(&mut self, action: &Action) -> Option<Parts> {
        // Few spaces have a pair, and any change of tab can move one's focus.
        let pairs = self.data.tab_pairs.clone();
        if !super::grid::apply_in_place(&mut self.data, action) {
            return None;
        }
        let mut parts = parts_of(action);
        if pairs != self.data.tab_pairs {
            parts |= Parts::PINS;
        }
        if self
            .latest_close
            .upgrade()
            .is_some_and(|close| close.invalidated_by(action))
        {
            self.latest_close = Default::default();
        }
        Some(parts)
    }

    /// Counts a change to `parts`, `Parts::ALL` for one that reaches everywhere.
    fn did_change(&mut self, parts: Parts) {
        self.private_translation
            .retain(|id, _| self.data.all_tabs().any(|tab| tab.private && tab.id == *id));
        // Only deleting or replacing spaces leaves rules behind, and those changes count as all of it.
        self.data
            .preferences
            .translation_rules
            .retain(|space, _| self.data.spaces.iter().any(|s| s.id == *space));
        super::pairs::focus(&mut self.data);
        self.record_visit();
        self.revisions.advance(parts);
        #[cfg(test)]
        {
            let moved = super::revisions::parts_between(&self.counted, &self.data);
            assert!(
                parts.holds(moved),
                "a change to {moved:?} was counted as {parts:?}"
            );
            self.counted = self.data.clone();
        }
    }

    fn destination(&self, forward: bool) -> Option<((String, bool), usize)> {
        let context = self.context()?;
        let index = self.trails.get(&context)?.destination(forward, |id| {
            self.data
                .all_tabs()
                .any(|tab| tab.id == id && tab.space_id == context.0 && tab.private == context.1)
        })?;
        Some((context, index))
    }
}

#[derive(uniffi::Object)]
pub struct BrowserStore {
    pub(crate) icon_checks: crate::browser::IconChecks,
    pub(super) feeds: super::feeds::Feeds,
    pub(crate) sites: crate::input::discovery::SiteShortcuts,
    pub(crate) search_cache: Mutex<crate::input::search_field::SearchCache>,
    state: Arc<Mutex<State>>,
    file: PathBuf,
    /// Held by whoever writes the file: the save thread, or a flush.
    saving: Arc<Mutex<()>>,
    observers: Mutex<Vec<Arc<dyn StoreObserver>>>,
    saver: SyncSender<()>,
    outcome: LoadOutcome,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn load(file: &Path, fallback: &BrowserData) -> (BrowserData, LoadOutcome) {
    let text = match fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return (fallback.clone(), LoadOutcome::Fresh);
        }
        Err(error) => {
            return (
                fallback.clone(),
                LoadOutcome::Unreadable {
                    reason: error.to_string(),
                },
            );
        }
    };
    let parsed = serde_json::from_str::<Value>(&text)
        .map_err(|error| error.to_string())
        .and_then(|value| {
            let mut data =
                parse_browser_data(&value, fallback).map_err(|error| error.to_string())?;
            if value.get("pinTabs").is_none() {
                super::grid::migrate_legacy_pins(&mut data);
            }
            Ok(data)
        });
    match parsed {
        Ok(data) => (data, LoadOutcome::Loaded),
        Err(reason) => (fallback.clone(), LoadOutcome::Unreadable { reason }),
    }
}

struct NonPrivateTabs<'a>(&'a [BrowserTab]);

impl Serialize for NonPrivateTabs<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().filter(|tab| !tab.private))
    }
}

struct NonPrivateDownloads<'a>(&'a [DownloadItem]);

impl Serialize for NonPrivateDownloads<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().filter(|item| !item.private))
    }
}

struct PersistedActiveTabIds<'a> {
    map: &'a BTreeMap<String, String>,
    tabs: &'a [BrowserTab],
    filter_private: bool,
}

impl Serialize for PersistedActiveTabIds<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if !self.filter_private {
            return self.map.serialize(serializer);
        }
        serializer.collect_map(self.map.iter().filter(|(_, tab_id)| {
            self.tabs
                .iter()
                .any(|tab| !tab.private && &tab.id == *tab_id)
        }))
    }
}

/// Borrowing view of the version-2 `browser.json` document: streams directly to JSON without
/// cloning `BrowserData` or materializing a `serde_json::Value` DOM tree.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PersistedDocument<'a> {
    tabs: NonPrivateTabs<'a>,
    #[serde(skip_serializing_if = "slice_is_empty")]
    tab_groups: &'a [TabGroup],
    #[serde(skip_serializing_if = "slice_is_empty")]
    tab_pairs: &'a [TabPair],
    /// Always serialized (even when empty): a missing table means legacy pre-binding pins, while
    /// an empty table means every pin is intentionally unbound.
    pin_tabs: &'a BTreeMap<String, String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    portable_details: &'a BTreeMap<String, super::portable::SpaceDetails>,
    spaces: &'a [BrowserSpace],
    active_space_id: &'a str,
    active_tab_ids: PersistedActiveTabIds<'a>,
    folders: &'a [BrowserFolder],
    active_tab_id: &'a str,
    history: &'a [HistoryEntry],
    pinned_sites: &'a [PinnedSite],
    bookmarks: &'a BTreeMap<String, Bookmarks>,
    archive: &'a [ArchivedTab],
    downloads: NonPrivateDownloads<'a>,
    preferences: &'a BrowserPreferences,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    link_routes: &'a BTreeMap<String, String>,
    favicons: &'a IndexMap<String, String>,
    left_at: Option<i64>,
    version: u64,
}

fn slice_is_empty<T>(slice: &[T]) -> bool {
    slice.is_empty()
}

/// Serializes `data` directly to the version-2 JSON bytes without cloning `BrowserData` or
/// building an intermediate `serde_json::Value` DOM.
pub(super) fn serialize_document(
    data: &BrowserData,
    capacity_hint: usize,
) -> Result<Vec<u8>, StoreError> {
    let has_private_tabs = data.tabs.iter().any(|tab| tab.private);
    let active_tab_id = if !has_private_tabs
        || data
            .tabs
            .iter()
            .any(|tab| !tab.private && tab.id == data.active_tab_id)
    {
        data.active_tab_id.as_str()
    } else {
        data.tabs
            .iter()
            .rev()
            .find(|tab| !tab.private)
            .map_or("", |tab| tab.id.as_str())
    };
    let document = PersistedDocument {
        tabs: NonPrivateTabs(&data.tabs),
        tab_groups: &data.tab_groups,
        tab_pairs: &data.tab_pairs,
        pin_tabs: &data.pin_tabs,
        portable_details: &data.portable_details,
        spaces: &data.spaces,
        active_space_id: &data.active_space_id,
        active_tab_ids: PersistedActiveTabIds {
            map: &data.active_tab_ids,
            tabs: &data.tabs,
            filter_private: has_private_tabs,
        },
        folders: &data.folders,
        active_tab_id,
        history: &data.history,
        pinned_sites: &data.pinned_sites,
        bookmarks: &data.bookmarks,
        archive: &data.archive,
        downloads: NonPrivateDownloads(&data.downloads),
        preferences: &data.preferences,
        link_routes: &data.link_routes,
        favicons: &data.favicons,
        left_at: data.left_at,
        version: VERSION,
    };
    let mut bytes = Vec::with_capacity(capacity_hint);
    serde_json::to_writer(&mut bytes, &document).map_err(|error| StoreError::Save {
        reason: error.to_string(),
    })?;
    Ok(bytes)
}

/// Saves the newest state when it changed since the last save. `saving` is held throughout, so a slower save of an
/// older state never lands over a newer one, while `state` is released before JSON serialization and disk I/O.
fn save_if_changed(
    state: &Mutex<State>,
    saving: &Mutex<()>,
    file: &Path,
) -> Result<(), StoreError> {
    let _saving = lock(saving);
    let (snapshot, revision, capacity_hint) = {
        let state = lock(state);
        if state.revisions.store == state.saved_revision {
            return Ok(());
        }
        (
            state.data.clone(),
            state.revisions.store,
            state.last_saved_bytes,
        )
    };
    let bytes = serialize_document(&snapshot, capacity_hint)?;
    drop(snapshot);
    crate::disk::replace_file(file, &bytes).map_err(|error| StoreError::Save {
        reason: error.to_string(),
    })?;
    let mut state = lock(state);
    state.saved_revision = state.saved_revision.max(revision);
    state.last_saved_bytes = bytes.len();
    Ok(())
}

impl BrowserStore {
    /// Publish the copy only after its complete document has replaced the old
    /// one. Acquire locks in the same order as the debounced writer and flush,
    /// releasing `state` across JSON serialization and disk `replace_file`.
    pub(super) fn write_copy<T>(
        &self,
        mut apply: impl FnMut(&mut BrowserData) -> Option<T>,
    ) -> Option<T> {
        let (result, revision) = {
            let _saving = lock(&self.saving);
            let mut wrote_disk = false;
            let resync_abandoned = |state_mutex: &Mutex<State>| {
                let (current, rev, cap) = {
                    let state = lock(state_mutex);
                    (
                        state.data.clone(),
                        state.revisions.store,
                        state.last_saved_bytes,
                    )
                };
                if let Ok(bytes) = serialize_document(&current, cap)
                    && crate::disk::replace_file(&self.file, &bytes).is_ok()
                {
                    let mut state = lock(state_mutex);
                    state.saved_revision = state.saved_revision.max(rev);
                    state.last_saved_bytes = bytes.len();
                } else {
                    lock(state_mutex).saved_revision = 0;
                }
            };
            loop {
                let (mut next, base_revision, capacity_hint) = {
                    let state = lock(&self.state);
                    (
                        state.data.clone(),
                        state.revisions.store,
                        state.last_saved_bytes,
                    )
                };
                let Some(result) = apply(&mut next) else {
                    if wrote_disk {
                        resync_abandoned(&self.state);
                    }
                    return None;
                };
                let Ok(bytes) = serialize_document(&next, capacity_hint) else {
                    if wrote_disk {
                        resync_abandoned(&self.state);
                    }
                    return None;
                };
                if lock(&self.state).revisions.store != base_revision {
                    continue;
                }
                if crate::disk::replace_file(&self.file, &bytes).is_err() {
                    if wrote_disk {
                        lock(&self.state).saved_revision = 0;
                    }
                    return None;
                }
                wrote_disk = true;
                let mut state = lock(&self.state);
                if state.revisions.store != base_revision {
                    drop(state);
                    continue;
                }
                state.data = next;
                state.did_change(Parts::ALL);
                state.saved_revision = state.revisions.store;
                state.last_saved_bytes = bytes.len();
                break (result, state.revisions.store);
            }
        };
        self.changed(revision);
        Some(result)
    }

    /// Recheck under the store lock. A page may have claimed the last slot during HTTP.
    pub(crate) fn install_icon(
        &self,
        host: &str,
        uri: String,
        background: Option<u64>,
        publish: impl FnOnce() -> bool,
    ) -> bool {
        let mut installed = false;
        self.edit_parts(Parts::FAVICONS, |data| {
            if let Some(generation) = background
                && (generation != self.icon_checks.generation()
                    || (data.favicons.len() >= super::model::FAVICON_LIMIT
                        && !data.favicons.contains_key(host)))
            {
                return false;
            }
            installed = publish();
            installed
                && apply_in_place(
                    data,
                    &Action::Favicon {
                        host: host.into(),
                        uri: Some(uri),
                    },
                )
        });
        installed
    }

    /// Whether a site has a saved icon, without cloning the full favicons table.
    pub(crate) fn has_favicon(&self, host: &str) -> bool {
        lock(&self.state).data.favicons.contains_key(host)
    }

    pub(super) fn feed_space(&self) -> Option<String> {
        lock(&self.state)
            .context()
            .filter(|(_, private)| !private)
            .map(|(space, _)| space)
    }

    fn edit_translation(
        &self,
        tab_id: &str,
        url: &str,
        edit: impl FnOnce(&mut TranslationRules) -> bool,
    ) -> bool {
        let revision = {
            let mut state = lock(&self.state);
            let Some((private, space)) = state
                .data
                .all_tabs()
                .find(|t| t.id == tab_id && t.url == url)
                .map(|t| (t.private, t.space_id.clone()))
            else {
                return false;
            };
            if crate::translation::site_of(url).is_empty() {
                return false;
            }
            let (map, key) = if private {
                (&mut state.private_translation, tab_id.to_owned())
            } else {
                (&mut state.data.preferences.translation_rules, space)
            };
            let rules = map.entry(key.clone()).or_default();
            let changed = edit(rules);
            if rules.pairs.is_empty() && rules.excluded_sites.is_empty() {
                map.remove(&key);
            }
            if !changed {
                return false;
            }
            state.did_change(Parts::PREFERENCES);
            state.revisions.store
        };
        self.changed(revision);
        true
    }

    fn changed(&self, revision: u64) {
        // The writer reads the latest revision. One pending wakeup covers any number of edits.
        let _ = self.saver.try_send(());
        let observers = lock(&self.observers).clone();
        for observer in observers {
            observer.changed(revision);
        }
    }

    pub(crate) fn read<T>(&self, of: impl FnOnce(&BrowserData) -> T) -> T {
        of(&lock(&self.state).data)
    }

    /// Changes the state in place and tells the observers. `change` says whether it did.
    pub(super) fn edit(&self, change: impl FnOnce(&mut BrowserData) -> bool) -> bool {
        self.edit_parts(Parts::ALL, change)
    }

    /// `edit` for a change that stays within `parts`.
    pub(super) fn edit_parts(
        &self,
        parts: Parts,
        change: impl FnOnce(&mut BrowserData) -> bool,
    ) -> bool {
        self.edit_in_era(parts, |data, _, _| change(data))
    }

    /// `edit_parts` that also hears the era.
    pub(super) fn edit_in_era(
        &self,
        parts: Parts,
        change: impl FnOnce(
            &mut BrowserData,
            u64,
            &mut Vec<std::sync::Weak<super::removal::ListedRemoval>>,
        ) -> bool,
    ) -> bool {
        let revision = {
            let mut state = lock(&self.state);
            let State {
                data,
                era,
                pending_history,
                ..
            } = &mut *state;
            if !change(data, *era, pending_history) {
                return false;
            }
            state.did_change(parts);
            state.revisions.store
        };
        self.changed(revision);
        true
    }

    /// `edit` for a change that can't be taken back: an Undo already on screen no longer works.
    pub(super) fn edit_for_good(&self, change: impl FnOnce(&mut BrowserData) -> bool) -> bool {
        let revision = {
            let mut state = lock(&self.state);
            state.latest_close = Default::default();
            state.latest_edit = Default::default();
            state.era += 1;
            state.pending_history.clear();
            if !change(&mut state.data) {
                return false;
            }
            state.did_change(Parts::ALL);
            state.revisions.store
        };
        self.changed(revision);
        true
    }

    pub(crate) fn discovery_tab(&self, id: &str) -> Option<BrowserTab> {
        lock(&self.state)
            .data
            .tabs
            .iter()
            .find(|t| t.id == id && !t.private)
            .cloned()
    }

    /// The whole state, for the core's own readers (sync's adapters).
    pub(crate) fn snapshot(&self) -> BrowserData {
        lock(&self.state).data.clone()
    }

    /// Reads the state and its current revisions under the store lock without cloning `BrowserData`.
    pub(crate) fn read_state<R>(&self, read: impl FnOnce(&BrowserData, &StoreRevisions) -> R) -> R {
        let state = lock(&self.state);
        read(&state.data, &state.revisions)
    }
}

#[uniffi::export]
impl BrowserStore {
    /// Opens the store on the app's documents directory. `new_tab_id` and `now` make the blank tab a fresh install
    /// (or an unreadable file) starts with.
    #[uniffi::constructor]
    pub fn open(documents_dir: String, new_tab_id: String, now: i64) -> Arc<Self> {
        let file = Path::new(&documents_dir).join(STATE_FILE);
        let fallback = initial_browser_data(
            create_tab(&new_tab_id, now, "", false, PERSONAL_SPACE_ID),
            BrowserPreferences::default(),
        );
        let (data, outcome) = load(&file, &fallback);
        let mut state = State {
            latest_close: Default::default(),
            latest_edit: Default::default(),
            era: 0,
            pending_history: Vec::new(),
            #[cfg(test)]
            counted: data.clone(),
            data,
            revisions: Default::default(),
            saved_revision: 0,
            last_saved_bytes: 0,
            trails: HashMap::new(),
            private_translation: HashMap::new(),
        };
        state.record_visit();
        let state = Arc::new(Mutex::new(state));
        let (sender, receiver) = mpsc::sync_channel(1);
        let saving = Arc::new(Mutex::new(()));
        let (saver_state, saver_saving, saver_file) =
            (Arc::clone(&state), Arc::clone(&saving), file.clone());
        thread::Builder::new()
            .name("bay-store-save".into())
            .spawn(move || {
                while receiver.recv().is_ok() {
                    // An isolated change needs just one quiet interval. During a burst
                    // sample the one-slot queue at fixed intervals, so frequent changes
                    // neither wake the writer repeatedly nor reset the entire wait.
                    match receiver.recv_timeout(SAVE_DELAY) {
                        Err(RecvTimeoutError::Disconnected) => return,
                        Err(RecvTimeoutError::Timeout) => {}
                        Ok(()) => {
                            for _ in 1..MAX_SAVE_WINDOWS {
                                thread::sleep(SAVE_DELAY);
                                match receiver.try_recv() {
                                    Ok(()) => continue,
                                    Err(TryRecvError::Empty) => break,
                                    Err(TryRecvError::Disconnected) => return,
                                }
                            }
                        }
                    }
                    // A failed save stays dirty and is tried again after the next change or flush.
                    let _ = save_if_changed(&saver_state, &saver_saving, &saver_file);
                }
            })
            .expect("the save thread starts");
        Arc::new(Self {
            icon_checks: crate::browser::IconChecks::new(Path::new(&documents_dir), now),
            feeds: super::feeds::Feeds::new(&file),
            sites: crate::input::discovery::SiteShortcuts::open(file.parent()),
            search_cache: Mutex::new(Default::default()),
            state,
            file,
            saving,
            observers: Mutex::new(Vec::new()),
            saver: sender,
            outcome,
        })
    }

    /// How the saved state was found when the store opened.
    pub fn load_outcome(&self) -> LoadOutcome {
        self.outcome.clone()
    }

    /// Site data is cleared by the phone's engine, outside the store.
    pub fn clear_icon_checks(&self) {
        self.icon_checks.clear();
    }

    /// Applies an action. Returns whether it changed anything; observers hear of each change.
    pub fn dispatch(&self, action: Action) -> bool {
        let revision = {
            let mut state = lock(&self.state);
            if matches!(action, Action::ClearHistory { .. }) {
                // A site may have only a cached miss, even when the history is empty.
                self.clear_icon_checks();
            }
            let Some(parts) = state.apply(&action) else {
                return false;
            };
            if matches!(action, Action::ClearHistory { .. }) {
                state.era += 1;
                state.pending_history.clear();
            }
            if let Action::SyncHistory { entries, removed } = &action {
                if !removed.is_empty() {
                    self.clear_icon_checks();
                }
                state.pending_history.retain(|pending| {
                    let Some(removal) = pending.upgrade() else {
                        return false;
                    };
                    removal.include_synced(entries, removed);
                    true
                });
            }
            if let Action::DeleteSpace { id, .. } = &action {
                self.clear_icon_checks();
                self.sites.clear(Some(id));
                self.feeds.clear(id);
            }
            state.did_change(parts);
            state.revisions.store
        };
        self.changed(revision);
        true
    }

    /// Open a History selection in list order behind the current page. Already-open URLs
    /// still get a new tab. Only return IDs that the host should queue for background loading.
    pub fn open_history_tabs(&self, space_id: String, urls: Vec<String>, now: i64) -> Vec<String> {
        let selected: std::collections::HashSet<_> = urls.into_iter().collect();
        let mut opened = Vec::new();
        self.edit_parts(Parts::TABS, |data| {
            if data.active_space_id != space_id {
                return false;
            }
            for entry in &data.history {
                if entry.space_id == space_id && selected.contains(&entry.url) {
                    let id = new_id();
                    data.tabs
                        .push(create_tab(&id, now, &entry.url, false, &space_id));
                    opened.push(id);
                }
            }
            !opened.is_empty()
        });
        opened
    }

    /// Restore in selection order, retaining each jump in the tab trail but publishing only
    /// the final selection. Intermediate pages must not acquire their own live renderers.
    pub fn restore_tabs(&self, ids: Vec<String>, now: i64) -> u32 {
        let mut restored = 0;
        let revision = {
            let mut state = lock(&self.state);
            for id in ids {
                let action = Action::RestoreTab {
                    id,
                    restored_id: new_id(),
                    now,
                };
                if let Some(parts) = state.apply(&action) {
                    state.did_change(parts);
                    restored += 1;
                }
            }
            state.revisions.store
        };
        if restored > 0 {
            self.changed(revision);
        }
        restored
    }

    pub fn can_jump_tab(&self, forward: bool) -> bool {
        lock(&self.state).destination(forward).is_some()
    }

    /// Move the cursor and select the corresponding live tab in one observable change.
    pub fn jump_tab(&self, forward: bool, now: i64) -> bool {
        let revision = {
            let mut state = lock(&self.state);
            let Some((context, index)) = state.destination(forward) else {
                return false;
            };
            let Some(id) = state
                .trails
                .get_mut(&context)
                .and_then(|trail| trail.jump(index))
            else {
                return false;
            };
            if !apply_in_place(&mut state.data, &Action::ActivateTab { id, now }) {
                return false;
            }
            state.did_change(Parts::TABS | Parts::PINS);
            state.revisions.store
        };
        self.changed(revision);
        true
    }

    /// Apply a supported edit and retain its inverse only for the lifetime of the Undo toast.
    pub fn edit_tabs(&self, action: Action) -> Option<Arc<TabEdit>> {
        let (edit, revision) = {
            let mut state = lock(&self.state);
            let edit = Arc::new(TabEdit::apply(&mut state.data, &action)?);
            state.latest_close = Default::default();
            state.latest_edit = Arc::downgrade(&edit);
            state.did_change(Parts::ALL);
            (edit, state.revisions.store)
        };
        self.changed(revision);
        Some(edit)
    }

    pub fn undo_tab_edit(&self, edit: Arc<TabEdit>) -> bool {
        let revision = {
            let mut state = lock(&self.state);
            if !state.latest_edit.ptr_eq(&Arc::downgrade(&edit)) {
                return false;
            }
            state.latest_edit = Default::default();
            if !edit.restore(&mut state.data) {
                return false;
            }
            state.did_change(Parts::ALL);
            state.revisions.store
        };
        self.changed(revision);
        true
    }

    /// Closes cards together: those of the fallback's space, and any private ones, which leave nothing behind. Only
    /// normal pages produce an Undo handle.
    pub fn close_tabs(
        &self,
        ids: Vec<String>,
        fallback: BrowserTab,
        archive: bool,
        now: i64,
    ) -> Option<Arc<TabClose>> {
        let (close, revision) = {
            let mut state = lock(&self.state);
            let private = state.data.private.close(&ids);
            let close = TabClose::apply(&mut state.data, &ids, fallback, archive, now);
            if private == 0 && close.is_none() {
                return None;
            }
            // Blank and private closes don't replace the current Undo toast.
            let close = close.filter(|close| close.count() > 0).map(Arc::new);
            if let Some(close) = &close {
                state.latest_close = Arc::downgrade(close);
                state.latest_edit = Default::default();
            }
            state.did_change(Parts::ALL);
            (close, state.revisions.store)
        };
        self.changed(revision);
        close
    }

    /// Archives every page open in a space together, those opened from its pins too; the pins stay. What is left is
    /// the space's start tab: the one it has, else a new one (`new_tab_id`). `undo_close` brings all of it back, in
    /// its order, groups and pairs. `None` when the space has no page open.
    pub fn archive_space(
        &self,
        space_id: String,
        new_tab_id: String,
        now: i64,
    ) -> Option<Arc<TabClose>> {
        let ids: Vec<String> = lock(&self.state)
            .data
            .tabs
            .iter()
            .filter(|tab| tab.space_id == space_id && !tab.url.is_empty())
            .map(|tab| tab.id.clone())
            .collect();
        let start = create_tab(&new_tab_id, now, "", false, &space_id);
        self.close_tabs(ids, start, true, now)
    }

    /// Restore the original session keys in one change. A stale Undo is a no-op.
    pub fn undo_close(&self, close: Arc<TabClose>) -> u32 {
        let revision = {
            let mut state = lock(&self.state);
            if !state.latest_close.ptr_eq(&Arc::downgrade(&close))
                || !close.restore(&mut state.data)
            {
                return 0;
            }
            state.latest_close = Default::default();
            state.did_change(Parts::ALL);
            state.revisions.store
        };
        self.changed(revision);
        close.count()
    }

    /// Writes the newest state now, when it changed since the last write: as the app leaves the foreground.
    pub fn flush(&self) -> Result<(), StoreError> {
        save_if_changed(&self.state, &self.saving, &self.file)
    }

    pub fn observe(&self, observer: Arc<dyn StoreObserver>) {
        lock(&self.observers).push(observer);
    }

    /// Counts every change since the store opened.
    pub fn revision(&self) -> u64 {
        lock(&self.state).revisions.store
    }

    /// The revision each part of the store last changed at, so an app reads back only what a change moved. Read it
    /// before the parts: one that changes in between is then read again after its own notice.
    pub fn revisions(&self) -> StoreRevisions {
        lock(&self.state).revisions
    }

    pub fn spaces(&self) -> Vec<BrowserSpace> {
        lock(&self.state).data.spaces.clone()
    }

    pub fn active_space_id(&self) -> String {
        lock(&self.state).data.active_space_id.clone()
    }

    /// The tab on screen. An empty Private has none: then it is the space's, underneath.
    pub fn active_tab_id(&self) -> String {
        self.read(|data| data.shown_tab_id().to_owned())
    }

    /// Every space's tabs in list order, then the private ones: for finding a tab by its id. What people see comes from
    /// `side_tabs`, which never mixes the two.
    pub fn tabs(&self) -> Vec<BrowserTab> {
        self.read(|data| data.all_tabs().cloned().collect())
    }

    /// A space's tabs, in list order. Never a private one.
    pub fn space_tabs(&self, space_id: String) -> Vec<BrowserTab> {
        lock(&self.state)
            .data
            .tabs
            .iter()
            .filter(|tab| tab.space_id == space_id)
            .cloned()
            .collect()
    }

    pub fn folders(&self, space_id: String) -> Vec<BrowserFolder> {
        lock(&self.state)
            .data
            .folders
            .iter()
            .filter(|folder| folder.space_id == space_id)
            .cloned()
            .collect()
    }

    pub fn pinned_sites(&self, space_id: String) -> Vec<PinnedSite> {
        lock(&self.state)
            .data
            .pinned_sites
            .iter()
            .filter(|site| site.space_id == space_id)
            .cloned()
            .collect()
    }

    /// Stacks and their cards follow the same order as the switcher.
    pub fn tab_groups(&self, space_id: String) -> Vec<TabGroup> {
        lock(&self.state)
            .data
            .tab_groups
            .iter()
            .filter(|group| group.space_id == space_id)
            .cloned()
            .collect()
    }

    pub fn tab_pairs(&self, space_id: String) -> Vec<TabPair> {
        lock(&self.state)
            .data
            .tab_pairs
            .iter()
            .filter(|pair| pair.space_id == space_id)
            .cloned()
            .collect()
    }

    /// Stable pin ID to live page ID. The home address stays on the pin.
    pub fn pin_tabs(&self, space_id: String) -> HashMap<String, String> {
        let state = lock(&self.state);
        state
            .data
            .pinned_sites
            .iter()
            .filter(|site| site.space_id == space_id)
            .filter_map(|site| Some((site.id.clone(), state.data.pin_tabs.get(&site.id)?.clone())))
            .collect()
    }

    /// Sharing is read-only and always excludes private pages, regardless of the selection UI.
    pub fn share_tab_urls(&self, ids: Vec<String>) -> Vec<String> {
        let selected: std::collections::HashSet<_> = ids.into_iter().collect();
        lock(&self.state)
            .data
            .tabs
            .iter()
            .filter(|tab| {
                !tab.private && selected.contains(&tab.id) && download_url(&tab.url).is_some()
            })
            .map(|tab| tab.url.clone())
            .collect()
    }

    /// Only cached tab titles contribute. No engine or stored badge needs refreshing.
    pub fn pin_badges(
        &self,
        space_id: String,
    ) -> std::collections::HashMap<String, super::pins::PinBadge> {
        super::pins::pin_badges(&lock(&self.state).data, &space_id)
    }

    /// The pinned tabs at the top of the search sheet.
    pub fn search_pins(&self, space_id: String) -> Vec<super::pins::SearchPin> {
        super::pins::search_pins(&lock(&self.state).data, &space_id)
    }

    pub fn folder_preview(
        &self,
        space_id: String,
        folder_id: String,
        bookmarks: bool,
    ) -> Vec<super::pins::FolderPreviewItem> {
        super::pins::folder_preview(&lock(&self.state).data, &space_id, &folder_id, bookmarks)
    }

    /// A page of a space's history, newest first, narrowed to entries whose title or address holds `query`.
    pub fn history(
        &self,
        space_id: String,
        query: String,
        offset: u32,
        limit: u32,
    ) -> Vec<HistoryEntry> {
        let query = query.to_lowercase();
        lock(&self.state)
            .data
            .history
            .iter()
            .filter(|entry| entry.space_id == space_id)
            .filter(|entry| {
                query.is_empty()
                    || entry.title.to_lowercase().contains(&query)
                    || entry.url.to_lowercase().contains(&query)
            })
            .skip(offset as usize)
            .take(limit as usize)
            .cloned()
            .collect()
    }

    pub fn bookmarks(&self, space_id: String) -> Bookmarks {
        lock(&self.state)
            .data
            .bookmarks
            .get(&space_id)
            .cloned()
            .unwrap_or_else(empty_bookmarks)
    }

    /// The bookmarks sheet's rows: a folder of the space's tree, or the links matching `query` from all of it.
    pub fn bookmark_listing(
        &self,
        space_id: String,
        folder_id: String,
        query: String,
    ) -> BookmarkListing {
        let state = lock(&self.state);
        match state.data.bookmarks.get(&space_id) {
            Some(tree) => bookmark_listing(tree, &folder_id, &query),
            None => bookmark_listing(&empty_bookmarks(), &folder_id, &query),
        }
    }

    /// A space's archive, newest first.
    pub fn archive(&self, space_id: String) -> Vec<ArchivedTab> {
        lock(&self.state)
            .data
            .archive
            .iter()
            .filter(|tab| tab.tab.space_id == space_id)
            .cloned()
            .collect()
    }

    /// Newest first.
    pub fn downloads(&self) -> Vec<DownloadItem> {
        lock(&self.state).data.downloads.clone()
    }

    /// Active transfers first, then saved copies newest first. The host verifies
    /// each file (including MediaStore URIs and relocated iOS containers).
    pub fn download_matches(
        &self,
        address: String,
        profile: String,
        is_private: bool,
    ) -> Vec<DownloadItem> {
        let Some(key) = download_url(&address) else {
            return vec![];
        };
        if profile.is_empty() {
            return vec![];
        }
        let mut matches: Vec<_> = lock(&self.state)
            .data
            .downloads
            .iter()
            .filter(|item| {
                item.private == is_private
                    && item.profile.as_ref() == Some(&profile)
                    && (item.state == DownloadState::Downloading
                        || (item.state == DownloadState::Finished && item.path.is_some()))
                    && download_url(&item.url) == Some(key)
            })
            .cloned()
            .collect();
        matches.sort_by_key(|item| item.state != DownloadState::Downloading);
        matches
    }

    pub fn space_routes(&self) -> Vec<crate::input::space_routes::SpaceRoute> {
        lock(&self.state)
            .data
            .link_routes
            .iter()
            .map(
                |(domain, space_id)| crate::input::space_routes::SpaceRoute {
                    domain: domain.clone(),
                    space_id: space_id.clone(),
                },
            )
            .collect()
    }

    pub fn space_route(
        &self,
        url: String,
        privately: bool,
    ) -> Option<crate::input::space_routes::SpaceRoute> {
        use crate::input::space_routes::{SpaceRoute, eligible_tab_link, link_domain};
        if privately || !eligible_tab_link(&url) {
            return None;
        }
        let host = link_domain(&url)?;
        // Walk whole labels from the most specific host to its parents. Avoid cloning the full
        // rule list for each navigation or sheet redraw.
        let state = lock(&self.state);
        let mut domain = host.as_str();
        loop {
            if let Some(space_id) = state.data.link_routes.get(domain) {
                return Some(SpaceRoute {
                    domain: domain.to_owned(),
                    space_id: space_id.clone(),
                });
            }
            domain = domain.split_once('.')?.1;
        }
    }

    /// Assign a domain to a live Space or remove its override. Never persist an address.
    pub fn set_space_route(&self, domain: String, space_id: Option<String>) -> bool {
        let Some(key) = crate::input::space_routes::domain_key(&domain) else {
            return false;
        };
        let revision = {
            let mut state = lock(&self.state);
            if state.data.link_routes.get(&key) == space_id.as_ref() {
                return false;
            }
            if let Some(id) = space_id {
                if !state.data.spaces.iter().any(|space| space.id == id) {
                    return false;
                }
                state.data.link_routes.insert(key, id);
            } else {
                state.data.link_routes.remove(&key);
            }
            state.did_change(Parts::NONE);
            state.revisions.store
        };
        self.changed(revision);
        true
    }

    /// Previews are read-only. Confirmation revalidates the exact document and
    /// name under the store lock and publishes a single revision.
    pub fn preview_space_import(
        &self,
        document: String,
    ) -> Option<crate::portable_space::SpacePreview> {
        super::portable::preview_import(&lock(&self.state).data, &document)
    }

    pub fn preview_space_export(
        &self,
        space_id: String,
    ) -> Option<crate::portable_space::SpacePreview> {
        super::portable::preview_export(&lock(&self.state).data, &space_id)
    }

    pub fn import_space(&self, document: String, expected_name: String, now: i64) -> bool {
        let revision = {
            let mut state = lock(&self.state);
            if super::portable::import(&mut state.data, &document, &expected_name, now).is_none() {
                return false;
            }
            state.did_change(Parts::ALL);
            state.revisions.store
        };
        self.changed(revision);
        true
    }

    pub fn translation_plan(
        &self,
        tab_id: &str,
        url: &str,
        source: &str,
        installed_target: Option<String>,
    ) -> TranslationPlan {
        let state = lock(&self.state);
        let Some(tab) = state
            .data
            .all_tabs()
            .find(|t| t.id == tab_id && t.url == url)
        else {
            return TranslationPlan::default();
        };
        let rules = if tab.private {
            state.private_translation.get(tab_id)
        } else {
            state.data.preferences.translation_rules.get(&tab.space_id)
        };
        rules.map_or_else(TranslationPlan::default, |r| {
            r.plan(url, source, installed_target.as_deref())
        })
    }

    pub fn set_translation_pair(
        &self,
        tab_id: &str,
        url: &str,
        source: &str,
        target: &str,
        enabled: bool,
    ) -> bool {
        self.edit_translation(tab_id, url, |rules| rules.set_pair(source, target, enabled))
    }

    pub fn set_translation_excluded(&self, tab_id: &str, url: &str, excluded: bool) -> bool {
        self.edit_translation(tab_id, url, |rules| rules.set_excluded(url, excluded))
    }

    pub fn preferences(&self) -> BrowserPreferences {
        lock(&self.state).data.preferences.clone()
    }

    pub fn preference_export(&self) -> Arc<PreferencePlan> {
        Arc::new(Snapshot::mobile(&lock(&self.state).data.preferences).export())
    }

    pub fn preference_preview(&self, bytes: Vec<u8>) -> Option<Arc<PreferencePlan>> {
        let current = Snapshot::mobile(&lock(&self.state).data.preferences);
        current.preview(&bytes).map(Arc::new)
    }

    pub fn apply_preferences(&self, plan: Arc<PreferencePlan>, keys: Vec<String>) -> bool {
        let revision = {
            let mut state = lock(&self.state);
            if plan
                .apply_mobile(&mut state.data.preferences, &keys)
                .is_none()
            {
                return false;
            }
            state.did_change(Parts::PREFERENCES);
            state.revisions.store
        };
        self.changed(revision);
        true
    }

    /// What a page follows: its site's own setting, else every global choice.
    pub fn site_setting(&self, url: String) -> SiteSetting {
        lock(&self.state)
            .data
            .preferences
            .site_settings
            .get(&site_host(&url))
            .cloned()
            .unwrap_or(SiteSetting::EMPTY)
    }

    /// The font a page shows in: its site's own, else the one set for all websites.
    pub fn site_font(&self, url: String) -> SiteFont {
        let state = lock(&self.state);
        let preferences = &state.data.preferences;
        preferences
            .site_settings
            .get(&site_host(&url))
            .and_then(|setting| setting.font)
            .unwrap_or(preferences.site_font)
    }

    /// The elements hidden on a page's site, as selectors.
    pub fn hidden_selectors(&self, url: String) -> Vec<String> {
        let host = crate::input::url::host_of(&url);
        lock(&self.state)
            .data
            .preferences
            .hidden_elements
            .get(&host)
            .cloned()
            .unwrap_or_default()
    }

    /// Whether a space's bookmarks hold this address.
    pub fn is_bookmarked(&self, space_id: String, url: String) -> bool {
        lock(&self.state)
            .data
            .bookmarks
            .get(&space_id)
            .is_some_and(|bookmarks| is_bookmarked(bookmarks, &url))
    }

    /// A space's bookmarks as the drawer lists them, with the folders in `open` opened.
    pub fn bookmark_tree_rows(
        &self,
        space_id: String,
        open: Vec<String>,
    ) -> Vec<super::bookmarks::BookmarkTreeRow> {
        let state = lock(&self.state);
        match state.data.bookmarks.get(&space_id) {
            Some(tree) => super::bookmarks::bookmark_tree_rows(tree, &open),
            None => Vec::new(),
        }
    }

    /// Where a bookmark dragged in the drawer goes when dropped beside another row.
    pub fn bookmark_drop(
        &self,
        space_id: String,
        id: String,
        target: String,
        after: bool,
    ) -> Option<BookmarkDrop> {
        let state = lock(&self.state);
        super::bookmarks::bookmark_drop(state.data.bookmarks.get(&space_id)?, &id, &target, after)
    }

    /// A space's folders to save a bookmark into, the top first.
    pub fn bookmark_folders(&self, space_id: String) -> Vec<BookmarkFolderChoice> {
        let state = lock(&self.state);
        match state.data.bookmarks.get(&space_id) {
            Some(tree) => bookmark_folders(tree),
            None => bookmark_folders(&empty_bookmarks()),
        }
    }

    /// Where a page is saved: in the space showing if it's there, else the first other space that has it.
    pub fn bookmark_location(&self, url: String) -> Option<BookmarkLocation> {
        let state = lock(&self.state);
        let data = &state.data;
        data.spaces_showing_first().find_map(|space_id| {
            let node = bookmark_of(data.bookmarks.get(space_id)?, &url)?;
            let BookmarkNode::Url {
                id,
                parent_id,
                title,
                ..
            } = node
            else {
                return None;
            };
            Some(BookmarkLocation {
                space_id: space_id.to_owned(),
                id: id.clone(),
                parent_id: parent_id.clone(),
                title: title.clone(),
            })
        })
    }

    /// The folder a new bookmark in a space starts in: where its newest bookmark went, else the top.
    pub fn last_bookmark_folder(&self, space_id: String) -> String {
        let state = lock(&self.state);
        let Some(tree) = state.data.bookmarks.get(&space_id) else {
            return BOOKMARKS_ROOT.into();
        };
        tree.values()
            .filter_map(|node| match node {
                BookmarkNode::Url {
                    parent_id,
                    added_at,
                    ..
                } => Some((added_at, parent_id)),
                BookmarkNode::Folder { .. } => None,
            })
            .max_by_key(|(added_at, _)| **added_at)
            .map(|(_, parent)| parent.clone())
            .filter(|parent| folder_children(tree, parent).is_some())
            .unwrap_or_else(|| BOOKMARKS_ROOT.into())
    }

    /// Each site's saved icon, by host without "www.".
    pub fn favicons(&self) -> std::collections::HashMap<String, String> {
        lock(&self.state)
            .data
            .favicons
            .iter()
            .map(|(host, uri)| (host.clone(), uri.clone()))
            .collect()
    }

    /// Back after a long time away (or launched again after it): a fresh start page, like a new day, while the tabs
    /// stay in the switcher. Takes an empty tab when there is one, else opens one (`new_tab_id`). Says whether it did;
    /// nothing changes when "start page after" is off, Bay never left, it wasn't away long enough, or the start page
    /// is showing already.
    pub fn start_fresh(&self, now: i64, new_tab_id: String) -> bool {
        let action = {
            let state = lock(&self.state);
            let data = &state.data;
            let (Some(hours), Some(left)) = (data.preferences.start_page_after_hours, data.left_at)
            else {
                return false;
            };
            if now - left < hours * 60 * 60 * 1000 {
                return false;
            }
            if data.shown_tab().is_some_and(|tab| tab.url.is_empty()) {
                return false;
            }
            match data
                .tabs
                .iter()
                .find(|tab| tab.url.is_empty() && tab.space_id == data.active_space_id)
            {
                Some(empty) => Action::ActivateTab {
                    id: empty.id.clone(),
                    now,
                },
                None => Action::NewTab {
                    tab: create_tab(&new_tab_id, now, "", false, &data.active_space_id),
                    background: false,
                },
            }
        };
        self.dispatch(action);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::bookmarks::BOOKMARKS_ROOT;
    use super::super::model::{PreferencesUpdate, SiteSettingInput};
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Instant;

    struct Counter(AtomicU64);

    impl StoreObserver for Counter {
        fn changed(&self, revision: u64) {
            self.0.store(revision, Ordering::SeqCst);
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bay-store-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn tab(id: &str, url: &str) -> BrowserTab {
        create_tab(id, 10, url, false, PERSONAL_SPACE_ID)
    }

    #[test]
    fn history_selection_preserves_list_order_and_the_visible_side() {
        let dir = tempfile::tempdir().unwrap();
        let store = BrowserStore::open(dir.path().to_string_lossy().into(), "a".into(), 5);
        let space = PERSONAL_SPACE_ID.to_owned();
        let older = "https://older.example/".to_owned();
        let newer = "https://newer.example/".to_owned();
        for (url, now) in [(&older, 10), (&newer, 20)] {
            assert!(store.dispatch(Action::Visit {
                space_id: space.clone(),
                url: url.clone(),
                title: String::new(),
                favicon: None,
                now,
            }));
        }
        let selection = vec![older.clone(), newer.clone(), "gone".into(), older.clone()];
        assert!(
            store
                .open_history_tabs("other".into(), selection.clone(), 30)
                .is_empty()
        );
        let before = store.revision();
        let ids = store.open_history_tabs(space.clone(), selection.clone(), 30);
        assert_eq!(store.revision(), before + 1);
        assert_eq!(store.active_tab_id(), "a");
        let tabs = store.side_tabs();
        assert!(tabs[1..].iter().map(|tab| &tab.id).eq(&ids));
        assert_eq!(tabs[1].url, newer);
        assert_eq!(tabs[2].url, older);
        assert!(store.show_private());
        assert_eq!(store.open_history_tabs(space, selection, 40).len(), 2);
        assert!(store.showing_private());
        assert!(store.side_tabs().is_empty());
        assert_eq!(store.tabs().len(), 5);
    }

    #[test]
    fn restoring_a_selection_notifies_once_and_keeps_the_trail_and_undo_rules() {
        struct Notices(AtomicU64);
        impl StoreObserver for Notices {
            fn changed(&self, _: u64) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let store = BrowserStore::open(dir.path().to_string_lossy().into(), "a".into(), 5);
        for id in ["b", "c"] {
            assert!(store.dispatch(Action::NewTab {
                tab: tab(id, &format!("https://{id}.example/")),
                background: true,
            }));
        }
        let close = store
            .close_tabs(vec!["b".into(), "c".into()], tab("blank", ""), true, 10)
            .unwrap();
        let notices = Arc::new(Notices(AtomicU64::new(0)));
        store.observe(notices.clone());
        assert_eq!(
            store.restore_tabs(vec!["c".into(), "gone".into(), "b".into(), "b".into()], 20),
            2
        );
        assert_eq!(store.restore_tabs(vec!["c".into()], 21), 0);
        assert_eq!(notices.0.load(Ordering::SeqCst), 1);
        assert_eq!(store.undo_close(close), 0);
        let tabs = store.side_tabs();
        assert_eq!(tabs[1].url, "https://c.example/");
        assert_ne!(tabs[1].id, "c");
        assert_eq!(tabs[2].url, "https://b.example/");
        assert_eq!(store.active_tab_id(), tabs[2].id);
        assert!(store.jump_tab(false, 30));
        assert_eq!(store.active_tab_id(), tabs[1].id);
    }

    #[test]
    fn tab_trail_only_changes_on_selection_and_stays_in_its_context() {
        let dir = tempfile::tempdir().unwrap();
        let store = BrowserStore::open(dir.path().to_string_lossy().into(), "a".into(), 5);
        let open = |id: &str, private, background| {
            assert!(store.dispatch(Action::NewTab {
                tab: BrowserTab {
                    private,
                    ..tab(id, &format!("https://{id}.example/"))
                },
                background,
            }));
        };
        open("b", false, false);
        open("background", false, true);
        open("c", false, false);
        let revision = store.revision();
        assert!(store.can_jump_tab(false));
        assert!(!store.can_jump_tab(true));
        assert_eq!(store.revision(), revision);
        assert!(store.jump_tab(false, 11));
        assert_eq!(store.revision(), revision + 1);
        assert_eq!(store.active_tab_id(), "b");
        assert!(store.jump_tab(false, 12));
        assert_eq!(store.active_tab_id(), "a");
        assert!(!store.jump_tab(false, 13));
        assert!(store.can_jump_tab(true));
        open("d", false, false);
        assert!(!store.can_jump_tab(true));
        open("secret", true, false);
        assert!(!store.can_jump_tab(false));
        open("other", true, false);
        assert!(store.jump_tab(false, 14));
        assert_eq!(store.active_tab_id(), "secret");
        store.close_tabs(
            vec!["secret".into(), "other".into()],
            tab("blank", ""),
            false,
            15,
        );
        assert!(
            lock(&store.state)
                .trails
                .keys()
                .all(|(_, private)| !private)
        );
        store.dispatch(Action::CreateSpace {
            space: store.new_space("work".into(), "Work".into()),
            blank_tab: create_tab("work-first", 16, "", false, "work"),
        });
        assert!(!store.can_jump_tab(false));
        store.dispatch(Action::SelectSpace {
            id: PERSONAL_SPACE_ID.into(),
            blank_tab: None,
        });
        assert!(store.can_jump_tab(false));
        store.clear_everything("fresh", 17);
        assert!(!store.can_jump_tab(false));
        assert!(!store.can_jump_tab(true));
    }

    #[test]
    fn tab_trail_skips_closed_cards_in_both_directions() {
        let dir = tempfile::tempdir().unwrap();
        let store = BrowserStore::open(dir.path().to_string_lossy().into(), "a".into(), 5);
        for id in ["b", "c"] {
            store.dispatch(Action::NewTab {
                tab: tab(id, "https://example.org/"),
                background: false,
            });
        }
        store.close_tabs(vec!["b".into()], tab("blank", ""), false, 11);
        assert!(store.jump_tab(false, 12));
        assert_eq!(store.active_tab_id(), "a");
        assert!(store.jump_tab(true, 13));
        assert_eq!(store.active_tab_id(), "c");
    }

    #[test]
    fn downloads_match_only_repeatable_requests_in_the_same_session() {
        use super::super::model::{DownloadEvent, DownloadEventState};
        let dir = temp_dir("download-matches");
        let store = BrowserStore::open(dir.to_string_lossy().into(), "first".into(), 5);
        let address = "https://example.org/file?key=a";
        let send = |id: &str, state: DownloadEventState, profile: Option<&str>, private| {
            store.dispatch(Action::Download {
                update: DownloadEvent {
                    id: id.into(),
                    state,
                    url: address.into(),
                    filename: "file".into(),
                    received: 0,
                    total: 5,
                    private,
                    profile: profile.map(str::to_owned),
                    path: Some("file:///Downloads/file".into()),
                    error: None,
                    waiting: None,
                },
                now: 10,
            });
        };
        let matches = |url: &str, private| {
            store
                .download_matches(url.into(), "one".into(), private)
                .into_iter()
                .map(|d| d.id)
                .collect::<Vec<_>>()
        };
        send("live", DownloadEventState::Started, Some("one"), false);
        send("saved", DownloadEventState::Finished, Some("one"), false);
        send("incognito", DownloadEventState::Started, Some("one"), true);
        send("other", DownloadEventState::Finished, Some("two"), false);
        send("post", DownloadEventState::Started, None, false);
        send("failed", DownloadEventState::Failed, Some("one"), false);
        assert_eq!(
            matches(&format!("{address}#page=3"), false),
            ["live", "saved"]
        );
        assert_eq!(matches(address, true), ["incognito"]);
        assert!(matches("https://example.org/file?key=b", false).is_empty());
        send("live", DownloadEventState::Cancelled, None, false);
        assert_eq!(matches(address, false), ["saved"]);
        for url in [
            "data:foo",
            "blob:https://example.org/file",
            "file:///file",
            "https://user@example.org/a",
        ] {
            assert_eq!(download_url(url), None);
        }
        store.flush().unwrap();
        let reopened = BrowserStore::open(dir.to_string_lossy().into(), "next".into(), 12);
        assert_eq!(
            reopened.download_matches(address.into(), "one".into(), false)[0].id,
            "saved"
        );
        assert!(
            reopened
                .download_matches(address.into(), "one".into(), true)
                .is_empty()
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_moved_pin_goes_into_its_folder_and_beside_the_pin_it_was_dropped_on() {
        let dir = temp_dir("pins");
        let store = BrowserStore::open(dir.to_string_lossy().into(), "first".into(), 5);
        for (id, url) in [
            ("a", "https://a.example/"),
            ("b", "https://b.example/"),
            ("c", "https://c.example/"),
        ] {
            store.dispatch(Action::NewTab {
                tab: tab(id, url),
                background: false,
            });
            store.dispatch(Action::PinSite {
                tab_id: id.into(),
                pin_id: format!("pin-{id}"),
                kind: PinKind::Row,
                folder_id: None,
            });
        }
        store.dispatch(Action::NewFolder {
            folder: BrowserFolder {
                id: "read".into(),
                space_id: PERSONAL_SPACE_ID.into(),
                name: "Reading".into(),
            },
        });
        let pins = || store.pinned_sites(PERSONAL_SPACE_ID.into());
        let order = || pins().iter().map(|pin| pin.id.clone()).collect::<Vec<_>>();
        store.dispatch(Action::MovePin {
            id: "pin-c".into(),
            kind: PinKind::Row,
            folder_id: None,
            beside: Some("pin-a".into()),
            after: false,
        });
        assert_eq!(order(), ["pin-c", "pin-a", "pin-b"]);
        store.dispatch(Action::MovePin {
            id: "pin-c".into(),
            kind: PinKind::Row,
            folder_id: None,
            beside: Some("pin-b".into()),
            after: true,
        });
        assert_eq!(order(), ["pin-a", "pin-b", "pin-c"]);
        store.dispatch(Action::MovePin {
            id: "pin-b".into(),
            kind: PinKind::Row,
            folder_id: Some("read".into()),
            beside: None,
            after: false,
        });
        assert_eq!(order(), ["pin-a", "pin-b", "pin-c"]);
        assert_eq!(pins()[1].folder_id.as_deref(), Some("read"));
        // A folder that isn't there leaves it loose; an Essential has no folder.
        store.dispatch(Action::MovePin {
            id: "pin-b".into(),
            kind: PinKind::Essential,
            folder_id: Some("read".into()),
            beside: None,
            after: false,
        });
        assert_eq!(pins()[1].folder_id, None);
    }

    #[test]
    fn a_page_reads_its_site_setting_and_bookmark() {
        let dir = temp_dir("site");
        let store = BrowserStore::open(dir.to_string_lossy().into(), "first".into(), 5);
        store.dispatch(Action::SiteSettings {
            host: "example.com".into(),
            update: SiteSettingInput {
                text_size: Some(120.0),
                reader: false,
                desktop_mode: true,
                block_off: Vec::new(),
                swipe: None,
                font: Some(SiteFont::Lora),
                fullscreen: false,
                force_dark: true,
                mini_player: false,
                hide_unread: true,
            },
        });
        let setting = store.site_setting("https://www.Example.com/a".into());
        assert!(setting.hide_unread);
        assert_eq!((setting.text_size, setting.desktop_mode), (Some(120), true));
        assert_eq!(
            (setting.force_dark, setting.mini_player, setting.fullscreen),
            (true, false, false)
        );
        assert_eq!(
            store.site_setting("https://other.org/".into()),
            SiteSetting::EMPTY
        );

        // The site's font comes first, then the one for all websites.
        assert_eq!(
            store.site_font("https://example.com/".into()),
            SiteFont::Lora
        );
        assert_eq!(
            store.site_font("https://other.org/".into()),
            SiteFont::Original
        );
        store.dispatch(Action::Preferences {
            update: PreferencesUpdate {
                site_font: Some(SiteFont::Inter),
                ..Default::default()
            },
        });
        assert_eq!(
            store.site_font("https://other.org/".into()),
            SiteFont::Inter
        );
        assert_eq!(
            store.site_font("https://example.com/".into()),
            SiteFont::Lora
        );

        let url = "https://example.com/a";
        assert!(!store.is_bookmarked(PERSONAL_SPACE_ID.into(), url.into()));
        store.dispatch(Action::ToggleBookmark {
            space_id: PERSONAL_SPACE_ID.into(),
            bookmark: BookmarkNode::Url {
                id: "b1".into(),
                parent_id: BOOKMARKS_ROOT.into(),
                title: "A".into(),
                url: url.into(),
                added_at: 1,
            },
        });
        assert!(store.is_bookmarked(PERSONAL_SPACE_ID.into(), url.into()));
        assert!(!store.is_bookmarked("work".into(), url.into()));

        store.dispatch(Action::HiddenElements {
            host: "example.com".into(),
            selectors: vec!["#ad".into()],
        });
        assert_eq!(
            store.hidden_selectors("https://www.example.com/b".into()),
            ["#ad"]
        );
        assert!(
            store
                .hidden_selectors("https://other.org/".into())
                .is_empty()
        );
    }

    #[test]
    fn the_start_pages_parts_are_kept_and_can_go_back_to_how_they_came() {
        let dir = tempfile::tempdir().unwrap();
        let open = || BrowserStore::open(dir.path().to_string_lossy().into(), "first".into(), 5);
        let came = StartPageParts::default();
        let mine = StartPageParts {
            recent: false,
            bookmarks: true,
            ..came
        };
        for parts in [mine, came] {
            let store = open();
            assert!(store.dispatch(Action::Preferences {
                update: PreferencesUpdate {
                    start_page: Some(parts),
                    ..Default::default()
                },
            }));
            store.flush().unwrap();
            assert_eq!(open().preferences().start_page, parts);
        }
    }

    #[test]
    fn a_wallpaper_colour_and_its_grain_are_kept() {
        let dir = temp_dir("wheel");
        let store = BrowserStore::open(dir.to_string_lossy().into(), "first".into(), 5);
        let pick = |hue, saturation| store.dispatch(Action::WallpaperColor { hue, saturation });
        let grain = |level| store.dispatch(Action::WallpaperGrain { level });
        assert!(!pick(f64::NAN, 0.5));
        assert!(pick(-90., 1.4));
        assert!(!pick(270., 1.));
        assert!(!grain(50));
        assert!(grain(400));
        store.flush().unwrap();

        let reopened = BrowserStore::open(dir.to_string_lossy().into(), "next".into(), 6);
        let kept = reopened.preferences();
        assert_eq!(kept.wallpaper, WallpaperId::Color);
        assert_eq!(
            kept.wallpaper_color,
            WallpaperColor {
                hue: 270.,
                saturation: 1.
            }
        );
        assert_eq!(kept.wallpaper_grain, 100);

        // Another wallpaper keeps the colour for later, and picking it again brings the colour back.
        assert!(reopened.dispatch(Action::Wallpaper {
            id: WallpaperId::Dusk,
            photo: None
        }));
        assert_eq!(reopened.preferences().wallpaper_color, kept.wallpaper_color);
        assert!(reopened.dispatch(Action::WallpaperColor {
            hue: 270.,
            saturation: 1.
        }));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_long_time_away_starts_on_a_fresh_start_page() {
        let dir = temp_dir("fresh");
        let store = BrowserStore::open(dir.to_string_lossy().into(), "first".into(), 5);
        let hour = 60 * 60 * 1000;
        store.dispatch(Action::UpdateTab {
            id: "first".into(),
            update: TabUpdate {
                url: Some("https://a.example/".into()),
                ..Default::default()
            },
        });
        store.dispatch(Action::Left { now: 10 });
        // "Start page after" is off by default.
        assert!(!store.start_fresh(10 + 100 * hour, "fresh".into()));
        store.dispatch(Action::Preferences {
            update: super::super::model::PreferencesUpdate {
                start_page_after_hours: Some(super::super::model::StartPageAfter::Hours {
                    hours: 4,
                }),
                ..Default::default()
            },
        });
        assert!(!store.start_fresh(10 + 3 * hour, "fresh".into()));
        assert!(store.start_fresh(10 + 5 * hour, "fresh".into()));
        assert_eq!(store.active_tab_id(), "fresh");
        // On the start page already: nothing more.
        assert!(!store.start_fresh(10 + 5 * hour, "again".into()));
        assert_eq!(store.tabs().len(), 2);
        // "Never" turns it off again.
        assert!(store.dispatch(Action::Preferences {
            update: super::super::model::PreferencesUpdate {
                start_page_after_hours: Some(super::super::model::StartPageAfter::Never),
                ..Default::default()
            },
        }));
        assert_eq!(store.preferences().start_page_after_hours, None);
    }

    #[test]
    fn translation_choices_survive_sleep_and_restart_but_private_rules_end_at_close() {
        let dir = temp_dir("translation");
        let open = || BrowserStore::open(dir.to_string_lossy().into(), "first".into(), 5);
        let store = open();
        let url = "https://example.com/news";
        let add = |id: &str, private| {
            assert!(store.dispatch(Action::NewTab {
                tab: BrowserTab {
                    private,
                    ..tab(id, url)
                },
                background: false,
            }));
        };
        add("reading", false);
        add("one", true);
        add("two", true);
        assert!(store.set_translation_pair("reading", url, "es", "en", true));
        assert!(
            !store
                .translation_plan("one", url, "es", Some("en".into()))
                .apply
        );
        assert!(store.set_translation_pair("one", url, "es", "de", true));
        assert!(
            store
                .translation_plan("one", url, "es", Some("de".into()))
                .apply
        );
        assert!(
            !store
                .translation_plan("two", url, "es", Some("de".into()))
                .apply
        );
        assert!(store.set_translation_excluded("one", url, true));
        assert!(store.translation_plan("one", url, "", None).excluded);
        assert!(!store.set_translation_excluded("reading", "https://other.test/", true));
        assert!(
            !store
                .translation_plan("reading", "https://other.test/", "es", Some("en".into()))
                .apply
        );
        store.flush().unwrap();
        let reopened = open();
        assert!(
            reopened
                .translation_plan("reading", url, "es", Some("en".into()))
                .apply
        );
        assert!(store.dispatch(Action::CloseTab {
            id: "one".into(),
            now: 10,
            fallback: tab("fallback", ""),
        }));
        add("one", true);
        assert_eq!(
            store.translation_plan("one", url, "es", None),
            TranslationPlan::default()
        );
    }

    #[test]
    fn continuous_changes_cannot_postpone_an_earlier_edit_indefinitely() {
        let dir = tempfile::tempdir().unwrap();
        let store = BrowserStore::open(dir.path().to_string_lossy().into(), "first".into(), 5);
        let file = dir.path().join(STATE_FILE);
        assert!(store.dispatch(Action::NewTab {
            tab: tab("pending", "https://example.com/"),
            background: true,
        }));
        let start = Instant::now();
        while !file.exists() {
            assert!(
                start.elapsed() < SAVE_DELAY * MAX_SAVE_WINDOWS * 2,
                "save starved by changes"
            );
            thread::sleep(SAVE_DELAY / 4);
            store.edit(|data| {
                data.tabs[0].title.push('x');
                true
            });
        }
        let saved: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
        assert!(
            saved["tabs"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["id"] == "pending")
        );
        assert!(
            saved["tabs"][0]["title"]
                .as_str()
                .is_some_and(|title| title.ends_with('x'))
        );
    }

    #[test]
    fn changes_are_observed_saved_and_read_back() {
        let dir = temp_dir("save");
        let store = BrowserStore::open(dir.to_string_lossy().into(), "first".into(), 5);
        let counter = Arc::new(Counter(AtomicU64::new(0)));
        store.observe(counter.clone());
        assert!(store.dispatch(Action::NewTab {
            tab: tab("t2", "https://example.com/"),
            background: false
        }));
        assert!(!store.dispatch(Action::NewTab {
            tab: tab("t2", "https://example.com/"),
            background: false
        }));
        assert!(store.dispatch(Action::NewTab {
            tab: BrowserTab {
                private: true,
                ..tab("secret", "https://private.example/")
            },
            background: false
        }));
        assert_eq!(counter.0.load(Ordering::SeqCst), 2);
        store.flush().unwrap();

        let saved: Value =
            serde_json::from_str(&fs::read_to_string(dir.join(STATE_FILE)).unwrap()).unwrap();
        assert_eq!(saved["version"], 2);
        assert!(
            !saved["tabs"]
                .as_array()
                .unwrap()
                .iter()
                .any(|tab| tab["id"] == "secret"),
            "private tabs aren't saved"
        );

        let reopened = BrowserStore::open(dir.to_string_lossy().into(), "other".into(), 6);
        assert_eq!(reopened.load_outcome(), LoadOutcome::Loaded);
        assert_eq!(
            reopened
                .tabs()
                .iter()
                .map(|tab| tab.id.as_str())
                .collect::<Vec<_>>(),
            ["first", "t2"]
        );
        assert_eq!(reopened.active_tab_id(), "t2");
    }

    #[test]
    fn an_unreadable_file_starts_fresh_and_stays() {
        let dir = temp_dir("broken");
        fs::write(dir.join(STATE_FILE), "{ not json").unwrap();
        let store = BrowserStore::open(dir.to_string_lossy().into(), "first".into(), 5);
        assert!(matches!(
            store.load_outcome(),
            LoadOutcome::Unreadable { .. }
        ));
        assert_eq!(
            fs::read_to_string(dir.join(STATE_FILE)).unwrap(),
            "{ not json"
        );
    }

    #[test]
    fn streaming_document_serialization_matches_legacy_persisted_json() {
        use super::super::model::{DownloadEvent, DownloadEventState, persisted_browser_data};

        let reference_doc = |data: &BrowserData| -> Value {
            let mut document = match serde_json::to_value(persisted_browser_data(data)) {
                Ok(Value::Object(map)) => map,
                other => panic!("expected JSON object, got {other:?}"),
            };
            document.insert("version".into(), VERSION.into());
            document
                .entry("pinTabs")
                .or_insert_with(|| Value::Object(Default::default()));
            Value::Object(document)
        };

        let assert_equiv = |label: &str, data: &BrowserData| {
            let bytes = serialize_document(data, 0).unwrap();
            let actual: Value = serde_json::from_slice(&bytes).unwrap();
            let expected = reference_doc(data);
            assert_eq!(actual, expected, "JSON mismatch for {label}");
            let actual_favs: Vec<&String> =
                actual["favicons"].as_object().unwrap().keys().collect();
            let expected_favs: Vec<&String> =
                expected["favicons"].as_object().unwrap().keys().collect();
            assert_eq!(
                actual_favs, expected_favs,
                "favicon order mismatch for {label}"
            );
        };

        // 1. Fresh state (empty pinTabs must still be serialized)
        let dir = tempfile::tempdir().unwrap();
        let store = BrowserStore::open(dir.path().to_string_lossy().into(), "first".into(), 5);
        assert_equiv("fresh", &store.snapshot());

        // 2. Populated state with private active tab, private download, pairs, groups, pinTabs, linkRoutes, favicons
        store.dispatch(Action::NewTab {
            tab: tab("t2", "https://two.example/"),
            background: false,
        });
        store.dispatch(Action::NewTab {
            tab: tab("t3", "https://three.example/"),
            background: false,
        });
        store.dispatch(Action::PinSite {
            tab_id: "t2".into(),
            pin_id: "pin-2".into(),
            kind: PinKind::Essential,
            folder_id: None,
        });
        store.dispatch(Action::PairTabs {
            left_id: "t2".into(),
            right_id: "t3".into(),
        });
        store.dispatch(Action::NewTab {
            tab: tab("t4", "https://four.example/"),
            background: false,
        });
        store.dispatch(Action::GroupTabs {
            ids: vec!["t3".into(), "t4".into()],
            group_id: "g1".into(),
            title: "Stack".into(),
            color: SpaceColor::Blue,
            collapsed: true,
        });
        store.set_space_route("example.org".into(), Some(PERSONAL_SPACE_ID.into()));
        for host in ["z.example", "a.example", "m.example"] {
            store.dispatch(Action::Favicon {
                host: host.into(),
                uri: Some(format!("file:///fav/{host}.png")),
            });
        }
        for (id, private) in [("dl-pub", false), ("dl-priv", true)] {
            store.dispatch(Action::Download {
                update: DownloadEvent {
                    id: id.into(),
                    url: "https://two.example/f.zip".into(),
                    filename: "f.zip".into(),
                    state: DownloadEventState::Finished,
                    received: 5,
                    total: 5,
                    path: Some("file:///f.zip".into()),
                    error: None,
                    waiting: None,
                    private,
                    profile: Some("p".into()),
                },
                now: 20,
            });
        }
        assert_equiv("populated-no-private-tabs", &store.snapshot());

        // Now add a private tab and make it active (triggers private tab filtering + activeTabId fallback)
        store.dispatch(Action::NewTab {
            tab: BrowserTab {
                private: true,
                ..tab("secret", "https://secret.example/")
            },
            background: false,
        });
        assert_equiv("populated-with-private-active-tab", &store.snapshot());
    }
}
