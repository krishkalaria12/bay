//! History (store/history.ts). It's Chrome's (HistoryService): Chrome records every visit and keeps it. `history` is
//! the app's view of it, one entry per address, newest first, filled from the engine; nothing here is saved. Changes
//! go to the engine (`Effect`) and land in the view at once.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::model::is_incognito_space;
use super::{Browser, Effect};
use crate::number::JsNumber;

pub const MAX_HISTORY: usize = 5000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub url: String,
    pub title: String,
    pub favicon: Option<String>,
    pub visits: JsNumber,
    pub last_visit: JsNumber,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visit_times: Option<Vec<JsNumber>>,
}

/// A visit to import: an entry without its icon.
#[derive(Clone, Debug, PartialEq)]
pub struct HistoryRow {
    pub url: String,
    pub title: String,
    pub visits: f64,
    pub last_visit: f64,
}

/// The entry without its visits since `since`; None when it has none left.
pub fn without_visits_since(entry: &HistoryEntry, since: f64) -> Option<HistoryEntry> {
    if entry.last_visit.0 < since {
        return Some(entry.clone());
    }
    let times: Vec<JsNumber> = match &entry.visit_times {
        Some(times) if !times.is_empty() => times.clone(),
        _ => vec![entry.last_visit],
    };
    let kept: Vec<JsNumber> = times.iter().copied().filter(|t| t.0 < since).collect();
    let last = *kept.last()?;
    Some(HistoryEntry {
        visits: JsNumber(entry.visits.0 - (times.len() - kept.len()) as f64),
        last_visit: last,
        visit_times: Some(kept),
        ..entry.clone()
    })
}

/// The last visit of a full view's oldest address: visits at or before it may be missing from the view.
fn floor_of(list: &[HistoryEntry]) -> Option<f64> {
    list.last()
        .filter(|_| list.len() >= MAX_HISTORY)
        .map(|h| h.last_visit.0)
}

fn by_last_visit(list: &mut [HistoryEntry]) {
    list.sort_by(|a, b| b.last_visit.0.total_cmp(&a.last_visit.0));
}

impl Browser {
    pub fn remove_history(&mut self, space_id: &str, urls: &[String]) {
        if urls.is_empty() || is_incognito_space(space_id) {
            return;
        }
        self.history
            .entry(space_id.to_owned())
            .or_default()
            .retain(|h| !urls.contains(&h.url));
        self.effects.push(Effect::DeleteHistoryUrls {
            profile: self.engine_profile(space_id),
            urls: urls.to_vec(),
        });
    }

    /// The view only: Clear Browsing Data deletes from the engine.
    pub fn clear_history(&mut self, space_id: &str, since: Option<f64>) {
        let list = self.history.entry(space_id.to_owned()).or_default();
        let Some(since) = since else {
            list.clear();
            return;
        };
        let mut kept: Vec<HistoryEntry> = list
            .iter()
            .filter_map(|h| without_visits_since(h, since))
            .collect();
        by_last_visit(&mut kept);
        *list = kept;
    }

    /// Adds the addresses the view doesn't have (web and file pages only); how many it added.
    pub fn import_history(&mut self, space_id: &str, entries: &[HistoryRow]) -> usize {
        if is_incognito_space(space_id) {
            return 0;
        }
        let rows: Vec<HistoryRow> = entries
            .iter()
            .filter(|e| {
                e.url.starts_with("http:")
                    || e.url.starts_with("https:")
                    || e.url.starts_with("file:")
            })
            .cloned()
            .collect();
        let list = self.history.entry(space_id.to_owned()).or_default();
        let mut known: HashSet<String> = list.iter().map(|h| h.url.clone()).collect();
        let mut added = 0;
        for e in &rows {
            if !known.insert(e.url.clone()) {
                continue;
            }
            added += 1;
            list.push(HistoryEntry {
                url: e.url.clone(),
                title: e.title.clone(),
                favicon: None,
                visits: JsNumber(e.visits.max(1.0)),
                last_visit: JsNumber(e.last_visit),
                visit_times: Some(vec![JsNumber(e.last_visit)]),
            });
        }
        by_last_visit(list);
        list.truncate(MAX_HISTORY);
        self.effects.push(Effect::ImportHistory {
            profile: self.engine_profile(space_id),
            rows,
        });
        added
    }
}

/// Visit times kept per address (lib/historyService.ts MAX_VISIT_TIMES).
pub const MAX_VISIT_TIMES: usize = 50;

/// The pages History, the command bar and sync show: Chrome also keeps extension pages, which the app never lists.
pub fn shown_in_history(url: &str) -> bool {
    let b = url.as_bytes();
    (b.len() >= 5
        && (b[..5].eq_ignore_ascii_case(b"http:") || b[..5].eq_ignore_ascii_case(b"file:")))
        || (b.len() >= 6 && b[..6].eq_ignore_ascii_case(b"https:"))
}

/// A change Chrome reports to a profile's history (lib/historyService.ts HistoryChange).
#[derive(Clone, Debug, PartialEq)]
pub enum HistoryChange {
    Visit {
        url: String,
        title: String,
        visits: f64,
        at: f64,
    },
    /// (url, title, visits) of addresses whose title or count changed.
    Modified(Vec<(String, String, f64)>),
    /// Whole addresses went; `all`: a time range went, so the view is read again.
    Deleted { all: bool, urls: Vec<String> },
}

impl Browser {
    /// The engine profiles spaces use (private ones have none).
    pub fn engine_profiles(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        self.space_engine_profiles()
            .filter(|&p| seen.insert(p))
            .map(str::to_owned)
            .collect()
    }

    /// Public spaces in display order, including any missing from the order.
    /// Callers tracking profiles in a set can skip allocating a second set here.
    pub fn space_engine_profiles(&self) -> impl Iterator<Item = &str> {
        self.space_order
            .iter()
            .chain(self.spaces.keys())
            .filter(|id| !is_incognito_space(id))
            .map(|id| self.engine_profile_ref(id))
    }

    fn spaces_using(&self, engine: &str) -> Vec<String> {
        self.spaces
            .keys()
            .filter(|id| !is_incognito_space(id) && self.engine_profile_ref(id) == engine)
            .cloned()
            .collect()
    }

    /// Shows Chrome's history for the engine profile (a read): every space using it sees it.
    pub fn set_history_view(&mut self, engine: &str, mut list: Vec<HistoryEntry>) {
        list.retain(|h| shown_in_history(&h.url));
        by_last_visit(&mut list);
        list.truncate(MAX_HISTORY);
        let floor = floor_of(&list);
        for id in self.spaces_using(engine) {
            match floor {
                Some(floor) => self.history_floor.insert(id.clone(), floor),
                None => self.history_floor.remove(&id),
            };
            self.history.insert(id.clone(), list.clone());
            self.history_ready.insert(id);
        }
    }

    /// Applies Chrome's change to the profile's view. False when the view must be read again (a range was deleted).
    pub fn apply_history_change(&mut self, engine: &str, change: &HistoryChange) -> bool {
        if matches!(change, HistoryChange::Deleted { all: true, .. }) {
            return false;
        }
        let ids = self.spaces_using(engine);
        let Some(owner_idx) = ids.iter().position(|id| self.history.contains_key(id)) else {
            return true;
        };
        let mut list = self.history.remove(&ids[owner_idx]).unwrap_or_default();
        apply_change(&mut list, change);
        let floor = floor_of(&list);
        let last = ids.len().saturating_sub(1);
        for (i, id) in ids.into_iter().enumerate() {
            // Between reads it only rises.
            if let Some(floor) = floor {
                let was = self.history_floor.entry(id.clone()).or_insert(floor);
                *was = was.max(floor);
            }
            if i == last {
                self.history.insert(id, list);
                break;
            }
            self.history.insert(id, list.clone());
        }
        true
    }
}

fn apply_change(list: &mut Vec<HistoryEntry>, change: &HistoryChange) {
    match change {
        HistoryChange::Visit {
            url,
            title,
            visits,
            at,
        } => {
            if !shown_in_history(url) {
                return;
            }
            let existing_idx = list.iter().position(|h| h.url == *url);
            if let Some(idx) = existing_idx
                && list[idx]
                    .visit_times
                    .as_ref()
                    .is_some_and(|t| t.iter().any(|v| v.0 == *at))
            {
                return;
            }
            let mut times: Vec<f64> = existing_idx
                .and_then(|i| list[i].visit_times.as_ref())
                .map(|t| t.iter().map(|v| v.0).collect())
                .unwrap_or_default();
            times.push(*at);
            times.sort_by(f64::total_cmp);
            let start = times.len().saturating_sub(MAX_VISIT_TIMES);
            let newest = *times.last().unwrap_or(at);
            let visit_times: Vec<JsNumber> = times[start..].iter().copied().map(JsNumber).collect();
            if let Some(old_idx) = existing_idx {
                let entry = &mut list[old_idx];
                if !title.is_empty() {
                    entry.title.clone_from(title);
                }
                entry.favicon = None;
                entry.visits = JsNumber(visits.max(1.));
                entry.last_visit = JsNumber(newest);
                entry.visit_times = Some(visit_times);
                // Reposition in-place: `list` is descending by `last_visit` except for `old_idx`.
                // Fast-path: newest visit moves straight to index 0 (the 99% case).
                if old_idx > 0 && list[0].last_visit.0 <= newest {
                    list[0..=old_idx].rotate_right(1);
                } else {
                    let new_idx = list
                        .iter()
                        .enumerate()
                        .position(|(i, h)| i != old_idx && h.last_visit.0 <= newest)
                        .unwrap_or(list.len());
                    if new_idx < old_idx {
                        list[new_idx..=old_idx].rotate_right(1);
                    } else if new_idx > old_idx + 1 {
                        let target = (new_idx - 1).min(list.len() - 1);
                        list[old_idx..=target].rotate_left(1);
                    }
                }
            } else {
                let entry = HistoryEntry {
                    url: url.clone(),
                    title: title.clone(),
                    favicon: None,
                    visits: JsNumber(visits.max(1.)),
                    last_visit: JsNumber(newest),
                    visit_times: Some(visit_times),
                };
                let at_idx = list.partition_point(|h| h.last_visit.0 > newest);
                list.insert(at_idx, entry);
                list.truncate(MAX_HISTORY);
            }
        }
        HistoryChange::Modified(rows) => {
            if rows.len() > 8 {
                let by_url: std::collections::HashMap<&str, (&str, f64)> = rows
                    .iter()
                    .map(|(url, title, visits)| (url.as_str(), (title.as_str(), *visits)))
                    .collect();
                for h in list.iter_mut() {
                    if let Some(&(title, visits)) = by_url.get(h.url.as_str()) {
                        if !title.is_empty() {
                            h.title.clear();
                            h.title.push_str(title);
                        }
                        h.visits = JsNumber(visits);
                    }
                }
            } else {
                for h in list.iter_mut() {
                    if let Some((_, title, visits)) = rows.iter().find(|(url, _, _)| *url == h.url)
                    {
                        if !title.is_empty() {
                            h.title.clone_from(title);
                        }
                        h.visits = JsNumber(*visits);
                    }
                }
            }
        }
        HistoryChange::Deleted { urls, .. } => {
            if urls.len() > 8 {
                let set: std::collections::HashSet<&str> =
                    urls.iter().map(String::as_str).collect();
                list.retain(|h| !set.contains(h.url.as_str()));
            } else {
                list.retain(|h| !urls.contains(&h.url));
            }
        }
    }
}
