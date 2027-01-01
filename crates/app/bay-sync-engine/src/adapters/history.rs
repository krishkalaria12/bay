//! A space's history, the last 90 days (adapters.ts historyAdapter), one record an address. History is Chrome's: the
//! store has a view of it. Applying a record adds its visits to Chrome, so Chrome's copy then differs from the record
//! (its own visit count and title). A local edit is a visit the record doesn't have; anything else publishes the record
//! unchanged. Two devices settle on the union of their visits instead of trading versions.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, PoisonError};

use bay_core::sync::scope::{Adapter, BaseToken, Extraction, PublishPlan};
use bay_engine_api::calls::{HistoryAdd, HistoryDeleteUrls, VisitedPage};
use bay_state::JsNumber;
use bay_state::store::{HistoryEntry, MAX_HISTORY, MAX_VISIT_TIMES, shown_in_history};
use indexmap::{IndexMap, IndexSet};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::host::{Host, ask, on_store};

const PREFIX: &str = "h:";

/// The visits that sync.
pub const HISTORY_WINDOW_MS: i64 = 90 * 86_400_000;

/// Chrome stores visit times in microseconds and reports them in whole milliseconds: the same visit reads back within
/// this.
const SAME_VISIT_MS: f64 = 1.;

/// An address as the chain has it: its title, visit count and visit times.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Record {
    #[serde(default)]
    t: String,
    #[serde(default)]
    n: JsNumber,
    vt: Vec<JsNumber>,
}

impl Record {
    fn of(value: &Value) -> Option<Self> {
        Self::deserialize(value).ok()
    }

    fn last_visit(&self) -> f64 {
        self.vt.iter().fold(0., |last, time| last.max(time.0))
    }
}

fn has(times: &[JsNumber], time: f64) -> bool {
    times.iter().any(|t| (t.0 - time).abs() <= SAME_VISIT_MS)
}

/// Whether a record's last visit is out of the window: a snapshot drops it, on every device.
pub fn history_expired(key: &str, value: &Value, now: i64) -> bool {
    key.starts_with(PREFIX)
        && Record::of(value).is_some_and(|r| r.last_visit() < (now - HISTORY_WINDOW_MS) as f64)
}

/// The newest visit times, oldest first.
fn newest(mut times: Vec<JsNumber>) -> Vec<JsNumber> {
    times.sort_by(|a, b| a.0.total_cmp(&b.0));
    times.split_off(times.len().saturating_sub(MAX_VISIT_TIMES))
}

#[derive(Clone, Debug)]
struct HistoryFingerprint {
    len: usize,
    floor: Option<u64>,
    hash: u64,
    last_since: f64,
    min_active_visit: f64,
}

struct KnownHistory {
    vt: Vec<f64>,
    last_visit: f64,
    seen_gen: u64,
}

struct PendingHistorySync {
    fingerprint: HistoryFingerprint,
    upserts: Vec<(String, Vec<f64>, f64)>,
    removed_urls: Vec<String>,
}

/// Persistent cache across sync cycles for one space's history.
#[derive(Default)]
pub struct HistorySyncState {
    token: Option<BaseToken>,
    fingerprint: Option<HistoryFingerprint>,
    known_vt: HashMap<String, KnownHistory>,
    epoch: u64,
}

fn hash_history(entries: &[HistoryEntry]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    entries.len().hash(&mut h);
    for entry in entries {
        entry.url.hash(&mut h);
        entry.last_visit.0.to_bits().hash(&mut h);
        match &entry.visit_times {
            Some(times) if !times.is_empty() => {
                times.len().hash(&mut h);
                for t in times {
                    t.0.to_bits().hash(&mut h);
                }
            }
            _ => {
                0usize.hash(&mut h);
            }
        }
    }
    h.finish()
}

pub struct HistoryAdapter {
    host: Arc<dyn Host>,
    space: String,
    state: Arc<Mutex<HistorySyncState>>,
    pending: Option<PendingHistorySync>,
}

impl HistoryAdapter {
    pub fn new(host: Arc<dyn Host>, space: &str) -> Self {
        Self::with_state(
            host,
            space,
            Arc::new(Mutex::new(HistorySyncState::default())),
        )
    }

    pub fn with_state(
        host: Arc<dyn Host>,
        space: &str,
        state: Arc<Mutex<HistorySyncState>>,
    ) -> Self {
        Self {
            host,
            space: space.to_owned(),
            state,
            pending: None,
        }
    }

    fn since(&self) -> f64 {
        (self.host.now() - HISTORY_WINDOW_MS) as f64
    }

    /// The store's view, its floor, and the engine profile; None until Chrome has been read (it's empty before, which
    /// would read as every address deleted).
    fn view(&self) -> Option<(Vec<HistoryEntry>, Option<f64>, String)> {
        let space = self.space.clone();
        on_store(&self.host, move |b| {
            b.history_is_ready(&space).then(|| {
                (
                    b.history_of(&space).to_vec(),
                    b.history_floor_of(&space),
                    b.engine_profile(&space),
                )
            })
        })?
    }
}

impl Adapter for HistoryAdapter {
    fn prefix(&self) -> &str {
        PREFIX
    }

    fn plan_publish(&mut self, base: &IndexMap<String, String>, token: BaseToken) -> PublishPlan {
        {
            let mut cached = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if cached.token != Some(token) {
                cached.known_vt.clear();
                for (key, raw) in base {
                    let Some(url) = key.strip_prefix(PREFIX) else {
                        continue;
                    };
                    let entry = match serde_json::from_str::<Record>(raw) {
                        Ok(record) => {
                            let vt: Vec<f64> = record.vt.iter().map(|t| t.0).collect();
                            let last_visit = vt.iter().copied().fold(0.0, f64::max);
                            KnownHistory {
                                vt,
                                last_visit,
                                seen_gen: 0,
                            }
                        }
                        Err(_) => KnownHistory {
                            vt: Vec::new(),
                            last_visit: f64::INFINITY,
                            seen_gen: 0,
                        },
                    };
                    cached.known_vt.insert(url.to_owned(), entry);
                }
                cached.token = Some(token);
                cached.fingerprint = None;
            }
        }
        let since = self.since();
        let space = self.space.clone();
        let state = self.state.clone();
        let Some((plan, pending)) = on_store(&self.host, move |b| {
            if !b.history_is_ready(&space) {
                return (PublishPlan::Skip, None);
            }
            let entries = b.history_of(&space);
            let floor = b.history_floor_of(&space);
            let floor_bits = floor.map(f64::to_bits);
            let hash = hash_history(entries);
            let mut cached = state.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(fp) = &cached.fingerprint
                && fp.len == entries.len()
                && fp.floor == floor_bits
                && fp.hash == hash
                && since >= fp.last_since
                && since <= fp.min_active_visit
            {
                return (PublishPlan::Skip, None);
            }
            cached.epoch = cached.epoch.wrapping_add(1);
            if cached.epoch == 0 {
                cached.epoch = 1;
                for item in cached.known_vt.values_mut() {
                    item.seen_gen = 0;
                }
            }
            let cur_gen = cached.epoch;
            let mut upserts: IndexMap<String, Value> = IndexMap::new();
            let mut pending_upserts: Vec<(String, Vec<f64>, f64)> = Vec::new();
            let mut older: HashSet<String> = HashSet::new();
            let mut matched_known = 0usize;
            let mut min_active_visit = f64::INFINITY;
            for entry in entries {
                if !shown_in_history(&entry.url) {
                    continue;
                }
                if entry.last_visit.0 < since {
                    if cached.known_vt.contains_key(&entry.url) {
                        older.insert(entry.url.clone());
                    }
                    continue;
                }
                min_active_visit = min_active_visit.min(entry.last_visit.0);
                let fallback = [entry.last_visit];
                let local_vt: &[JsNumber] = match &entry.visit_times {
                    Some(times) if !times.is_empty() => times.as_slice(),
                    _ => &fallback,
                };
                if let Some(known) = cached.known_vt.get_mut(&entry.url) {
                    if known.seen_gen != cur_gen {
                        known.seen_gen = cur_gen;
                        matched_known += 1;
                    }
                    let unchanged = local_vt.iter().all(|time| {
                        known
                            .vt
                            .iter()
                            .any(|k| (*k - time.0).abs() <= SAME_VISIT_MS)
                    });
                    if unchanged {
                        continue;
                    }
                }
                let local = Record {
                    t: entry.title.clone(),
                    n: entry.visits,
                    vt: local_vt.to_vec(),
                };
                let vt_f64: Vec<f64> = local.vt.iter().map(|t| t.0).collect();
                let last_visit = vt_f64.iter().copied().fold(0.0, f64::max);
                upserts.insert(format!("{PREFIX}{}", entry.url), json!(local));
                pending_upserts.push((entry.url.clone(), vt_f64, last_visit));
            }
            let mut removals = Vec::new();
            let mut removed_urls = Vec::new();
            if matched_known < cached.known_vt.len() {
                for (url, known) in &cached.known_vt {
                    if known.seen_gen == cur_gen {
                        continue;
                    }
                    if older.contains(url) || !shown_in_history(url) {
                        continue;
                    }
                    if known.last_visit < since || floor.is_some_and(|f| known.last_visit <= f) {
                        continue;
                    }
                    removals.push(format!("{PREFIX}{url}"));
                    removed_urls.push(url.to_owned());
                }
            }
            let fingerprint = HistoryFingerprint {
                len: entries.len(),
                floor: floor_bits,
                hash,
                last_since: since,
                min_active_visit,
            };
            if upserts.is_empty() && removals.is_empty() {
                cached.fingerprint = Some(fingerprint);
                (PublishPlan::Skip, None)
            } else {
                (
                    PublishPlan::Delta { upserts, removals },
                    Some(PendingHistorySync {
                        fingerprint,
                        upserts: pending_upserts,
                        removed_urls,
                    }),
                )
            }
        }) else {
            return PublishPlan::Skip;
        };
        self.pending = pending;
        plan
    }

    fn on_base_synced(&mut self, token: BaseToken) {
        if let Some(pending) = self.pending.take() {
            let mut cached = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let cur_gen = cached.epoch;
            for (url, vt, last_visit) in pending.upserts {
                cached.known_vt.insert(
                    url,
                    KnownHistory {
                        vt,
                        last_visit,
                        seen_gen: cur_gen,
                    },
                );
            }
            for url in pending.removed_urls {
                cached.known_vt.remove(&url);
            }
            cached.token = Some(token);
            cached.fingerprint = Some(pending.fingerprint);
        }
    }

    fn extract(&mut self, base: &dyn Fn(&str) -> Option<Value>) -> Option<Extraction> {
        let (view, floor, _) = self.view()?;
        let since = self.since();
        let mut values = IndexMap::new();
        let mut older = HashSet::new();
        for entry in view {
            // An app page, bay://, isn't kept in Chrome's history.
            if !shown_in_history(&entry.url) {
                continue;
            }
            let key = format!("{PREFIX}{}", entry.url);
            if entry.last_visit.0 < since {
                older.insert(key);
                continue;
            }
            let times = entry.visit_times.filter(|times| !times.is_empty());
            let local = Record {
                t: entry.title,
                n: entry.visits,
                vt: times.unwrap_or_else(|| vec![entry.last_visit]),
            };
            let known = base(&key);
            let unchanged = known
                .as_ref()
                .and_then(Record::of)
                .is_some_and(|known| local.vt.iter().all(|time| has(&known.vt, time.0)));
            let value = known.filter(|_| unchanged).unwrap_or_else(|| json!(local));
            values.insert(key, value);
        }
        Some(Extraction {
            values,
            ignore: Some(Box::new(move |key, known| {
                if older.contains(key) || !shown_in_history(&key[PREFIX.len()..]) {
                    return true;
                }
                // Chrome expired it (as every device does), or the view no longer reaches it: not a deletion.
                known.and_then(Record::of).is_some_and(|known| {
                    let last = known.last_visit();
                    last < since || floor.is_some_and(|floor| last <= floor)
                })
            })),
        })
    }

    fn edited_at(&self, value: &Value) -> Option<i64> {
        Record::of(value).map(|record| record.last_visit() as i64)
    }

    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        changed: &IndexSet<String>,
        _base: &dyn Fn(&str) -> Option<Value>,
    ) -> bool {
        let mut wanted_upserts: HashSet<String> = HashSet::new();
        let mut wanted_removals: HashSet<String> = HashSet::new();
        for key in changed {
            let url = &key[PREFIX.len()..];
            if !shown_in_history(url) {
                continue;
            }
            if visible.contains_key(key) {
                wanted_upserts.insert(url.to_owned());
            } else {
                wanted_removals.insert(url.to_owned());
            }
        }
        let space = self.space.clone();
        let Some(Some((by_url, removal_last_visit, profile))) = on_store(&self.host, move |b| {
            b.history_is_ready(&space).then(|| {
                let mut by_url: HashMap<String, HistoryEntry> =
                    HashMap::with_capacity(wanted_upserts.len());
                let mut removal_last_visit: HashMap<String, f64> =
                    HashMap::with_capacity(wanted_removals.len());
                if !wanted_upserts.is_empty() || !wanted_removals.is_empty() {
                    for entry in b.history_of(&space) {
                        if wanted_upserts.contains(&entry.url) {
                            by_url.insert(entry.url.clone(), entry.clone());
                        } else if wanted_removals.contains(&entry.url) {
                            removal_last_visit.insert(entry.url.clone(), entry.last_visit.0);
                        }
                    }
                }
                (by_url, removal_last_visit, b.engine_profile(&space))
            })
        }) else {
            return false;
        };
        let since = self.since();
        let (mut add, mut remove) = (Vec::new(), Vec::new());
        let mut updates: IndexMap<String, Option<HistoryEntry>> = IndexMap::new();
        for key in changed {
            let url = &key[PREFIX.len()..];
            if !shown_in_history(url) {
                continue;
            }
            match visible.get(key) {
                Some(value) => {
                    let Some(record) = Record::of(value) else {
                        continue;
                    };
                    let old = by_url.get(url);
                    let have = old.and_then(|e| e.visit_times.clone()).unwrap_or_default();
                    let fresh: Vec<JsNumber> = record
                        .vt
                        .iter()
                        .filter(|time| time.0 >= since && !has(&have, time.0))
                        .copied()
                        .collect();
                    if !fresh.is_empty() {
                        add.push(VisitedPage {
                            url: url.to_owned(),
                            title: record.t.clone(),
                            visits: fresh.iter().map(|time| time.0).collect(),
                        });
                    }
                    let times = newest(have.into_iter().chain(fresh).collect());
                    let Some(last) = times.last().copied() else {
                        continue;
                    };
                    let title = Some(record.t)
                        .filter(|title| !title.is_empty())
                        .or_else(|| old.map(|e| e.title.clone()));
                    let entry = HistoryEntry {
                        url: url.to_owned(),
                        title: title.unwrap_or_default(),
                        favicon: None,
                        visits: JsNumber(record.n.0.max(old.map_or(0., |e| e.visits.0))),
                        last_visit: last,
                        visit_times: Some(times),
                    };
                    updates.insert(url.to_owned(), Some(entry));
                }
                None if removal_last_visit
                    .get(url)
                    .is_some_and(|&last_visit| last_visit >= since) =>
                {
                    remove.push(url.to_owned());
                    updates.insert(url.to_owned(), None);
                }
                None => {}
            }
        }
        if updates.is_empty() {
            return true;
        }
        if !add.is_empty() {
            let add = HistoryAdd {
                pages: add,
                tolerance_ms: Some(SAME_VISIT_MS),
            };
            if ask(&self.host, &profile, add).is_err() {
                return false;
            }
        }
        if !remove.is_empty() {
            let delete = HistoryDeleteUrls { urls: remove };
            if ask(&self.host, &profile, delete).is_err() {
                return false;
            }
        }
        let space = self.space.clone();
        on_store(&self.host, move |b| {
            // The view as it is now (Chrome's reports may have landed meanwhile), with the records merged in.
            b.edit_history_view(&space, |list| {
                *list = merge(std::mem::take(list), updates);
            });
        })
        .is_some()
    }
}

fn merge(
    mut list: Vec<HistoryEntry>,
    mut updates: IndexMap<String, Option<HistoryEntry>>,
) -> Vec<HistoryEntry> {
    if !updates.is_empty() {
        // Walk backwards so O(1) swap_remove never skips an unvisited entry, and any duplicate URL
        // keeps the last occurrence before sorting by last_visit.
        let mut i = list.len();
        while i > 0 {
            i -= 1;
            if let Some(slot) = updates.get_mut(&list[i].url) {
                match slot.take() {
                    Some(update) => {
                        let now = &mut list[i];
                        let mut times: Vec<JsNumber> = now
                            .visit_times
                            .iter()
                            .chain(&update.visit_times)
                            .flatten()
                            .copied()
                            .collect();
                        times.sort_by(|a, b| a.0.total_cmp(&b.0));
                        times.dedup();
                        let times = times.split_off(times.len().saturating_sub(MAX_VISIT_TIMES));
                        *now = HistoryEntry {
                            visits: JsNumber(now.visits.0.max(update.visits.0)),
                            last_visit: times.last().copied().unwrap_or(update.last_visit),
                            visit_times: Some(times),
                            ..update
                        };
                    }
                    None => {
                        list.swap_remove(i);
                    }
                }
            }
        }
        for (_, update) in updates {
            if let Some(update) = update {
                list.push(update);
            }
        }
    }
    list.sort_by(|a, b| b.last_visit.0.total_cmp(&a.last_visit.0));
    list.truncate(MAX_HISTORY);
    list
}
