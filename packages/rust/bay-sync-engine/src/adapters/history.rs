//! A space's history, the last 90 days (adapters.ts historyAdapter), one record an address. History is Chrome's: the
//! store has a view of it. Applying a record adds its visits to Chrome, so Chrome's copy then differs from the record
//! (its own visit count and title). A local edit is a visit the record doesn't have; anything else publishes the record
//! unchanged. Two devices settle on the union of their visits instead of trading versions.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bay_core::sync::scope::{Adapter, Extraction};
use bay_state::JsNumber;
use bay_state::store::{HistoryEntry, MAX_HISTORY, MAX_VISIT_TIMES, shown_in_history};
use indexmap::{IndexMap, IndexSet};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::number;
use crate::host::{Host, on_store};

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
        serde_json::from_value(value.clone()).ok()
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

pub struct HistoryAdapter {
    host: Arc<dyn Host>,
    space: String,
}

impl HistoryAdapter {
    pub fn new(host: Arc<dyn Host>, space: &str) -> Self {
        Self {
            host,
            space: space.to_owned(),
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
            b.history_ready.contains(&space).then(|| {
                (
                    b.history.get(&space).cloned().unwrap_or_default(),
                    b.history_floor.get(&space).copied(),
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
        let Some((view, _, profile)) = self.view() else {
            return false;
        };
        let since = self.since();
        let by_url: HashMap<&str, &HistoryEntry> =
            view.iter().map(|e| (e.url.as_str(), e)).collect();
        let (mut add, mut remove) = (Vec::new(), Vec::new());
        let mut updates: IndexMap<String, Option<HistoryEntry>> = IndexMap::new();
        for key in changed {
            let url = &key[PREFIX.len()..];
            if !shown_in_history(url) {
                continue;
            }
            let old = by_url.get(url);
            match visible.get(key) {
                Some(value) => {
                    let Some(record) = Record::of(value) else {
                        continue;
                    };
                    let have = old.and_then(|e| e.visit_times.clone()).unwrap_or_default();
                    let fresh: Vec<JsNumber> = record
                        .vt
                        .iter()
                        .filter(|time| time.0 >= since && !has(&have, time.0))
                        .copied()
                        .collect();
                    if !fresh.is_empty() {
                        add.push(json!({ "u": url, "t": record.t, "v": fresh }));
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
                None if old.is_some_and(|e| e.last_visit.0 >= since) => {
                    remove.push(url.to_owned());
                    updates.insert(url.to_owned(), None);
                }
                None => {}
            }
        }
        if updates.is_empty() {
            return true;
        }
        let asks = [
            (
                "nn_history_add",
                add.is_empty(),
                json!({ "pages": add, "toleranceMs": number(SAME_VISIT_MS) }),
            ),
            (
                "nn_history_delete_urls",
                remove.is_empty(),
                json!({ "urls": remove }),
            ),
        ];
        for (name, _, args) in asks.into_iter().filter(|(_, nothing, _)| !nothing) {
            if self
                .host
                .engine(name, &profile, args)
                .get("error")
                .is_some()
            {
                return false;
            }
        }
        let space = self.space.clone();
        on_store(&self.host, move |b| {
            // The view as it is now (Chrome's reports may have landed meanwhile), with the records merged in.
            let list = b.history.remove(&space).unwrap_or_default();
            b.history.insert(space, merge(list, updates));
        })
        .is_some()
    }
}

fn merge(
    list: Vec<HistoryEntry>,
    updates: IndexMap<String, Option<HistoryEntry>>,
) -> Vec<HistoryEntry> {
    let mut current: IndexMap<String, HistoryEntry> =
        list.into_iter().map(|e| (e.url.clone(), e)).collect();
    for (url, update) in updates {
        let Some(update) = update else {
            current.shift_remove(&url);
            continue;
        };
        let merged = match current.get(&url) {
            None => update,
            Some(now) => {
                let mut times: Vec<JsNumber> = now
                    .visit_times
                    .iter()
                    .chain(&update.visit_times)
                    .flatten()
                    .copied()
                    .collect();
                times.sort_by(|a, b| a.0.total_cmp(&b.0));
                times.dedup();
                let times = newest(times);
                HistoryEntry {
                    visits: JsNumber(now.visits.0.max(update.visits.0)),
                    last_visit: times.last().copied().unwrap_or(update.last_visit),
                    visit_times: Some(times),
                    ..update
                }
            }
        };
        current.insert(url, merged);
    }
    let mut list: Vec<HistoryEntry> = current.into_values().collect();
    list.sort_by(|a, b| b.last_visit.0.total_cmp(&a.last_visit.0));
    list.truncate(MAX_HISTORY);
    list
}
