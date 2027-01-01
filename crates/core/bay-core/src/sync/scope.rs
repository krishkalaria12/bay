//! One scope of a sync chain, as every device of it merges: records stamped with hybrid logical clocks, written as
//! log files of operations and folded now and then into snapshots, read back by every device and merged newest-wins.
//! Adapters turn the app's own state into records and records back into it. A port of `packages/sync/src/scope.ts`,
//! whose saved state (`ScopeState`) and files this reads and writes unchanged, so the phone and the computer read one
//! chain.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use indexmap::{IndexMap, IndexSet};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub mod local;

use super::canon::{canonical, without_lone_surrogates};
use super::hlc::{Clock, Hlc, hlc_wall};
use super::http::RelayError;
use super::transport::{ChainState, Listing, Transport, TransportError};

/// The device and batch a record was written in.
pub type Origin = (String, i64);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncRecord {
    pub h: Hlc,
    pub v: Option<Value>,
    pub o: Origin,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Op {
    pub k: String,
    pub h: Hlc,
    pub v: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogFile {
    pub v: u8,
    pub kind: LogKind,
    pub device: String,
    pub seq: i64,
    pub at: i64,
    pub ops: Vec<Op>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogKind {
    Log,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SnapshotKind {
    Snapshot,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SnapshotFile {
    pub v: u8,
    pub kind: SnapshotKind,
    pub device: String,
    pub at: i64,
    pub vv: IndexMap<String, i64>,
    pub seen: IndexMap<String, i64>,
    pub records: IndexMap<String, SyncRecord>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
enum SyncFile {
    Snapshot(SnapshotFile),
    Log(LogFile),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileKind {
    Log,
    Snapshot,
    Bad,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileMeta {
    pub d: String,
    pub k: FileKind,
    /// Plain JSON bytes, known without opening a file again. Older local indexes omit this.
    #[serde(default)]
    pub bytes: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub s: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vv: Option<IndexMap<String, i64>>,
    pub at: i64,
}

static NEXT_SCOPE_ID: AtomicU64 = AtomicU64::new(1);

fn next_scope_id() -> u64 {
    NEXT_SCOPE_ID.fetch_add(1, Ordering::Relaxed)
}

fn colon_prefix(key: &str) -> Option<&str> {
    key.find(':').map(|at| &key[..=at])
}

/// Identifies a `ScopeState` instance and the mutation revision of one key prefix in `ScopeState::base`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BaseToken {
    pub scope_id: u64,
    pub prefix_rev: u64,
}

#[derive(Debug)]
struct BaseCache {
    scope_id: u64,
    all_rev: u64,
    prefix_revs: HashMap<String, u64>,
    prefix_counts: Option<HashMap<String, usize>>,
}

impl Default for BaseCache {
    fn default() -> Self {
        Self {
            scope_id: next_scope_id(),
            all_rev: 0,
            prefix_revs: HashMap::new(),
            prefix_counts: None,
        }
    }
}

impl Clone for BaseCache {
    fn clone(&self) -> Self {
        Self {
            scope_id: next_scope_id(),
            all_rev: self.all_rev,
            prefix_revs: self.prefix_revs.clone(),
            prefix_counts: self.prefix_counts.clone(),
        }
    }
}

impl BaseCache {
    fn removed(&mut self, prefix: &str, removed: usize) {
        let rev = self.prefix_revs.entry(prefix.to_owned()).or_default();
        *rev = rev.wrapping_add(1);
        if let Some(counts) = &mut self.prefix_counts
            && let Some(count) = counts.get_mut(prefix)
        {
            *count = count.saturating_sub(removed);
        }
    }
}

/// A scope as this device has merged it, saved between cycles.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopeState {
    pub records: IndexMap<String, SyncRecord>,
    /// Each published key's value as canonical JSON, as this device last published or applied it.
    pub base: IndexMap<String, String>,
    pub unapplied: Vec<String>,
    pub vv: IndexMap<String, i64>,
    pub extra: IndexMap<String, Vec<i64>>,
    pub files: IndexMap<String, FileMeta>,
    pub damaged: IndexMap<String, i64>,
    /// The last seq given to a batch. Batches in `journal` have their seq but may not be written yet.
    pub seq: i64,
    pub outbox: Vec<Op>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub journal: Option<Vec<LogFile>>,
    pub seen: IndexMap<String, i64>,
    pub joined: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub await_remote: Option<bool>,
    pub snapshot_at: i64,
    /// A refused snapshot covers nothing. Keep its retry time separate from successful writes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_deferred_at: Option<i64>,
    pub pending: i64,
    #[serde(skip)]
    base_cache: BaseCache,
    /// A successful, complete listing only. Revalidate occasionally even if
    /// a deleted and recreated chain happens to reuse its version and size.
    #[serde(skip)]
    last_read: Option<(ChainState, i64)>,
    #[serde(skip)]
    changes: Option<Box<local::Changes>>,
}

impl PartialEq for ScopeState {
    fn eq(&self, other: &Self) -> bool {
        self.records == other.records
            && self.base == other.base
            && self.unapplied == other.unapplied
            && self.vv == other.vv
            && self.extra == other.extra
            && self.files == other.files
            && self.damaged == other.damaged
            && self.seq == other.seq
            && self.outbox == other.outbox
            && self.journal == other.journal
            && self.seen == other.seen
            && self.joined == other.joined
            && self.await_remote == other.await_remote
            && self.snapshot_at == other.snapshot_at
            && self.snapshot_deferred_at == other.snapshot_deferred_at
            && self.pending == other.pending
    }
}

impl ScopeState {
    /// A scope this device hasn't read yet: it waits for what's there before it publishes, so joining merges.
    pub fn awaiting_remote() -> Self {
        Self {
            await_remote: Some(true),
            ..Self::default()
        }
    }

    /// Revision token for `prefix` in `self.base`.
    pub fn base_token(&self, prefix: &str) -> BaseToken {
        let prefix_rev = if colon_prefix(prefix) == Some(prefix) {
            self.base_cache
                .prefix_revs
                .get(prefix)
                .copied()
                .unwrap_or(0)
        } else {
            self.base_cache.all_rev
        };
        BaseToken {
            scope_id: self.base_cache.scope_id,
            prefix_rev,
        }
    }

    fn set_record(&mut self, key: String, record: SyncRecord) {
        if let Some(changes) = &mut self.changes {
            changes.records.put(&key);
        }
        self.records.insert(key, record);
    }

    fn set_file(&mut self, id: String, meta: FileMeta) {
        self.last_read = None;
        if let Some(changes) = &mut self.changes {
            changes.files.put(&id);
        }
        self.files.insert(id, meta);
    }

    fn retain_files(&mut self, keep: impl Fn(&String) -> bool) {
        self.files.retain(|id, _| {
            let kept = keep(id);
            if !kept && let Some(changes) = &mut self.changes {
                changes.files.remove(id);
            }
            kept
        });
    }

    fn base_insert(&mut self, key: String, json: String) {
        if let Some(changes) = &mut self.changes {
            changes.base.put(&key);
        }
        let is_new = !self.base.contains_key(&key);
        let prefix = colon_prefix(&key).map(str::to_owned);
        self.base.insert(key, json);
        self.base_cache.all_rev = self.base_cache.all_rev.wrapping_add(1);
        if let Some(prefix) = prefix {
            let rev = self
                .base_cache
                .prefix_revs
                .entry(prefix.clone())
                .or_insert(0);
            *rev = rev.wrapping_add(1);
            if is_new && let Some(counts) = &mut self.base_cache.prefix_counts {
                *counts.entry(prefix).or_insert(0) += 1;
            }
        }
    }

    fn base_remove(&mut self, key: &str) -> bool {
        if self.base.shift_remove(key).is_none() {
            return false;
        }
        self.base_cache.all_rev = self.base_cache.all_rev.wrapping_add(1);
        if let Some(changes) = &mut self.changes {
            changes.base.remove(key);
        }
        if let Some(prefix) = colon_prefix(key) {
            self.base_cache.removed(prefix, 1);
        }
        true
    }

    fn ensure_prefix_counts(&mut self) {
        if self.base_cache.prefix_counts.is_some() {
            return;
        }
        let mut counts = HashMap::new();
        for key in self.base.keys() {
            if let Some(prefix) = colon_prefix(key) {
                *counts.entry(prefix.to_owned()).or_insert(0) += 1;
            }
        }
        self.base_cache.prefix_counts = Some(counts);
    }
}

/// What an adapter wants `publish_adapter` to apply to `ScopeState::base`.
pub enum PublishPlan {
    /// State isn't ready or nothing changed relative to `base`; skips canonicalization and stale scan.
    Skip,
    /// Full extraction: diff every key against `base` and tombstone any unignored missing keys under `prefix`.
    Full(Extraction),
    /// Incremental delta: upsert only changed/new keys and tombstone only `removals` without scanning `base`.
    Delta {
        upserts: IndexMap<String, Value>,
        removals: Vec<String>,
    },
}

/// Keys an adapter doesn't own though they share its prefix: asked with each key's last published value.
pub type Ignore = Box<dyn Fn(&str, Option<&Value>) -> bool + Send>;

/// What an adapter publishes: its keys' values, and the keys it doesn't own though they share its prefix.
pub struct Extraction {
    pub values: IndexMap<String, Value>,
    pub ignore: Option<Ignore>,
}

/// Turns part of the app's state into records with a key prefix, and records back into it.
pub trait Adapter: Send {
    fn prefix(&self) -> &str;
    /// The values to publish, or none while the app's state isn't ready.
    fn extract(&mut self, base: &dyn Fn(&str) -> Option<Value>) -> Option<Extraction>;
    /// Applies the visible records under the prefix; `false` keeps the changed keys for the next cycle.
    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        changed: &IndexSet<String>,
        base: &dyn Fn(&str) -> Option<Value>,
    ) -> bool;
    /// Visible records the local store could not keep. They stay on the chain, outside the deletion baseline.
    fn not_stored(
        &self,
        _view: &IndexMap<String, Value>,
        _changed: &IndexSet<String>,
    ) -> std::collections::HashSet<String> {
        Default::default()
    }
    /// When a value was made, for a record published for the first time.
    fn edited_at(&self, _value: &Value) -> Option<i64> {
        None
    }
    /// Publishes nothing until the scope has joined, so a new device takes the chain's values.
    fn adopt_remote_on_join(&self) -> bool {
        false
    }
    /// Fast publish entry point with direct access to raw canonical `base` JSON and its prefix revision token.
    /// Defaults to calling `extract`, preserving all existing adapters unchanged.
    fn plan_publish(&mut self, base: &IndexMap<String, String>, _token: BaseToken) -> PublishPlan {
        match self.extract(&|key| parse_base(base.get(key))) {
            Some(extraction) => PublishPlan::Full(extraction),
            None => PublishPlan::Skip,
        }
    }
    /// Called after `publish_adapter` finishes applying a `Full` or `Delta` plan, with the updated `BaseToken`.
    fn on_base_synced(&mut self, _token: BaseToken) {}
}

/// Saves the scope, with the batches about to be written in its journal, so they survive a crash; they're written only
/// once it returns.
pub type Persist = Arc<dyn Fn(&ScopeState) -> Result<(), String> + Send + Sync>;

/// Whether a record has expired and is dropped at the next snapshot.
pub type Expired = Arc<dyn Fn(&str, &Value, i64) -> bool + Send + Sync>;

#[derive(Clone)]
pub struct ScopeOptions {
    pub chain_state: Option<ChainState>,
    pub expired: Option<Expired>,
    pub tombstone_ttl: i64,
    pub compact_after_files: usize,
    pub compact_interval: i64,
    pub prune_grace: i64,
    pub damaged_give_up: i64,
    pub persist: Option<Persist>,
}

impl Default for ScopeOptions {
    fn default() -> Self {
        Self {
            chain_state: None,
            expired: None,
            tombstone_ttl: 45 * 86_400_000,
            // Allow up to one relay removal batch when small logs would
            // otherwise keep forcing a much larger snapshot.
            compact_after_files: bay_sync_protocol::MAX_IDS - 1,
            compact_interval: 10 * 60_000,
            prune_grace: 60 * 60_000,
            damaged_give_up: 86_400_000,
            persist: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ScopeError {
    #[error(
        "Sync paused because saved space links conflict with the default profile or each other."
    )]
    InvalidSpaceLinks,
    #[error(transparent)]
    Relay(RelayError),
    #[error("{0}")]
    Folder(String),
    #[error("Couldn’t save sync’s progress: {0}")]
    Persist(String),
}

impl From<TransportError> for ScopeError {
    fn from(error: TransportError) -> Self {
        match error {
            TransportError::Relay(error) => Self::Relay(error),
            TransportError::Folder(reason) => Self::Folder(reason),
        }
    }
}

pub fn covered(vv: &IndexMap<String, i64>, (device, seq): (&str, i64)) -> bool {
    vv.get(device).copied().unwrap_or(0) >= seq
}

fn mark_applied(state: &mut ScopeState, device: &str, seq: i64) {
    if covered(&state.vv, (device, seq)) {
        return;
    }
    let mut extra: std::collections::BTreeSet<i64> = state
        .extra
        .get(device)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .collect();
    extra.insert(seq);
    let mut top = state.vv.get(device).copied().unwrap_or(0);
    while extra.remove(&(top + 1)) {
        top += 1;
    }
    state.vv.insert(device.into(), top);
    if extra.is_empty() {
        state.extra.shift_remove(device);
    } else {
        state
            .extra
            .insert(device.into(), extra.into_iter().collect());
    }
}

fn is_applied(state: &ScopeState, (device, seq): (&str, i64)) -> bool {
    covered(&state.vv, (device, seq))
        || state
            .extra
            .get(device)
            .is_some_and(|extra| extra.contains(&seq))
}

fn see(state: &mut ScopeState, device: &str, at: i64) {
    if state.seen.get(device).is_none_or(|seen| at > *seen) {
        state.seen.insert(device.into(), at);
    }
}

fn merge_record(state: &mut ScopeState, key: &str, record: SyncRecord, clock: &mut Clock) -> bool {
    clock.observe(&record.h);
    if state
        .records
        .get(key)
        .is_some_and(|current| current.h >= record.h)
    {
        return false;
    }
    state.set_record(key.into(), record);
    true
}

pub fn ingest_log(
    state: &mut ScopeState,
    file: &LogFile,
    clock: &mut Clock,
    changed: &mut IndexSet<String>,
) {
    see(state, &file.device, file.at);
    if is_applied(state, (&file.device, file.seq)) {
        return;
    }
    for op in &file.ops {
        if merge_record(
            state,
            &op.k,
            SyncRecord {
                h: op.h.clone(),
                v: op.v.clone(),
                o: (file.device.clone(), file.seq),
            },
            clock,
        ) {
            changed.insert(op.k.clone());
        }
    }
    mark_applied(state, &file.device, file.seq);
}

pub fn ingest_snapshot(
    state: &mut ScopeState,
    file: &SnapshotFile,
    clock: &mut Clock,
    changed: &mut IndexSet<String>,
) {
    for (device, at) in &file.seen {
        see(state, device, *at);
    }
    see(state, &file.device, file.at);
    for (key, record) in &file.records {
        // This replica already applied the change that wrote this record and no longer has the key: it was deleted
        // and the tombstone collected (or it expired). An older snapshot mustn't bring it back.
        if !state.records.contains_key(key) && is_applied(state, (&record.o.0, record.o.1)) {
            continue;
        }
        if merge_record(state, key, record.clone(), clock) {
            changed.insert(key.clone());
        }
    }
    state.records.retain(|key, record| {
        if !file.records.contains_key(key) && covered(&file.vv, (&record.o.0, record.o.1)) {
            changed.insert(key.clone());
            if let Some(changes) = &mut state.changes {
                changes.records.remove(key);
            }
            false
        } else {
            true
        }
    });
    for (device, seq) in &file.vv {
        if *seq > state.vv.get(device).copied().unwrap_or(0) {
            state.vv.insert(device.clone(), *seq);
            let mut extra: Vec<i64> = state
                .extra
                .get(device)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|s| s > seq)
                .collect();
            let mut top = *seq;
            while extra.first() == Some(&(top + 1)) {
                top = extra.remove(0);
                state.vv.insert(device.clone(), top);
            }
            if extra.is_empty() {
                state.extra.shift_remove(device);
            } else {
                state.extra.insert(device.clone(), extra);
            }
        }
    }
}

/// The live records under a prefix, in the order they were first written here.
pub fn visible(state: &ScopeState, prefix: &str) -> IndexMap<String, Value> {
    state
        .records
        .iter()
        .filter_map(|(key, record)| {
            record
                .v
                .as_ref()
                .filter(|_| key.starts_with(prefix))
                .map(|value| (key.clone(), value.clone()))
        })
        .collect()
}

fn parse_base(json: Option<&String>) -> Option<Value> {
    json.and_then(|json| serde_json::from_str(json).ok())
}

fn put_record(
    state: &mut ScopeState,
    key: &str,
    value: Option<Value>,
    adapter: &dyn Adapter,
    clock: &mut Clock,
    device: &str,
    published: &mut IndexSet<String>,
) {
    let known = state.records.get(key);
    let edited_at = if known.is_none() {
        value.as_ref().and_then(|value| adapter.edited_at(value))
    } else {
        None
    };
    let h = match edited_at {
        Some(at) => clock.at(at),
        None => clock.tick(),
    };
    if known.is_some_and(|known| known.h >= h) {
        return;
    }
    state.set_record(
        key.into(),
        SyncRecord {
            h: h.clone(),
            v: value.clone(),
            o: (device.into(), state.seq + 1),
        },
    );
    state.outbox.push(Op {
        k: key.into(),
        h,
        v: value,
    });
    published.insert(key.to_owned());
}

pub fn publish_adapter(
    state: &mut ScopeState,
    adapter: &mut dyn Adapter,
    clock: &mut Clock,
    device: &str,
) -> IndexSet<String> {
    let mut published = IndexSet::new();
    if adapter.adopt_remote_on_join() && !state.joined {
        return published;
    }
    let prefix = adapter.prefix().to_owned();
    let token = state.base_token(&prefix);
    let plan = adapter.plan_publish(&state.base, token);
    match plan {
        PublishPlan::Skip => return published,
        PublishPlan::Delta { upserts, removals } => {
            for (key, value) in upserts {
                let json = canonical(&value);
                if state.base.get(&key) == Some(&json) {
                    continue;
                }
                state.base_insert(key.clone(), json);
                put_record(
                    state,
                    &key,
                    Some(value),
                    &*adapter,
                    clock,
                    device,
                    &mut published,
                );
            }
            for key in removals {
                if state.base_remove(&key) {
                    put_record(state, &key, None, &*adapter, clock, device, &mut published);
                }
            }
            adapter.on_base_synced(state.base_token(&prefix));
        }
        PublishPlan::Full(extraction) => {
            let use_counts = colon_prefix(&prefix) == Some(prefix.as_str());
            let before_count = if use_counts {
                state.ensure_prefix_counts();
                state
                    .base_cache
                    .prefix_counts
                    .as_ref()
                    .and_then(|counts| counts.get(&prefix).copied())
                    .unwrap_or(0)
            } else {
                0
            };
            let mut seen_existing = 0usize;
            for (key, value) in &extraction.values {
                let existing = state.base.get(key);
                if existing.is_some() && use_counts && key.starts_with(&prefix) {
                    seen_existing += 1;
                }
                let json = canonical(value);
                if existing == Some(&json) {
                    continue;
                }
                state.base_insert(key.clone(), json);
                put_record(
                    state,
                    key,
                    Some(value.clone()),
                    &*adapter,
                    clock,
                    device,
                    &mut published,
                );
            }
            let needs_stale_scan = if use_counts {
                seen_existing < before_count
            } else {
                !state.base.is_empty()
            };
            if needs_stale_scan {
                let mut stale: Vec<String> = Vec::new();
                let ignore = extraction.ignore.as_ref();
                state.base.retain(|key, raw| {
                    if key.starts_with(&prefix)
                        && !extraction.values.contains_key(key)
                        && !ignore.is_some_and(|ignore| ignore(key, parse_base(Some(raw)).as_ref()))
                    {
                        if let Some(changes) = &mut state.changes {
                            changes.base.remove(key);
                        }
                        stale.push(key.clone());
                        false
                    } else {
                        true
                    }
                });
                if !stale.is_empty() {
                    state.base_cache.all_rev = state.base_cache.all_rev.wrapping_add(1);
                    if use_counts {
                        state.base_cache.removed(&prefix, stale.len());
                    } else {
                        state.base_cache.prefix_counts = None;
                    }
                    for key in stale {
                        put_record(state, &key, None, &*adapter, clock, device, &mut published);
                    }
                }
            }
            adapter.on_base_synced(state.base_token(&prefix));
        }
    }
    published
}

pub fn publish(
    state: &mut ScopeState,
    adapters: &mut [Box<dyn Adapter>],
    clock: &mut Clock,
    device: &str,
) -> IndexSet<String> {
    let mut published = IndexSet::new();
    for adapter in adapters.iter_mut() {
        published.extend(publish_adapter(state, adapter.as_mut(), clock, device));
    }
    published
}

async fn flush_inner(
    state: &mut ScopeState,
    transport: &dyn Transport,
    scope: &str,
    device: &str,
    now: i64,
    options: &ScopeOptions,
) -> Result<bool, ScopeError> {
    let mut mutated = false;
    if !state.outbox.is_empty() {
        state.seq += 1;
        let file = LogFile {
            v: 1,
            kind: LogKind::Log,
            device: device.into(),
            seq: state.seq,
            at: now,
            ops: std::mem::take(&mut state.outbox),
        };
        state.journal.get_or_insert_with(Vec::new).push(file);
        mutated = true;
    }
    if state.journal.as_ref().is_none_or(Vec::is_empty) {
        return Ok(mutated);
    }
    if let Some(persist) = &options.persist {
        persist(state).map_err(ScopeError::Persist)?;
    }
    while let Some(file) = state
        .journal
        .as_ref()
        .and_then(|journal| journal.first())
        .cloned()
    {
        let payload = serde_json::to_string(&file).expect("a log file serializes");
        let id = transport.write(scope, &payload).await?;
        state.set_file(
            id,
            FileMeta {
                d: file.device.clone(),
                k: FileKind::Log,
                bytes: payload.len(),
                s: Some(file.seq),
                vv: None,
                at: file.at,
            },
        );
        if let Some(journal) = state.journal.as_mut() {
            journal.remove(0);
        }
        mark_applied(state, &file.device, file.seq);
        see(state, &file.device, now);
        mutated = true;
    }
    if state.journal.is_some() {
        state.journal = None;
        mutated = true;
    }
    Ok(mutated)
}

pub async fn flush(
    state: &mut ScopeState,
    transport: &dyn Transport,
    scope: &str,
    device: &str,
    now: i64,
    options: &ScopeOptions,
) -> Result<(), ScopeError> {
    flush_inner(state, transport, scope, device, now, options)
        .await
        .map(|_| ())
}

/// After a restart, puts back the batches `persist` saved that `state` (as last saved) doesn't have yet. Batches
/// above `written` may not have been written and are sent again by the next flush.
pub fn restore_journal(
    state: &mut ScopeState,
    batches: &[LogFile],
    clock: &mut Clock,
    written: i64,
) {
    let saved = state.seq;
    let mut batches = batches.to_vec();
    batches.sort_by_key(|file| file.seq);
    for file in batches {
        if file.seq <= state.seq {
            continue;
        }
        // The saved outbox went out in the batch after the saved seq.
        if file.seq == saved + 1 {
            state.outbox.clear();
        }
        for op in &file.ops {
            merge_record(
                state,
                &op.k,
                SyncRecord {
                    h: op.h.clone(),
                    v: op.v.clone(),
                    o: (file.device.clone(), file.seq),
                },
                clock,
            );
            match &op.v {
                None => {
                    state.base_remove(&op.k);
                }
                Some(value) => {
                    state.base_insert(op.k.clone(), canonical(value));
                }
            }
        }
        state.seq = file.seq;
        if file.seq <= written {
            mark_applied(state, &file.device, file.seq);
        } else {
            state.journal.get_or_insert_with(Vec::new).push(file);
        }
    }
    state.seq = state.seq.max(written);
}

/// The last seq known to be written.
pub fn written_seq(state: &ScopeState) -> i64 {
    state.seq
        - state
            .journal
            .as_ref()
            .map_or(0, |journal| journal.len() as i64)
}

#[derive(Default)]
struct Pulled {
    changed: IndexSet<String>,
    mutated: bool,
    verified_snapshot: Option<String>,
}

async fn pull_inner(
    state: &mut ScopeState,
    transport: &dyn Transport,
    scope: &str,
    clock: &mut Clock,
    now: i64,
    options: &ScopeOptions,
    verify: Option<&str>,
) -> Result<Pulled, ScopeError> {
    let known: Vec<String> = state
        .files
        .keys()
        .filter(|id| Some(id.as_str()) != verify)
        .cloned()
        .collect();
    // Use the pre-cycle version only after this scope has completed a read.
    // Never advance it on an error or cancellation, or renew it on a hit.
    let cached = state.last_read.take().filter(|&(version, at)| {
        Some(version) == options.chain_state
            && (0..300_000).contains(&now.saturating_sub(at))
            && verify.is_none()
            && state.damaged.is_empty()
            && state.pending == 0
    });
    let mut progress = Pulled::default();
    let previous = state.unapplied.len();
    let listing = transport
        .read_batches(scope, &known, cached.is_some(), &mut |files| {
            let batch = Listing {
                files,
                ..Listing::default()
            };
            let merged = ingest_batch(state, clock, now, options, verify, &batch);
            // An interrupted pull must replay these keys to adapters even though
            // the next listing will skip their already-merged files.
            for key in merged.changed {
                if progress.changed.insert(key.clone()) {
                    state.unapplied.push(key);
                }
            }
            progress.mutated |= merged.mutated;
            progress.verified_snapshot = progress
                .verified_snapshot
                .take()
                .or(merged.verified_snapshot);
            Ok(())
        })
        .await?;
    state.unapplied.truncate(previous);
    let verify = verify.filter(|id| transport.can_verify(scope, id));
    let mut pulled = merge_listing(state, clock, now, options, verify, listing);
    state.last_read = cached.or_else(|| options.chain_state.map(|version| (version, now)));
    pulled.mutated |= progress.mutated;
    progress.changed.extend(pulled.changed);
    pulled.changed = progress.changed;
    if verify.is_some() && progress.verified_snapshot.is_some() {
        pulled.verified_snapshot = progress.verified_snapshot;
    }
    Ok(pulled)
}

fn ingest_batch(
    state: &mut ScopeState,
    clock: &mut Clock,
    now: i64,
    options: &ScopeOptions,
    verify: Option<&str>,
    listing: &Listing,
) -> Pulled {
    let mut verified_snapshot = None;
    let mut changed = IndexSet::new();
    let mut parsed: Vec<(String, SyncFile, usize)> = Vec::new();
    let mut mutated = false;

    let bad = |state: &mut ScopeState, id: &str, mutated: &mut bool| {
        let since = *state.damaged.entry(id.into()).or_insert_with(|| {
            *mutated = true;
            now
        });
        if now - since > options.damaged_give_up {
            state.set_file(
                id.into(),
                FileMeta {
                    d: String::new(),
                    k: FileKind::Bad,
                    bytes: 0,
                    s: None,
                    vv: None,
                    at: now,
                },
            );
            state.damaged.shift_remove(id);
            *mutated = true;
        }
    };

    for (id, payload) in &listing.files {
        let file = serde_json::from_str::<SyncFile>(payload)
            .or_else(|_| serde_json::from_str(&without_lone_surrogates(payload)));
        match file {
            Ok(SyncFile::Snapshot(snapshot))
                if Some(id.as_str()) == verify
                    && snapshot.v == 1
                    && state.files.get(id).is_some_and(|meta| {
                        meta.d == snapshot.device
                            && meta.at == snapshot.at
                            && meta.vv.as_ref() == Some(&snapshot.vv)
                    }) =>
            {
                // Already merged. Reopening it proves the snapshot is still available to a new peer.
                if !listing.pending.contains(id) {
                    verified_snapshot = Some(id.clone());
                }
                mutated |= state.damaged.shift_remove(id).is_some();
            }
            Ok(file)
                if matches!(&file, SyncFile::Log(log) if log.v == 1)
                    || matches!(&file, SyncFile::Snapshot(snapshot) if snapshot.v == 1) =>
            {
                parsed.push((id.clone(), file, payload.len()));
            }
            _ => bad(state, id, &mut mutated),
        }
    }
    for (id, _) in &listing.damaged {
        bad(state, id, &mut mutated);
    }
    // Snapshots first: a stable sort, as JavaScript's.
    parsed.sort_by_key(|(_, file, _)| !matches!(file, SyncFile::Snapshot(_)));

    if !parsed.is_empty() {
        mutated = true;
    }
    for (id, file, bytes) in &parsed {
        match file {
            SyncFile::Snapshot(snapshot) => {
                ingest_snapshot(state, snapshot, clock, &mut changed);
                state.set_file(
                    id.clone(),
                    FileMeta {
                        d: snapshot.device.clone(),
                        k: FileKind::Snapshot,
                        bytes: *bytes,
                        s: None,
                        vv: Some(snapshot.vv.clone()),
                        at: snapshot.at,
                    },
                );
            }
            SyncFile::Log(log) => {
                ingest_log(state, log, clock, &mut changed);
                state.set_file(
                    id.clone(),
                    FileMeta {
                        d: log.device.clone(),
                        k: FileKind::Log,
                        bytes: *bytes,
                        s: Some(log.seq),
                        vv: None,
                        at: log.at,
                    },
                );
            }
        }
        state.damaged.shift_remove(id);
    }

    Pulled {
        changed,
        mutated,
        verified_snapshot,
    }
}

fn merge_listing(
    state: &mut ScopeState,
    clock: &mut Clock,
    now: i64,
    options: &ScopeOptions,
    verify: Option<&str>,
    listing: Listing,
) -> Pulled {
    let mut pulled = ingest_batch(state, clock, now, options, verify, &listing);
    let present: HashSet<&String> = listing.present.iter().collect();
    let files_before = state.files.len();
    state.retain_files(|id| present.contains(id));
    if state.files.len() != files_before {
        pulled.mutated = true;
    }
    let damaged_before = state.damaged.len();
    state.damaged.retain(|id, _| present.contains(id));
    if state.damaged.len() != damaged_before {
        pulled.mutated = true;
    }
    let next_pending = listing.pending.len() as i64;
    if state.pending != next_pending {
        state.pending = next_pending;
        pulled.mutated = true;
    }
    pulled
}

impl SnapshotFile {
    /// Reconstruct a fresh peer from the other files on both sides of a mirror.
    /// None means removing this old snapshot cannot lose records or coverage.
    /// Otherwise keep the original and return only records the relay still needs.
    pub fn missing_from(mut self, mirrored: Listing) -> Option<Self> {
        let mut peer = ScopeState::default();
        let at = self.at;
        let mut clock = Clock::new(&self.device, None, Box::new(move || at));
        merge_listing(
            &mut peer,
            &mut clock,
            at,
            &ScopeOptions::default(),
            None,
            mirrored,
        );
        let covered = self.vv.iter().all(|(d, s)| covered(&peer.vv, (d, *s)));
        let represented = self.records.iter().all(|(key, record)| {
            peer.records
                .get(key)
                .is_some_and(|other| other == record || other.h > record.h)
        });
        let mut changed = IndexSet::new();
        ingest_snapshot(&mut peer, &self, &mut clock, &mut changed);
        if covered && represented && changed.is_empty() {
            return None;
        }
        self.records.retain(|key, _| changed.contains(key));
        // A partial v1 snapshot must never claim a whole batch. Peers would
        // treat omitted keys as deletions and could prune the original logs.
        self.vv.clear();
        Some(self)
    }
}

pub async fn pull(
    state: &mut ScopeState,
    transport: &dyn Transport,
    scope: &str,
    clock: &mut Clock,
    now: i64,
    options: &ScopeOptions,
) -> Result<IndexSet<String>, ScopeError> {
    pull_inner(state, transport, scope, clock, now, options, None)
        .await
        .map(|pull| pull.changed)
}

pub fn apply_adapter(
    state: &mut ScopeState,
    adapter: &mut dyn Adapter,
    keys: &IndexSet<String>,
) -> bool {
    let mine: IndexSet<String> = keys
        .iter()
        .filter(|key| key.starts_with(adapter.prefix()))
        .cloned()
        .collect();
    if mine.is_empty() {
        return true;
    }
    let view = visible(state, adapter.prefix());
    if !adapter.apply(&view, &mine, &|key| parse_base(state.base.get(key))) {
        return false;
    }
    let mut remove_keys = adapter.not_stored(&view, &mine);
    for key in mine {
        if remove_keys.contains(&key) {
            continue;
        }
        match view.get(&key) {
            Some(value) => {
                state.base_insert(key, canonical(value));
            }
            None => {
                remove_keys.insert(key);
            }
        }
    }
    if !remove_keys.is_empty() {
        let mut removed_counts: HashMap<String, usize> = HashMap::new();
        let mut removed_any = false;
        state.base.retain(|k, _| {
            if remove_keys.contains(k) {
                if let Some(changes) = &mut state.changes {
                    changes.base.remove(k);
                }
                removed_any = true;
                if let Some(prefix) = colon_prefix(k) {
                    *removed_counts.entry(prefix.to_owned()).or_insert(0) += 1;
                }
                false
            } else {
                true
            }
        });
        if removed_any {
            state.base_cache.all_rev = state.base_cache.all_rev.wrapping_add(1);
            for (prefix, removed) in removed_counts {
                state.base_cache.removed(&prefix, removed);
            }
        }
    }
    true
}

/// Count only batches that a new snapshot could cover for the first time. Files kept for
/// the grace period, duplicate retries and batches beyond a gap do not advance a snapshot.
fn needs_snapshot(state: &ScopeState, now: i64, options: &ScopeOptions) -> bool {
    // Wait for enough batches however old they are, or a large space with a few edits a day
    // would upload itself daily. Then amortize a full upload over roughly its own size in
    // edits. The file cap and age bound catch-up work when every edit is tiny.
    const MIN_BATCHES: usize = 41;
    const MAX_AGE: i64 = 24 * 60 * 60_000;
    let mut newest = state.snapshot_at;
    let mut snapshot_bytes = 0;
    let mut saved = HashMap::<&str, i64>::new();
    for (id, file) in &state.files {
        if file.k == FileKind::Snapshot && !state.damaged.contains_key(id) {
            if file.at >= newest {
                newest = file.at;
                snapshot_bytes = file.bytes;
            }
            for (device, seq) in file.vv.iter().flatten() {
                let top = saved.entry(device).or_default();
                *top = (*top).max(*seq);
            }
        }
    }
    if now.saturating_sub(newest) < options.compact_interval {
        return false;
    }
    let mut batches = HashSet::new();
    let mut bytes = 0usize;
    let mut oldest = now;
    for file in state.files.values() {
        if file.k == FileKind::Log
            && let Some(seq) = file.s
            && seq > saved.get(file.d.as_str()).copied().unwrap_or_default()
            && covered(&state.vv, (&file.d, seq))
            && batches.insert((file.d.as_str(), seq))
        {
            bytes = bytes.saturating_add(file.bytes);
            oldest = oldest.min(file.at);
        }
    }
    batches.len() > options.compact_after_files
        || (batches.len() >= MIN_BATCHES
            && (bytes >= snapshot_bytes || now.saturating_sub(oldest) >= MAX_AGE))
}

fn covered_log(file: &FileMeta, vv: &IndexMap<String, i64>, now: i64, grace: i64) -> bool {
    file.k == FileKind::Log
        && now.saturating_sub(file.at) >= grace
        && file.s.is_some_and(|seq| covered(vv, (&file.d, seq)))
}

/// Once this device's latest snapshot has aged through the grace period, finish pruning
/// its logs in one batch. Recheck the snapshot in the regular listing, without another poll.
fn snapshot_to_verify(state: &ScopeState, device: &str, now: i64, grace: i64) -> Option<String> {
    let (id, snapshot) = state
        .files
        .iter()
        .filter(|(_, file)| file.k == FileKind::Snapshot)
        .max_by_key(|(_, file)| file.at)?;
    if snapshot.d != device || now.saturating_sub(snapshot.at) < grace {
        return None;
    }
    let vv = snapshot.vv.as_ref()?;
    state
        .files
        .values()
        .any(|file| covered_log(file, vv, now, grace))
        .then(|| id.clone())
}

async fn prune_files(
    state: &mut ScopeState,
    transport: &dyn Transport,
    scope: &str,
    prune: Vec<String>,
) -> Result<(), ScopeError> {
    if !prune.is_empty() {
        transport.remove(scope, &prune).await?;
        let prune_set: HashSet<String> = prune.into_iter().collect();
        state.retain_files(|id| !prune_set.contains(id));
    }
    Ok(())
}

pub async fn compact(
    state: &mut ScopeState,
    transport: &dyn Transport,
    scope: &str,
    device: &str,
    now: i64,
    options: &ScopeOptions,
    force: bool,
) -> Result<bool, ScopeError> {
    // History expiry may bring the snapshot back under the cap. Try once a day,
    // including after a restart, and don't let a backwards clock block the retry.
    if !force
        && transport.uses_relay()
        && state
            .snapshot_deferred_at
            .is_some_and(|at| (0..86_400_000).contains(&now.saturating_sub(at)))
    {
        return Ok(false);
    }
    if !force && !needs_snapshot(state, now, options) {
        return Ok(false);
    }
    flush(state, transport, scope, device, now, options).await?;
    let mut records = IndexMap::new();
    for (key, record) in &state.records {
        let drop = match &record.v {
            None => now - hlc_wall(&record.h) > options.tombstone_ttl,
            Some(value) => options
                .expired
                .as_ref()
                .is_some_and(|expired| expired(key, value, now)),
        };
        if !drop {
            records.insert(key.clone(), record.clone());
        }
    }
    let vv = state.vv.clone();
    let file = SnapshotFile {
        v: 1,
        kind: SnapshotKind::Snapshot,
        device: device.into(),
        at: now,
        vv: vv.clone(),
        seen: state.seen.clone(),
        records,
    };
    let payload = serde_json::to_string(&file).expect("a snapshot serializes");
    if transport.uses_relay() && !bay_sync::SyncKeys::fits_relay(&payload) {
        state.snapshot_deferred_at = Some(now);
        return Ok(false);
    }
    let id = match transport.write_snapshot(scope, &payload).await {
        Err(TransportError::Relay(error)) if error.file_too_big() => {
            state.snapshot_deferred_at = Some(now);
            return Ok(false);
        }
        result => result?,
    };
    // Commit expiry only once the replacement is available to every reader.
    if let Some(changes) = &mut state.changes {
        for key in state.records.keys() {
            if !file.records.contains_key(key) {
                changes.records.remove(key);
            }
        }
    }
    state.records = file.records;
    state.snapshot_deferred_at = None;
    state.set_file(
        id.clone(),
        FileMeta {
            d: device.into(),
            k: FileKind::Snapshot,
            bytes: payload.len(),
            s: None,
            vv: Some(vv.clone()),
            at: now,
        },
    );
    state.snapshot_at = now;
    let dominated = |other: &IndexMap<String, i64>| {
        other
            .iter()
            .all(|(device, seq)| vv.get(device).copied().unwrap_or(0) >= *seq)
    };
    let prune: Vec<String> = state
        .files
        .iter()
        .filter(|(file_id, file)| {
            if **file_id == id || now.saturating_sub(file.at) < options.prune_grace {
                return false;
            }
            match file.k {
                FileKind::Log => covered(&vv, (&file.d, file.s.unwrap_or(i64::MAX))),
                FileKind::Snapshot => dominated(file.vv.as_ref().unwrap_or(&IndexMap::new())),
                FileKind::Bad => false,
            }
        })
        .map(|(file_id, _)| file_id.clone())
        .collect();
    prune_files(state, transport, scope, prune).await?;
    Ok(true)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CycleResult {
    pub published: usize,
    pub changed: usize,
    pub pending: i64,
    pub compacted: bool,
    pub snapshot_deferred: bool,
    /// Whether any persisted field of `ScopeState` was mutated during this cycle.
    pub mutated: bool,
}

/// One cycle of a scope: publish, write, read, apply, write what applying changed, and compact now and then.
pub async fn sync_scope(
    scope: &str,
    state: &mut ScopeState,
    transport: &dyn Transport,
    adapters: &mut [Box<dyn Adapter>],
    clock: &mut Clock,
    device: &str,
    options: &ScopeOptions,
) -> Result<CycleResult, ScopeError> {
    let mut published = publish(state, adapters, clock, device).len();
    let mut mutated = published > 0;
    mutated |= flush_inner(state, transport, scope, device, clock.now(), options).await?;
    let now = clock.now();
    let verify = snapshot_to_verify(state, device, now, options.prune_grace)
        .filter(|id| transport.can_verify(scope, id));
    let pulled = pull_inner(
        state,
        transport,
        scope,
        clock,
        now,
        options,
        verify.as_deref(),
    )
    .await?;
    mutated |= pulled.mutated;
    let changed = pulled.changed;
    let changed_count = changed.len();
    if !changed.is_empty() || !state.unapplied.is_empty() {
        let mut keys: IndexSet<String> = state.unapplied.iter().cloned().chain(changed).collect();
        let mut unapplied = Vec::new();
        for adapter in adapters.iter_mut() {
            let prefix = adapter.prefix().to_owned();
            if !keys.iter().any(|key| key.starts_with(&prefix)) {
                continue;
            }
            let late = publish_adapter(state, adapter.as_mut(), clock, device);
            published += late.len();
            if !late.is_empty() {
                mutated = true;
                keys.retain(|key| !late.contains(key));
            }
            if apply_adapter(state, adapter.as_mut(), &keys) {
                mutated = true;
            } else {
                unapplied.extend(keys.iter().filter(|key| key.starts_with(&prefix)).cloned());
            }
        }
        unapplied.extend(
            keys.iter()
                .filter(|key| {
                    !adapters
                        .iter()
                        .any(|adapter| key.starts_with(adapter.prefix()))
                })
                .cloned(),
        );
        if state.unapplied != unapplied {
            state.unapplied = unapplied;
            mutated = true;
        }
    }
    if (state.await_remote != Some(true) || state.seen.keys().any(|seen| seen != device))
        && (!state.joined || state.await_remote.is_some())
    {
        state.joined = true;
        state.await_remote = None;
        mutated = true;
    }
    mutated |= flush_inner(state, transport, scope, device, clock.now(), options).await?;
    let deferred = state.snapshot_deferred_at;
    let compacted = compact(state, transport, scope, device, clock.now(), options, false).await?;
    let snapshot_deferred = !compacted && deferred != state.snapshot_deferred_at;
    mutated |= compacted || snapshot_deferred;
    if !compacted
        && let Some(snapshot) = pulled
            .verified_snapshot
            .as_ref()
            .and_then(|id| state.files.get(id))
        && let Some(vv) = &snapshot.vv
    {
        // Only the verified vector authorizes deletes here. The local vector may have
        // advanced since the snapshot, and concurrent snapshots may contain other changes.
        let prune: Vec<_> = state
            .files
            .iter()
            .filter(|(_, file)| covered_log(file, vv, now, options.prune_grace))
            .map(|(id, _)| id.clone())
            .collect();
        mutated |= !prune.is_empty();
        prune_files(state, transport, scope, prune).await?;
    }
    Ok(CycleResult {
        published,
        changed: changed_count,
        pending: state.pending,
        compacted,
        snapshot_deferred,
        mutated,
    })
}

#[cfg(test)]
mod perf_regression_tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use serde_json::json;

    use super::*;
    use crate::sync::transport::{Listing, TransportError};

    struct MemTransport {
        files: Mutex<IndexMap<String, String>>,
        counter: AtomicUsize,
        on_read: Mutex<Option<Box<dyn FnOnce() + Send>>>,
        fail_next_write: Mutex<bool>,
    }

    impl MemTransport {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                files: Mutex::new(IndexMap::new()),
                counter: AtomicUsize::new(0),
                on_read: Mutex::new(None),
                fail_next_write: Mutex::new(false),
            })
        }
    }

    #[async_trait::async_trait]
    impl Transport for MemTransport {
        async fn write(&self, scope: &str, payload: &str) -> Result<String, TransportError> {
            if std::mem::take(&mut *self.fail_next_write.lock().unwrap()) {
                return Err(RelayError::Offline.into());
            }
            let id = format!("f{}", self.counter.fetch_add(1, Ordering::SeqCst) + 1);
            self.files
                .lock()
                .unwrap()
                .insert(format!("{scope}/{id}"), payload.to_owned());
            Ok(id)
        }

        async fn read(&self, scope: &str, known: &[String]) -> Result<Listing, TransportError> {
            let listing = {
                let files = self.files.lock().unwrap();
                let mut listing = Listing::default();
                for (name, payload) in files.iter() {
                    let Some(id) = name.strip_prefix(&format!("{scope}/")) else {
                        continue;
                    };
                    listing.present.push(id.to_owned());
                    if !known.iter().any(|k| k == id) {
                        listing.files.push((id.to_owned(), payload.clone()));
                    }
                }
                listing
            };
            if let Some(hook) = self.on_read.lock().unwrap().take() {
                hook();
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

    struct CountingAdapter {
        prefix: &'static str,
        store: Arc<Mutex<IndexMap<String, Value>>>,
        extract_calls: Arc<AtomicUsize>,
    }

    impl Adapter for CountingAdapter {
        fn prefix(&self) -> &str {
            self.prefix
        }

        fn extract(&mut self, _base: &dyn Fn(&str) -> Option<Value>) -> Option<Extraction> {
            self.extract_calls.fetch_add(1, Ordering::SeqCst);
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
                    Some(v) => {
                        store.insert(key.clone(), v.clone());
                    }
                    None => {
                        store.shift_remove(key);
                    }
                }
            }
            true
        }
    }

    #[test]
    fn seeded_peer_edits_replay_like_full_scope_saves() {
        use local::LocalState;
        let temp = tempfile::tempdir().unwrap();
        let keys = bay_sync::SyncKeys::new([4; 32]);
        let transport = MemTransport::new();
        let mut local = LocalState::default();
        let mut scopes = IndexMap::from([("s".to_string(), ScopeState::default())]);
        let mut peer = ScopeState::default();
        let mut stores = [0, 1].map(|_| Arc::new(Mutex::new(IndexMap::new())));
        let mut clocks = ["a", "b"].map(|id| Clock::new(id, None, Box::new(|| 1000)));
        let options = ScopeOptions {
            compact_after_files: 4,
            compact_interval: 0,
            prune_grace: 0,
            ..ScopeOptions::default()
        };
        let mut seed = 0x628bd385f0123abc_u64;
        for round in 0..64 {
            for i in [1, 0] {
                let store = &mut stores[i];
                for _ in 0..4 {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    let key = format!("x:{}", seed % 20);
                    let mut rows = store.lock().unwrap();
                    if seed & 32 == 0 {
                        rows.shift_remove(&key);
                    } else {
                        rows.insert(key, json!(seed));
                    }
                }
                let mut adapters: Vec<Box<dyn Adapter>> = vec![Box::new(CountingAdapter {
                    prefix: "x:",
                    store: store.clone(),
                    extract_calls: Arc::default(),
                })];
                let state = if i == 0 { &mut scopes["s"] } else { &mut peer };
                pollster::block_on(sync_scope(
                    "s",
                    state,
                    transport.as_ref(),
                    &mut adapters,
                    &mut clocks[i],
                    ["a", "b"][i],
                    &options,
                ))
                .unwrap();
            }
            // Include two cycles with a single commit, as when a save has to be retried.
            if round % 5 == 2 {
                continue;
            }
            local
                .save(temp.path(), &keys, "a", &mut scopes, round * 15_000)
                .unwrap();
            let (_, restored) = LocalState::load(temp.path(), &keys, "a").unwrap();
            assert_eq!(
                serde_json::to_string(&restored).unwrap(),
                serde_json::to_string(&scopes).unwrap(),
                "round {round}"
            );
        }
    }

    #[test]
    fn idle_cycle_skips_second_publish_pass_and_reports_unmutated() {
        let transport = MemTransport::new();
        let store = Arc::new(Mutex::new(IndexMap::from([("x:1".into(), json!("v1"))])));
        let calls = Arc::new(AtomicUsize::new(0));
        let mut state = ScopeState::default();
        let mut clock = Clock::new("devA", None, Box::new(|| 1_000));

        let mut adapters: Vec<Box<dyn Adapter>> = vec![Box::new(CountingAdapter {
            prefix: "x:",
            store: store.clone(),
            extract_calls: calls.clone(),
        })];
        let first = pollster::block_on(sync_scope(
            "s",
            &mut state,
            transport.as_ref(),
            &mut adapters,
            &mut clock,
            "devA",
            &ScopeOptions::default(),
        ))
        .unwrap();
        assert!(first.mutated);
        assert_eq!(first.published, 1);

        // Idle cycle: 0 remote changes, 0 unapplied -> only pass 1 runs, mutated == false.
        calls.store(0, Ordering::SeqCst);
        let idle = pollster::block_on(sync_scope(
            "s",
            &mut state,
            transport.as_ref(),
            &mut adapters,
            &mut clock,
            "devA",
            &ScopeOptions::default(),
        ))
        .unwrap();
        assert!(!idle.mutated);
        assert_eq!(idle.published, 0);
        assert_eq!(idle.changed, 0);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn concurrent_edit_during_idle_pull_is_preserved_and_published_on_next_cycle() {
        let transport = MemTransport::new();
        let store = Arc::new(Mutex::new(IndexMap::from([("x:1".into(), json!("v1"))])));
        let calls = Arc::new(AtomicUsize::new(0));
        let mut state = ScopeState::default();
        let mut clock = Clock::new("devA", None, Box::new(|| 1_000));
        let mut adapters: Vec<Box<dyn Adapter>> = vec![Box::new(CountingAdapter {
            prefix: "x:",
            store: store.clone(),
            extract_calls: calls.clone(),
        })];

        pollster::block_on(sync_scope(
            "s",
            &mut state,
            transport.as_ref(),
            &mut adapters,
            &mut clock,
            "devA",
            &ScopeOptions::default(),
        ))
        .unwrap();

        // Simulate a local edit landing while pull() runs on an otherwise idle cycle.
        let store_edit = store.clone();
        *transport.on_read.lock().unwrap() = Some(Box::new(move || {
            store_edit
                .lock()
                .unwrap()
                .insert("x:mid-pull".into(), json!("kept"));
        }));
        pollster::block_on(sync_scope(
            "s",
            &mut state,
            transport.as_ref(),
            &mut adapters,
            &mut clock,
            "devA",
            &ScopeOptions::default(),
        ))
        .unwrap();
        assert_eq!(
            store.lock().unwrap().get("x:mid-pull"),
            Some(&json!("kept"))
        );

        // Next cycle publishes it cleanly.
        let next = pollster::block_on(sync_scope(
            "s",
            &mut state,
            transport.as_ref(),
            &mut adapters,
            &mut clock,
            "devA",
            &ScopeOptions::default(),
        ))
        .unwrap();
        assert!(next.mutated);
        assert_eq!(next.published, 1);
        assert_eq!(
            state.records.get("x:mid-pull").and_then(|r| r.v.as_ref()),
            Some(&json!("kept"))
        );
    }

    #[test]
    fn prefix_base_tokens_isolate_unrelated_adapter_mutations() {
        let mut state = ScopeState::default();
        let bm0 = state.base_token("bm:");
        let h0 = state.base_token("h:");
        state.base_insert("h:https://a.example/".into(), "{}".into());
        assert_eq!(state.base_token("bm:"), bm0);
        assert_ne!(state.base_token("h:"), h0);
    }

    #[test]
    fn failed_transport_mid_cycle_preserves_pending_journal_for_retry() {
        let transport = MemTransport::new();
        let store = Arc::new(Mutex::new(IndexMap::from([("x:retry".into(), json!(42))])));
        let calls = Arc::new(AtomicUsize::new(0));
        let mut state = ScopeState::default();
        let mut clock = Clock::new("devA", None, Box::new(|| 1_000));
        let mut adapters: Vec<Box<dyn Adapter>> = vec![Box::new(CountingAdapter {
            prefix: "x:",
            store: store.clone(),
            extract_calls: calls,
        })];

        *transport.fail_next_write.lock().unwrap() = true;
        let err = pollster::block_on(sync_scope(
            "s",
            &mut state,
            transport.as_ref(),
            &mut adapters,
            &mut clock,
            "devA",
            &ScopeOptions::default(),
        ));
        assert!(err.is_err());
        assert!(state.journal.as_ref().is_some_and(|j| !j.is_empty()));

        let retry = pollster::block_on(sync_scope(
            "s",
            &mut state,
            transport.as_ref(),
            &mut adapters,
            &mut clock,
            "devA",
            &ScopeOptions::default(),
        ))
        .unwrap();
        assert!(retry.mutated);
        assert!(state.journal.is_none());
        assert_eq!(state.files.len(), 1);
    }
}
