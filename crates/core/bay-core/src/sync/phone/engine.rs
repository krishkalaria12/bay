//! The phone's sync cycle, as the computer runs its own over the same chain: the app's scope first, where every
//! device names itself and the computer lists its profiles, then each linked space's scope (the computer's default
//! profile's holds its open tabs, bookmarks and history). Its doc
//! (`sync/state.json`) reads and writes unchanged.

use std::sync::{Arc, Mutex};

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::adapters::{
    BookmarksAdapter, DeviceAdapter, DeviceTabsAdapter, HISTORY_WINDOW_MS, HistoryAdapter,
    PinsAdapter, ProfilesAdapter, RetiredAdapter, StoreAccess, phone_color, read_profile,
    remote_profiles,
};
use crate::store::model::PERSONAL_SPACE_ID;
use crate::store::{Action, BrowserSpace};
use crate::sync::hlc::Clock;
use crate::sync::scope::{
    Adapter, Expired, Persist, ScopeError, ScopeOptions, ScopeState, sync_scope, visible,
};
use crate::sync::transport::Transport;

/// Where every device names itself and the computer lists its profiles.
pub const APP_SCOPE: &str = "app";

/// What the phone syncs; each can be turned off in Settings › Sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
pub struct SyncTypes {
    pub tabs: bool,
    pub bookmarks: bool,
    pub history: bool,
}

impl Default for SyncTypes {
    fn default() -> Self {
        Self {
            tabs: true,
            bookmarks: true,
            history: true,
        }
    }
}

/// The phone's sync, saved between launches. The chain's key isn't here: it's in the secure store.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncDoc {
    pub v: u8,
    pub device_id: String,
    pub clock: Option<String>,
    /// The computer's default profile's sync id, once its record has come: its scope is `p:<profile>`.
    pub profile: Option<String>,
    /// Each of the phone's spaces and the computer's space it is (space id → the profile's sync id).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spaces: Option<IndexMap<String, String>>,
    pub scopes: IndexMap<String, ScopeState>,
    pub types: SyncTypes,
    pub last_synced_at: Option<i64>,
}

impl SyncDoc {
    pub fn new(device_id: &str) -> Self {
        Self {
            v: 1,
            device_id: device_id.into(),
            clock: None,
            profile: None,
            spaces: None,
            scopes: IndexMap::new(),
            types: SyncTypes::default(),
            last_synced_at: None,
        }
    }
}

/// The computer's rule: a history record older than the window is gone everywhere, not deleted.
pub fn history_expired(key: &str, value: &Value, now: i64) -> bool {
    if !key.starts_with("h:") {
        return false;
    }
    let Some(times) = value.get("vt").and_then(Value::as_array) else {
        return false;
    };
    let Some(times) = times.iter().map(Value::as_f64).collect::<Option<Vec<_>>>() else {
        return false;
    };
    times.into_iter().fold(0.0, f64::max) < (now - HISTORY_WINDOW_MS) as f64
}

/// Saves the sync doc.
pub type SaveDoc = Arc<dyn Fn(&SyncDoc) -> Result<(), String> + Send + Sync>;

/// What a cycle needs from the app.
pub struct CycleDeps {
    pub transport: Arc<dyn Transport>,
    /// This phone's name, as the computer lists it.
    pub device_name: String,
    pub store: Arc<dyn StoreAccess>,
    /// The computer's bookmarks bar's name on the phone.
    pub bar_title: String,
    pub history_limit: usize,
    /// Saves the doc; it runs before each write, so a crash never reuses a batch's number.
    pub save: SaveDoc,
    /// A new profile's sync id, for a space made on the phone.
    pub new_sync_id: Arc<dyn Fn() -> String + Send + Sync>,
    pub now: Arc<dyn Fn() -> i64 + Send + Sync>,
}

/// Shares a single `BrowserData` snapshot across adapters during one synchronous publish pass,
/// invalidating on every `dispatch` and between scopes across `.await` points.
struct CycleStore {
    inner: Arc<dyn StoreAccess>,
    snapshot: Mutex<Option<Arc<crate::store::BrowserData>>>,
}

impl CycleStore {
    fn new(inner: Arc<dyn StoreAccess>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            snapshot: Mutex::new(None),
        })
    }

    fn invalidate(&self) {
        *self
            .snapshot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    }
}

impl StoreAccess for CycleStore {
    fn data(&self) -> crate::store::BrowserData {
        self.inner.data()
    }

    fn shared_data(&self) -> Arc<crate::store::BrowserData> {
        let mut guard = self
            .snapshot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(cached) = guard.as_ref() {
            return cached.clone();
        }
        let data = self.inner.shared_data();
        *guard = Some(data.clone());
        data
    }

    fn ready(&self) -> bool {
        self.inner.ready()
    }

    fn dispatch(&self, action: Action) {
        self.invalidate();
        self.inner.dispatch(action);
    }

    fn skipped(&self, kind: &'static str, count: usize) {
        self.inner.skipped(kind, count);
    }

    fn reading_percent(&self, tab: &str, url: &str) -> i32 {
        self.inner.reading_percent(tab, url)
    }
}

/// Invalidates `CycleStore`'s cached snapshot whenever async transport I/O completes so
/// post-pull `publish_adapter` always observes concurrent local edits made while `pull()` awaited.
struct InvalidatingTransport {
    inner: Arc<dyn Transport>,
    store: Arc<CycleStore>,
}

#[async_trait::async_trait]
impl Transport for InvalidatingTransport {
    fn uses_relay(&self) -> bool {
        self.inner.uses_relay()
    }

    async fn write(
        &self,
        scope: &str,
        payload: &str,
    ) -> Result<String, crate::sync::transport::TransportError> {
        let res = self.inner.write(scope, payload).await;
        self.store.invalidate();
        res
    }

    async fn read(
        &self,
        scope: &str,
        known: &[String],
    ) -> Result<crate::sync::transport::Listing, crate::sync::transport::TransportError> {
        let res = self.inner.read(scope, known).await;
        self.store.invalidate();
        res
    }

    async fn remove(
        &self,
        scope: &str,
        ids: &[String],
    ) -> Result<(), crate::sync::transport::TransportError> {
        let res = self.inner.remove(scope, ids).await;
        self.store.invalidate();
        res
    }
}

fn app_adapters(
    doc: &SyncDoc,
    store: &Arc<dyn StoreAccess>,
    deps: &CycleDeps,
    retired: bool,
) -> Vec<Box<dyn Adapter>> {
    if retired {
        return vec![Box::new(RetiredAdapter {
            prefix: "dev:",
            key: format!("dev:{}", doc.device_id),
        })];
    }
    vec![
        Box::new(DeviceAdapter::new(&doc.device_id, &deps.device_name)),
        Box::new(ProfilesAdapter {
            store: store.clone(),
            links: saved_bindings(doc, false),
        }),
    ]
}

/// A space's scope: its open tabs and pins; the default profile's also has the bookmarks and history.
fn space_adapters(
    doc: &SyncDoc,
    store: &Arc<dyn StoreAccess>,
    deps: &CycleDeps,
    binding: &SpaceBinding,
    retired: bool,
) -> Vec<Box<dyn Adapter>> {
    let space_id = binding.local.0.as_str();
    let retired_tabs = || -> Box<dyn Adapter> {
        Box::new(RetiredAdapter {
            prefix: "tabs:",
            key: format!("tabs:{}", doc.device_id),
        })
    };
    if retired {
        return vec![retired_tabs()];
    }
    let mut adapters: Vec<Box<dyn Adapter>> = Vec::new();
    if doc.types.tabs {
        adapters.push(Box::new(DeviceTabsAdapter {
            key: format!("tabs:{}", doc.device_id),
            name: deps.device_name.clone(),
            space_id: space_id.into(),
            store: store.clone(),
        }));
        adapters.push(Box::new(PinsAdapter {
            store: store.clone(),
            space_id: space_id.into(),
        }));
    } else {
        adapters.push(retired_tabs());
    }
    if binding.local.0 != PERSONAL_SPACE_ID {
        return adapters;
    }
    // The computer's default profile is the phone's personal space: its bookmarks and history are the ones that sync.
    if doc.types.bookmarks {
        adapters.push(Box::new(BookmarksAdapter {
            store: store.clone(),
            space_id: space_id.into(),
            bar_title: deps.bar_title.clone(),
        }));
    }
    if doc.types.history {
        adapters.push(Box::new(HistoryAdapter {
            store: store.clone(),
            space_id: space_id.into(),
            limit: deps.history_limit,
            now: deps.now.clone(),
        }));
    }
    adapters
}

/// What a cycle found: whether the computer's profile has come, so the phone's tabs, bookmarks and history sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CycleResult {
    pub profile: bool,
}

/// Restores the `SyncDoc` moved into `shared` back into `target` on exit, error, or cancellation.
struct DocGuard<'a> {
    target: &'a mut SyncDoc,
    shared: Arc<Mutex<SyncDoc>>,
}

impl Drop for DocGuard<'_> {
    fn drop(&mut self) {
        let mut doc = self
            .shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        std::mem::swap(self.target, &mut *doc);
    }
}

/// Saves the doc with a scope's newest state, as `persist` does before a batch is written,
/// without cloning the entire `SyncDoc` per scope when no batch is flushed.
fn persist_for(shared: &Arc<Mutex<SyncDoc>>, scope: &str, deps: &CycleDeps) -> Persist {
    let (shared, scope, save) = (shared.clone(), scope.to_owned(), deps.save.clone());
    Arc::new(move |state: &ScopeState| {
        let mut doc = shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let prev = doc.scopes.insert(scope.clone(), state.clone());
        let result = save(&doc);
        match prev {
            Some(old) => {
                doc.scopes.insert(scope.clone(), old);
            }
            None => {
                doc.scopes.shift_remove(&scope);
            }
        }
        result
    })
}

/// One cycle: the app's scope, then each linked space's. `retired` takes this phone out of the chain's records.
pub async fn run_cycle(
    doc: &mut SyncDoc,
    deps: &CycleDeps,
    retired: bool,
) -> Result<CycleResult, ScopeError> {
    // Check before ProfilesAdapter can publish a rename through a legacy link.
    if !retired {
        validate_links(doc)?;
    }
    let now = deps.now.clone();
    let mut clock = Clock::new(
        &doc.device_id,
        doc.clock.as_deref(),
        Box::new(move || now()),
    );
    let device = doc.device_id.clone();
    let initial_clock = doc.clock.clone();
    let mut dirty = doc.last_synced_at.is_none();

    let taken = std::mem::replace(doc, SyncDoc::new(&device));
    let shared = Arc::new(Mutex::new(taken));
    let guard = DocGuard {
        target: doc,
        shared: shared.clone(),
    };

    let cycle_store = CycleStore::new(deps.store.clone());
    let store: Arc<dyn StoreAccess> = cycle_store.clone();
    let transport = InvalidatingTransport {
        inner: deps.transport.clone(),
        store: cycle_store.clone(),
    };

    // A scope the phone hasn't read yet waits for what's there before it publishes, so joining merges into the chain.
    let (app_existed, mut app, mut adapters) = {
        let mut d = shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let adapters = app_adapters(&d, &store, deps, retired);
        let existed = d.scopes.contains_key(APP_SCOPE);
        let app = d
            .scopes
            .shift_remove(APP_SCOPE)
            .unwrap_or_else(ScopeState::awaiting_remote);
        (existed, app, adapters)
    };
    let options = ScopeOptions {
        persist: Some(persist_for(&shared, APP_SCOPE, deps)),
        ..ScopeOptions::default()
    };
    let result = sync_scope(
        APP_SCOPE,
        &mut app,
        &transport,
        &mut adapters,
        &mut clock,
        &device,
        &options,
    )
    .await;
    cycle_store.invalidate();
    if !app_existed || result.as_ref().map_or(true, |r| r.mutated) {
        dirty = true;
    }
    let scopes_to_sync = {
        let mut d = shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        d.scopes.insert(APP_SCOPE.into(), app);
        d.clock = Some(clock.last());
        result?;

        if d.profile.is_none() {
            d.profile = default_profile(&d.scopes[APP_SCOPE]);
            if d.profile.is_some() {
                dirty = true;
            }
        }
        if d.profile.is_some() && !retired {
            validate_links(&d)?;
            dirty |= link_spaces(&mut d, &store, deps);
        }
        space_scopes(&d, retired)?
    };

    let expired: Expired = Arc::new(history_expired);
    for binding in scopes_to_sync {
        let scope = format!("p:{}", binding.profile.0);
        let (existed, mut state, mut adapters) = {
            let mut d = shared
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let adapters = space_adapters(&d, &store, deps, &binding, retired);
            let existed = d.scopes.contains_key(&scope);
            let state = d
                .scopes
                .shift_remove(&scope)
                .unwrap_or_else(ScopeState::awaiting_remote);
            (existed, state, adapters)
        };
        let options = ScopeOptions {
            expired: Some(expired.clone()),
            persist: Some(persist_for(&shared, &scope, deps)),
            ..ScopeOptions::default()
        };
        let result = sync_scope(
            &scope,
            &mut state,
            &transport,
            &mut adapters,
            &mut clock,
            &device,
            &options,
        )
        .await;
        cycle_store.invalidate();
        if !existed || result.as_ref().map_or(true, |r| r.mutated) {
            dirty = true;
        }
        {
            let mut d = shared
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            d.scopes.insert(scope, state);
            d.clock = Some(clock.last());
        }
        result?;
    }

    drop(guard);
    let next_clock = Some(clock.last());
    if next_clock != initial_clock {
        dirty = true;
    }
    doc.clock = next_clock;
    doc.last_synced_at = Some((deps.now)());
    if dirty {
        (deps.save)(doc).map_err(ScopeError::Persist)?;
    }
    Ok(CycleResult {
        profile: doc.profile.is_some(),
    })
}

/// Links the phone's spaces to the computer's: Personal to its default space, its others by name or as new spaces
/// here, and each space made here to a profile of its own, which the computer then offers to add.
/// Returns whether `doc.spaces` changed.
fn link_spaces(doc: &mut SyncDoc, store: &Arc<dyn StoreAccess>, deps: &CycleDeps) -> bool {
    if !store.ready() {
        return false;
    }
    let data = store.shared_data();
    let spaces = &data.spaces;
    let profile = doc.profile.clone();
    let had_spaces = doc.spaces.is_some();
    let prev_links = doc.spaces.clone();
    let links = doc.spaces.get_or_insert_with(IndexMap::new);
    links.retain(|id, _| spaces.iter().any(|space| &space.id == id));
    let mut linked: std::collections::HashSet<String> = links.values().cloned().collect();
    if let Some(profile) = &profile
        && spaces.iter().any(|space| space.id == PERSONAL_SPACE_ID)
        && !linked.contains(profile)
        && !links.contains_key(PERSONAL_SPACE_ID)
    {
        links.insert(PERSONAL_SPACE_ID.into(), profile.clone());
        linked.insert(profile.clone());
    }
    let mut added: Vec<BrowserSpace> = Vec::new();
    for (sync_id, record) in remote_profiles(&visible(&doc.scopes[APP_SCOPE], "prof:")) {
        if linked.contains(&sync_id) {
            continue;
        }
        let named = spaces
            .iter()
            .find(|space| !links.contains_key(&space.id) && space.name == record.n);
        let id = named.map_or_else(|| format!("sync-{sync_id}"), |space| space.id.clone());
        if named.is_none() && (links.contains_key(&id) || spaces.iter().any(|space| space.id == id))
        {
            // A generated local ID must never overwrite a saved link.
            continue;
        }
        if named.is_none() {
            added.push(BrowserSpace {
                id: id.clone(),
                name: record.n.clone(),
                color: phone_color(&record.c),
                icon: record.i.clone(),
            });
        }
        links.insert(id, sync_id.clone());
        linked.insert(sync_id);
    }
    let refreshed = if !added.is_empty() {
        store.dispatch(Action::SyncSpaces {
            added,
            changed: Vec::new(),
        });
        Some(store.shared_data())
    } else {
        None
    };
    let current_spaces = refreshed.as_ref().map_or(&data.spaces, |d| &d.spaces);
    for space in current_spaces {
        if !links.contains_key(&space.id) {
            links.insert(space.id.clone(), (deps.new_sync_id)());
        }
    }
    !had_spaces || doc.spaces != prev_links
}

pub(super) struct LocalSpaceId(pub(super) String);
pub(super) struct SyncProfileId(pub(super) String);

pub(super) struct SpaceBinding {
    pub(super) local: LocalSpaceId,
    pub(super) profile: SyncProfileId,
}

fn saved_bindings(doc: &SyncDoc, retired: bool) -> Vec<SpaceBinding> {
    if doc.profile.is_none() && !retired {
        return Vec::new();
    }
    doc.spaces
        .iter()
        .flatten()
        .map(|(local, profile)| SpaceBinding {
            local: LocalSpaceId(local.clone()),
            profile: SyncProfileId(profile.clone()),
        })
        .collect()
}

// Never swap or drop previously synced links to repair a noncanonical pairing.
fn validate_links(doc: &SyncDoc) -> Result<(), ScopeError> {
    let mut seen = std::collections::HashSet::new();
    for (local, profile) in doc.spaces.iter().flatten() {
        if local.is_empty()
            || profile.is_empty()
            || !seen.insert(profile)
            || doc
                .profile
                .as_ref()
                .is_some_and(|default| (local == PERSONAL_SPACE_ID) != (profile == default))
        {
            return Err(ScopeError::InvalidSpaceLinks);
        }
    }
    Ok(())
}

fn space_scopes(doc: &SyncDoc, retired: bool) -> Result<Vec<SpaceBinding>, ScopeError> {
    // Retirement removes this device's records even from a conflicting legacy scope.
    if !retired {
        validate_links(doc)?;
    }
    let mut bindings = saved_bindings(doc, retired);
    if let Some(profile) = &doc.profile
        && !bindings.iter().any(|b| &b.profile.0 == profile)
    {
        bindings.push(SpaceBinding {
            local: LocalSpaceId(PERSONAL_SPACE_ID.into()),
            profile: SyncProfileId(profile.clone()),
        });
    }
    Ok(bindings)
}

/// The computer's default profile's sync id, from its record in the app's scope.
fn default_profile(app: &ScopeState) -> Option<String> {
    visible(app, "prof:").iter().find_map(|(key, value)| {
        read_profile(Some(value))
            .filter(|record| record.d)
            .map(|_| key[5..].to_owned())
    })
}

/// A device of the chain, as Settings › Sync lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct SyncedDevice {
    pub id: String,
    pub name: String,
    /// When it last wrote to the chain, as this phone has seen.
    pub last_seen: Option<i64>,
    pub current: bool,
}

pub fn synced_devices(doc: &SyncDoc) -> Vec<SyncedDevice> {
    let Some(app) = doc.scopes.get(APP_SCOPE) else {
        return Vec::new();
    };
    let mut devices: Vec<SyncedDevice> = visible(app, "dev:")
        .iter()
        .filter_map(|(key, value)| {
            let id = key[4..].to_owned();
            let name = value.get("n")?.as_str()?.to_owned();
            Some(SyncedDevice {
                last_seen: doc
                    .scopes
                    .values()
                    .filter_map(|scope| scope.seen.get(&id))
                    .copied()
                    .max(),
                current: id == doc.device_id,
                id,
                name,
            })
        })
        .collect();
    devices.sort_by(|a, b| {
        b.current
            .cmp(&a.current)
            .then_with(|| b.last_seen.unwrap_or(0).cmp(&a.last_seen.unwrap_or(0)))
    });
    devices
}

pub use crate::sync::tab_search::{RemoteTab, RemoteTabs};

pub fn remote_tabs(doc: &SyncDoc) -> Vec<RemoteTabs> {
    space_tabs(doc, PERSONAL_SPACE_ID)
}

pub fn space_tabs(doc: &SyncDoc, space: &str) -> Vec<RemoteTabs> {
    profile_tabs(doc, space_profile(doc, space))
}

pub(crate) fn space_profile<'a>(doc: &'a SyncDoc, space: &str) -> Option<&'a String> {
    validate_links(doc).ok()?;
    if space == PERSONAL_SPACE_ID && doc.profile.is_some() {
        doc.profile.as_ref()
    } else {
        doc.spaces.as_ref()?.get(space)
    }
}

fn profile_tabs(doc: &SyncDoc, profile: Option<&String>) -> Vec<RemoteTabs> {
    if !doc.types.tabs {
        return Vec::new();
    }
    let (Some(app), Some(profile)) = (
        doc.scopes.get(APP_SCOPE),
        profile.and_then(|id| doc.scopes.get(&format!("p:{id}"))),
    ) else {
        return Vec::new();
    };
    crate::sync::tab_search::read_tabs(app, profile, Some(&doc.device_id))
}
