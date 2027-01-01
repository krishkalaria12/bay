//! History (store/history.ts). It's Chrome's (HistoryService): Chrome records every visit and keeps it. `history` is
//! the app's view of it, one entry per address, newest first, filled from the engine; nothing here is saved. Changes
//! go to the engine (`Effect`) and land in the view at once.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use super::model::is_incognito_space;
use super::spaces::engine_id_of;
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

/// The entries, and a number no other entries have had, so what's made from them can be kept until they change.
#[derive(Clone, Debug, Default)]
struct Entries {
    list: Vec<HistoryEntry>,
    /// 0 only while nothing was ever put in.
    revision: u64,
}

impl Entries {
    fn new(list: Vec<HistoryEntry>) -> Self {
        let mut entries = Self::default();
        *entries.edit() = list;
        entries
    }

    /// The only way to change them.
    fn edit(&mut self) -> &mut Vec<HistoryEntry> {
        static LAST: AtomicU64 = AtomicU64::new(0);
        self.revision = LAST.fetch_add(1, Ordering::Relaxed) + 1;
        &mut self.list
    }
}

/// One engine profile's history. Spaces sharing sign-ins share it.
#[derive(Clone, Debug, Default)]
pub(super) struct ProfileHistory {
    entries: Entries,
    /// The engine has reported it (until then it's empty, not "no history").
    ready: bool,
    /// Where a full view ends: an address last visited at or before this may only be missing from it.
    floor: Option<f64>,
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
    /// The engine profile whose history the space shows: None for a private space, or one that's gone.
    fn history_profile(&self, space_id: &str) -> Option<&str> {
        if is_incognito_space(space_id) {
            return None;
        }
        self.spaces.get(space_id).map(engine_id_of)
    }

    fn profile_history(&self, space_id: &str) -> Option<&ProfileHistory> {
        self.history.get(self.history_profile(space_id)?)
    }

    fn profile_history_mut(&mut self, space_id: &str) -> Option<&mut ProfileHistory> {
        let profile = self.history_profile(space_id)?.to_owned();
        Some(self.history.entry(profile).or_default())
    }

    /// The space's history, newest first. A private space has none.
    pub fn history_of(&self, space_id: &str) -> &[HistoryEntry] {
        self.profile_history(space_id)
            .map_or(&[], |h| h.entries.list.as_slice())
    }

    /// Which entries `history_of` gives: the same number means the same entries, and any change to them gives another.
    pub fn history_revision(&self, space_id: &str) -> u64 {
        self.profile_history(space_id)
            .map_or(0, |h| h.entries.revision)
    }

    /// Whether the engine has reported the space's history.
    pub fn history_is_ready(&self, space_id: &str) -> bool {
        self.profile_history(space_id).is_some_and(|h| h.ready)
    }

    /// Where the space's view ends, when it's full: older addresses may only be missing from it.
    pub fn history_floor_of(&self, space_id: &str) -> Option<f64> {
        self.profile_history(space_id)?.floor
    }

    /// Each engine profile's history, once, in space order.
    pub fn histories(&self) -> impl Iterator<Item = (&str, &[HistoryEntry])> {
        let mut seen = HashSet::new();
        self.space_engine_profiles()
            .filter(move |&p| seen.insert(p))
            .filter_map(|p| Some((p, self.history.get(p)?.entries.list.as_slice())))
    }

    /// Changes the view only (sync tells the engine itself). `edit` keeps it newest first.
    pub fn edit_history_view(&mut self, space_id: &str, edit: impl FnOnce(&mut Vec<HistoryEntry>)) {
        if let Some(history) = self.profile_history_mut(space_id) {
            edit(history.entries.edit());
        }
    }

    /// Histories handed to `hydrate_data` (tests), by engine profile: they count as read.
    pub(super) fn restore_histories(&mut self, saved: HashMap<String, Vec<HistoryEntry>>) {
        self.history = saved
            .into_iter()
            .map(|(profile, entries)| {
                let history = ProfileHistory {
                    entries: Entries::new(entries),
                    ready: true,
                    floor: None,
                };
                (profile, history)
            })
            .collect();
    }

    fn forget_archived(&mut self, space: &str, remove: impl Fn(&crate::model::ClosedTab) -> bool) {
        let Some(profile) = self.history_profile(space) else {
            return;
        };
        let spaces: HashSet<_> = self
            .spaces
            .keys()
            .filter(|id| self.engine_profile_ref(id) == profile)
            .cloned()
            .collect();
        // Undo carries its own snapshots. Retire just the edits that could
        // recreate forgotten entries, leaving unrelated sidebar edits intact.
        let mut forgotten = HashSet::new();
        let mut keep = |entry: &crate::model::ClosedTab| {
            if spaces.contains(&entry.tab.space_id) && remove(entry) {
                forgotten.insert(entry.id.clone());
                false
            } else {
                true
            }
        };
        self.cleaned_tabs.forget(&mut keep);
        self.closed_tabs.retain(keep);
        if !forgotten.is_empty() {
            for stack in self.sidebar_undo.values_mut() {
                stack.retain(|edit| {
                    !edit
                        .cleaned_ids
                        .iter()
                        .chain(&edit.closed_ids)
                        .any(|id| forgotten.contains(id))
                });
            }
        }
    }

    pub fn remove_history(&mut self, space_id: &str, urls: &[String]) {
        if urls.is_empty() {
            return;
        }
        if urls.len() > 8 {
            let set: HashSet<&str> = urls.iter().map(String::as_str).collect();
            self.forget_archived(space_id, |entry| set.contains(entry.tab.url.as_str()));
            let Some(history) = self.profile_history_mut(space_id) else {
                return;
            };
            history
                .entries
                .edit()
                .retain(|h| !set.contains(h.url.as_str()));
        } else {
            self.forget_archived(space_id, |entry| urls.contains(&entry.tab.url));
            let Some(history) = self.profile_history_mut(space_id) else {
                return;
            };
            history.entries.edit().retain(|h| !urls.contains(&h.url));
        }
        self.effects.push(Effect::DeleteHistoryUrls {
            profile: self.engine_profile(space_id),
            urls: urls.to_vec(),
        });
    }

    /// The view only, for every space sharing the profile: Clear Browsing Data deletes from the engine.
    pub fn clear_history(&mut self, space_id: &str, since: Option<f64>) {
        self.forget_archived(space_id, |entry| {
            since.is_none_or(|at| entry.closed_at.0 >= at)
        });
        let Some(history) = self.profile_history_mut(space_id) else {
            return;
        };
        let list = history.entries.edit();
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
        let Some(history) = self.profile_history_mut(space_id) else {
            return 0;
        };
        let rows: Vec<HistoryRow> = entries
            .iter()
            .filter(|e| {
                e.url.starts_with("http:")
                    || e.url.starts_with("https:")
                    || e.url.starts_with("file:")
            })
            .cloned()
            .collect();
        let list = history.entries.edit();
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

    /// Shows Chrome's history for the engine profile (a read): every space using it sees it.
    pub fn set_history_view(&mut self, engine: &str, mut list: Vec<HistoryEntry>) {
        // Read for a space deleted meanwhile, or a private window.
        if !self.space_engine_profiles().any(|p| p == engine) {
            return;
        }
        list.retain(|h| shown_in_history(&h.url));
        by_last_visit(&mut list);
        list.truncate(MAX_HISTORY);
        let floor = floor_of(&list);
        let history = ProfileHistory {
            entries: Entries::new(list),
            ready: true,
            floor,
        };
        self.history.insert(engine.to_owned(), history);
    }

    /// Applies Chrome's change to the profile's view. False when the view must be read again (a range was deleted).
    pub fn apply_history_change(&mut self, engine: &str, change: &HistoryChange) -> bool {
        if matches!(change, HistoryChange::Deleted { all: true, .. }) {
            return false;
        }
        let Some(history) = self.history.get_mut(engine) else {
            return true;
        };
        apply_change(history.entries.edit(), change);
        // Between reads it only rises.
        if let Some(floor) = floor_of(&history.entries.list) {
            history.floor = Some(history.floor.map_or(floor, |was| was.max(floor)));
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
