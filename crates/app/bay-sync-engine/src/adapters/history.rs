//! A space's history, the last 90 days (adapters.ts historyAdapter), one record an address.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bay_core::sync::scope::{Adapter, Extraction};
use bay_state::JsNumber;
use bay_state::store::{HistoryEntry, MAX_HISTORY, MAX_VISIT_TIMES, shown_in_history};
use indexmap::{IndexMap, IndexSet};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::from_val;
use crate::host::{Host, on_store};

const PREFIX: &str = "h:";
pub const HISTORY_WINDOW_MS: i64 = 90 * 86_400_000;
const SAME_VISIT_MS: f64 = 1.;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Record {
    #[serde(default)]
    t: String,
    #[serde(default)]
    n: JsNumber,
    vt: Vec<JsNumber>,
}

impl Record {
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
        && from_val::<Record>(value)
            .is_some_and(|r| r.last_visit() < (now - HISTORY_WINDOW_MS) as f64)
}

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
        let (mut values, mut older) = (IndexMap::new(), HashSet::new());
        for entry in view {
            if !shown_in_history(&entry.url) {
                continue;
            }
            let key = format!("{PREFIX}{}", entry.url);
            if entry.last_visit.0 < since {
                older.insert(key);
                continue;
            }
            let local = Record {
                t: entry.title,
                n: entry.visits,
                vt: entry
                    .visit_times
                    .filter(|v| !v.is_empty())
                    .unwrap_or_else(|| vec![entry.last_visit]),
            };
            let known = base(&key);
            let unchanged = known
                .as_ref()
                .and_then(from_val::<Record>)
                .is_some_and(|k| local.vt.iter().all(|t| has(&k.vt, t.0)));
            values.insert(
                key,
                known.filter(|_| unchanged).unwrap_or_else(|| json!(local)),
            );
        }
        Some(Extraction {
            values,
            ignore: Some(Box::new(move |key, known| {
                older.contains(key)
                    || !shown_in_history(&key[PREFIX.len()..])
                    || known.and_then(from_val::<Record>).is_some_and(|k| {
                        let last = k.last_visit();
                        last < since || floor.is_some_and(|f| last <= f)
                    })
            })),
        })
    }

    fn edited_at(&self, value: &Value) -> Option<i64> {
        from_val::<Record>(value).map(|r| r.last_visit() as i64)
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
                    let Some(rec) = from_val::<Record>(value) else {
                        continue;
                    };
                    let have = old.and_then(|e| e.visit_times.clone()).unwrap_or_default();
                    let fresh: Vec<JsNumber> = rec
                        .vt
                        .iter()
                        .filter(|t| t.0 >= since && !has(&have, t.0))
                        .copied()
                        .collect();
                    if !fresh.is_empty() {
                        add.push(json!({ "u": url, "t": rec.t, "v": fresh }));
                    }
                    let times = newest(have.into_iter().chain(fresh).collect());
                    let Some(last) = times.last().copied() else {
                        continue;
                    };
                    let title = Some(rec.t)
                        .filter(|t| !t.is_empty())
                        .or_else(|| old.map(|e| e.title.clone()))
                        .unwrap_or_default();
                    updates.insert(
                        url.to_owned(),
                        Some(HistoryEntry {
                            url: url.to_owned(),
                            title,
                            favicon: None,
                            visits: JsNumber(rec.n.0.max(old.map_or(0., |e| e.visits.0))),
                            last_visit: last,
                            visit_times: Some(times),
                        }),
                    );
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
        for (name, empty, args) in [
            (
                "nn_history_add",
                add.is_empty(),
                json!({ "pages": add, "toleranceMs": JsNumber(SAME_VISIT_MS) }),
            ),
            (
                "nn_history_delete_urls",
                remove.is_empty(),
                json!({ "urls": remove }),
            ),
        ] {
            if !empty
                && self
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
                let mut times: Vec<_> = now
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
    let mut list: Vec<_> = current.into_values().collect();
    list.sort_by(|a, b| b.last_visit.0.total_cmp(&a.last_visit.0));
    list.truncate(MAX_HISTORY);
    list
}
