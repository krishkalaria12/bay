//! Keeping tabs in order (store/tabTidying.ts): cleaning up unused and duplicate tabs, Tidy Tabs, muting, pinned
//! pages' addresses, the selection, and moving, duplicating and bookmarking groups.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::groups::{GroupOptions, order_sections, place_block, sync_group_order};
use super::model::{TabList, is_incognito_space, snapshot_tab};
use super::names::host_of;
use super::tabs::same_page;
use super::{Browser, NewTab};
use crate::model::{CleanupBatch, CleanupSource, ClosedTab, GroupRef, Tab, TabSnapshot};
use crate::number::JsNumber;

/// How long tabs stay unused before the clean-up puts them away, unless the settings or the space say otherwise.
pub const CLEAN_UP_AFTER_MS: f64 = 12.0 * 60.0 * 60.0 * 1000.0;
pub const MAX_CLEANED: usize = 100;
/// The tabs ⌃Tab switches between: Arc's five most recent.
pub const RECENT_TABS: usize = 5;

/// The groups Tidy makes and the groups it adds to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabTidyPlan {
    pub new_groups: Vec<(Option<String>, Vec<String>)>,
    pub joins: Vec<(String, Vec<String>)>,
}

/// Where `move_group` puts a group.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GroupPlacement {
    pub pinned: bool,
    pub before_id: Option<String>,
}

/// A pinned page away from the address it was pinned at.
pub fn away_from_pin(t: &Tab) -> bool {
    t.pinned_page()
        && t.pinned_url
            .as_ref()
            .is_some_and(|p| !t.url.is_empty() && !same_page(&t.url, p))
}

fn is_tidy_url(url: &str) -> bool {
    let b = url.as_bytes();
    (b.len() >= 5
        && (b[..5].eq_ignore_ascii_case(b"http:") || b[..5].eq_ignore_ascii_case(b"file:")))
        || (b.len() >= 6 && b[..6].eq_ignore_ascii_case(b"https:"))
}

impl Browser {
    /// The space asked for, else the one the window shows.
    fn space_or_shown(&self, window_id: &str, space_id: Option<&str>) -> String {
        match space_id {
            Some(space) => space.to_owned(),
            None => self
                .windows
                .get(window_id)
                .map_or_else(String::new, |w| w.space_id.clone()),
        }
    }

    /// How long a space's tabs stay unused before they're cleaned up automatically, in hours: never if None.
    pub fn clean_up_hours(&self, space_id: &str) -> Option<f64> {
        use super::CleanupPolicy;
        match self.spaces.get(space_id).map(|s| s.cleanup_policy()) {
            Some(CleanupPolicy::AfterHours(hours)) => Some(hours.get()),
            Some(CleanupPolicy::Never) => None,
            Some(CleanupPolicy::Inherit) | None => self
                .settings
                .value("cleanUpInactiveTabsAfterHours")
                .and_then(Value::as_f64),
        }
    }

    /// Whether the site is muted for the tab: a private window's own choice, else the settings'.
    pub fn is_site_muted(&self, tab: &Tab, host: &str) -> bool {
        let own = is_incognito_space(&tab.space_id)
            .then(|| {
                self.private_site_mutes
                    .get(&tab.window_id)
                    .and_then(|m| m.get(host))
                    .copied()
            })
            .flatten();
        own.unwrap_or_else(|| self.settings.site_muted(host))
    }

    /// The window's cleaned-up tabs: a private window's own, else the app's.
    pub fn cleaned_tabs_for(&self, window_id: &str) -> &[ClosedTab] {
        if self.windows.get(window_id).is_some_and(|w| w.incognito) {
            self.private_cleaned_tabs
                .get(window_id)
                .map_or(&[], Vec::as_slice)
        } else {
            &self.cleaned_tabs
        }
    }

    pub fn set_selection(&mut self, window_id: &str, ids: &[String]) {
        let view: HashSet<String> = self.visible_tab_ids(window_id, None).into_iter().collect();
        let mut next: Vec<String> = Vec::new();
        for id in ids {
            if view.contains(id) && !next.contains(id) {
                next.push(id.clone());
            }
        }
        self.selection.insert(window_id.to_owned(), next);
    }

    /// Full-address matches are suggestions for explicit review only. Never use
    /// identity alone as permission to archive an open page.
    pub fn duplicate_groups(&self, window: &str, space: &str) -> Vec<Vec<String>> {
        let mut groups = indexmap::IndexMap::<String, Vec<String>>::new();
        for id in self.view_tab_ids(window, Some(space)) {
            if let Some(key) = bay_core::sync::tab_search::tab_identity(&self.tabs[&id].url) {
                groups.entry(key).or_default().push(id);
            }
        }
        groups.into_values().filter(|ids| ids.len() > 1).collect()
    }

    /// The same ordered candidate list drives counts, previews, probes and commit.
    pub fn clean_up_candidates(
        &self,
        window_id: &str,
        inactive_for_ms: f64,
        now: f64,
        space_id: Option<&str>,
    ) -> Vec<String> {
        let mut out = Vec::new();
        self.visit_clean_up_iter(window_id, inactive_for_ms, now, space_id, &mut |id| {
            out.push(id.to_owned());
            false
        });
        out
    }

    /// Whether the clean-up would put a tab away.
    pub fn has_clean_up_candidates(
        &self,
        window_id: &str,
        inactive_for_ms: f64,
        now: f64,
        space_id: Option<&str>,
    ) -> bool {
        self.visit_clean_up_iter(window_id, inactive_for_ms, now, space_id, &mut |_| true)
    }

    /// Whether Clear would put a tab away: the window's space has a tab besides the protected ones.
    pub fn has_clearable_tabs(&self, window_id: &str, space_id: Option<&str>) -> bool {
        self.has_clean_up_candidates(window_id, 0.0, self.now(), space_id)
    }

    fn space_and_list_key<'a>(
        &'a self,
        window_id: &str,
        space_id: Option<&'a str>,
    ) -> Option<(&'a str, &'a str)> {
        let w = self.windows.get(window_id)?;
        if w.is_small() {
            Some((&w.space_id, &w.id))
        } else {
            let space = space_id.unwrap_or(&w.space_id);
            Some((space, space))
        }
    }

    fn grouped_and_split_tabs(&self) -> (HashSet<&str>, HashSet<&str>) {
        let grouped = self
            .groups
            .values()
            .flat_map(|g| g.tab_ids.iter().map(String::as_str))
            .collect();
        let in_splits = self
            .splits
            .values()
            .flat_map(|s| s.tab_ids.iter().map(String::as_str))
            .collect();
        (grouped, in_splits)
    }

    fn visit_clean_up_iter(
        &self,
        window_id: &str,
        inactive_for_ms: f64,
        now: f64,
        space_id: Option<&str>,
        visit: &mut dyn FnMut(&str) -> bool,
    ) -> bool {
        let Some((space, key)) = self.space_and_list_key(window_id, space_id) else {
            return false;
        };
        let ids = self.list_ids(key);
        if ids.is_empty() {
            return false;
        }
        self.visit_clean_up_slice(
            ids.iter()
                .map(String::as_str)
                .filter(|id| self.tabs.get(*id).is_some_and(|t| t.space_id == space)),
            window_id,
            inactive_for_ms,
            now,
            space_id,
            visit,
        )
    }

    // `visit` returning true stops the scan.
    fn visit_clean_up_slice<'a>(
        &'a self,
        view: impl Iterator<Item = &'a str>,
        window_id: &str,
        inactive_for_ms: f64,
        now: f64,
        space_id: Option<&str>,
        visit: &mut dyn FnMut(&str) -> bool,
    ) -> bool {
        // The tab any window shows for the space stays.
        let space = self.space_or_shown(window_id, space_id);
        let shown: HashSet<String> = self
            .windows
            .keys()
            .filter_map(|w| self.active_tab_id(w, Some(&space)))
            .collect();
        let selected: HashSet<_> = self.selection.values().flatten().collect();
        let (grouped, in_splits) = self.grouped_and_split_tabs();
        let keep = |t: &Tab| {
            shown.contains(&t.id)
                || selected.contains(&t.id)
                || t.peek_of.is_some()
                || self.peeks.contains_key(&t.id)
                || t.pinned_page()
                || t.kept == Some(true)
                || self.live.get(&t.id).is_some_and(|l| l.playing_audio)
        };
        for id in view {
            let t = &self.tabs[id];
            if keep(t) || grouped.contains(id) || in_splits.contains(id) {
                continue;
            }
            if now - t.last_active_at.0 >= inactive_for_ms && visit(id) {
                return true;
            }
        }
        false
    }

    /// As Arc's ⌃Tab: the most recent tabs of every space the window can show (not one another window shows now).
    pub fn recent_tab_ids(&self, window_id: &str) -> Vec<String> {
        let Some(w) = self.windows.get(window_id) else {
            return Vec::new();
        };
        let spaces = if w.incognito || w.is_small() {
            vec![w.space_id.clone()]
        } else {
            self.space_order.clone()
        };
        let mut tabs: Vec<String> = spaces
            .iter()
            .flat_map(|space| self.view_tab_ids(window_id, Some(space)))
            .filter(|id| !self.shown_elsewhere(id, window_id))
            .collect();
        tabs.sort_by(|a, b| {
            self.tabs[b]
                .last_active_at
                .0
                .total_cmp(&self.tabs[a].last_active_at.0)
        });
        tabs.truncate(RECENT_TABS);
        tabs
    }

    /// Back to the address the pinned page was pinned at.
    pub fn return_to_pinned_url(&mut self, tab_id: &str) {
        let Some(home) = self
            .tabs
            .get(tab_id)
            .and_then(|t| t.pinned_url.clone().filter(|p| !same_page(&t.url, p)))
        else {
            return;
        };
        self.navigate(tab_id, &home, true);
    }

    /// The pinned page's address becomes `url` (it goes there) or the page it's on.
    pub fn set_pinned_url(&mut self, tab_id: &str, url: Option<&str>) {
        let Some(t) = self.tabs.get(tab_id) else {
            return;
        };
        let next = url.map_or_else(|| t.url.clone(), str::to_owned);
        if !t.pinned_page() || next.is_empty() {
            return;
        }
        let elsewhere = url.is_some_and(|u| !same_page(&t.url, u));
        if let Some(t) = self.tabs.get_mut(tab_id) {
            t.pinned_url = Some(next.clone());
        }
        if elsewhere {
            self.navigate(tab_id, &next, true);
        }
    }

    pub fn set_muted(&mut self, ids: &[String], muted: bool) {
        for id in ids {
            if let Some(t) = self.tabs.get_mut(id) {
                t.muted = muted;
            }
        }
    }

    /// Mutes the tab's site: every tab of it in the space, and the site from now on (a private window's own choice).
    pub fn set_site_muted(&mut self, tab_id: &str, muted: bool) {
        let Some(tab) = self.tabs.get(tab_id).cloned() else {
            return;
        };
        let host = host_of(&tab.url);
        if host.is_empty() {
            return self.set_muted(&[tab_id.to_owned()], muted);
        }
        let same: Vec<String> = self
            .tabs
            .values()
            .filter(|t| t.space_id == tab.space_id && host_of(&t.url) == host)
            .map(|t| t.id.clone())
            .collect();
        self.set_muted(&same, muted);
        if is_incognito_space(&tab.space_id) {
            self.private_site_mutes
                .entry(tab.window_id.clone())
                .or_default()
                .insert(host, muted);
            return;
        }
        let mut sites: Vec<String> = self
            .settings
            .value("mutedSites")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|s| s.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        sites.retain(|s| *s != host);
        if muted {
            sites.push(host);
        }
        self.settings.set("mutedSites", sites);
    }

    /// Moves the group: pinned or not, before another row (`before_id`), else to the end of its section.
    pub fn move_group(&mut self, group_id: &str, p: GroupPlacement) {
        let Some(g) = self.groups.get(group_id).cloned() else {
            return;
        };
        let Some(w) = g.tab_ids.first().and_then(|f| self.list_of_tab(f)) else {
            return;
        };
        if p.before_id.as_ref().is_some_and(|b| g.tab_ids.contains(b)) {
            return;
        }
        if let Some(group) = self.groups.get_mut(group_id) {
            group.pinned = p.pinned;
        }
        let mut rest: Vec<String> = w
            .tab_ids
            .iter()
            .filter(|id| !g.tab_ids.contains(id))
            .cloned()
            .collect();
        let at = if let Some(before) = p.before_id.as_ref().filter(|b| rest.contains(b)) {
            let anchor = self
                .group_of(before)
                .and_then(|other| other.tab_ids.iter().find(|id| rest.contains(id)).cloned())
                .unwrap_or_else(|| before.clone());
            rest.iter()
                .position(|id| *id == anchor)
                .unwrap_or(rest.len())
        } else if p.pinned {
            let pinned_group: HashSet<&String> = self
                .groups
                .values()
                .filter(|x| x.pinned && x.id != group_id)
                .flat_map(|x| &x.tab_ids)
                .collect();
            rest.iter().enumerate().fold(0, |last, (i, id)| {
                if self.tabs.get(id).is_some_and(|t| t.pinned) || pinned_group.contains(id) {
                    i + 1
                } else {
                    last
                }
            })
        } else {
            rest.len()
        };
        rest.splice(at..at, g.tab_ids.iter().cloned());
        let list = TabList {
            tab_ids: order_sections(&rest, &self.tabs, &self.groups, &self.pinned_folders),
            key: w.key,
        };
        sync_group_order(&mut self.groups, &list);
        self.set_list(list);
    }

    /// The tabs as new ones behind their tabs (in `window_id`), each where `index` says.
    pub(crate) fn restore_snapshots(
        &mut self,
        window_id: &str,
        entries: Vec<(TabSnapshot, Option<usize>)>,
    ) -> Vec<String> {
        let mut ids = Vec::new();
        for (tab, index) in entries {
            let private = self.windows.get(window_id).is_some_and(|w| w.incognito);
            let space_id = if self.spaces.contains_key(&tab.space_id) || private {
                tab.space_id.clone()
            } else {
                self.windows
                    .get(window_id)
                    .map_or_else(String::new, |w| w.space_id.clone())
            };
            let options = NewTab {
                url: (!tab.url.is_empty()).then(|| tab.url.clone()),
                space_id: Some(space_id),
                snapshot: Some(tab),
                index,
                background: true,
                ..Default::default()
            };
            if let Some(id) = self.with_new_tab(window_id, &options) {
                ids.push(id);
            }
        }
        ids
    }

    /// A new tab at the end of the group, which opens.
    pub fn new_tab_in_group(&mut self, group_id: &str, url: Option<&str>) -> Option<String> {
        let g = self.groups.get(group_id)?.clone();
        let window_id = self.group_window(&g)?;
        let list = self.list_of_tab(g.tab_ids.first()?)?;
        let index = list
            .tab_ids
            .iter()
            .position(|id| Some(id) == g.tab_ids.last())
            .map_or(0, |i| i + 1);
        let options = NewTab {
            url: url.map(str::to_owned),
            space_id: Some(g.space_id.clone()),
            index: Some(index),
            ..Default::default()
        };
        let id = if url.is_some() {
            self.new_tab(&window_id, options)?
        } else {
            self.with_new_tab(&window_id, &options)?
        };
        if let Some(group) = self.groups.get_mut(group_id) {
            group.collapsed = false;
            group.tab_ids.push(id.clone());
        }
        if let Some(list) = self.list_of_tab(&id) {
            sync_group_order(&mut self.groups, &list);
        }
        Some(id)
    }

    /// The group becomes a folder on the bookmarks bar, and closes.
    pub fn move_group_to_bookmarks_bar(&mut self, group_id: &str) {
        let Some(g) = self.groups.get(group_id).cloned() else {
            return;
        };
        let space_id = if is_incognito_space(&g.space_id) {
            self.settings.default_space_id().to_owned()
        } else {
            g.space_id.clone()
        };
        let title = self.group_label(&g);
        let folder = self.add_bookmark_folder(&space_id, &title, None, None);
        for id in &g.tab_ids {
            let Some(t) = self.tabs.get(id).filter(|t| !t.url.is_empty()).cloned() else {
                continue;
            };
            let title = t
                .custom_title
                .clone()
                .filter(|c| !c.is_empty())
                .unwrap_or_else(|| {
                    if t.title.is_empty() {
                        t.url.clone()
                    } else {
                        t.title.clone()
                    }
                });
            self.add_bookmark(
                &space_id,
                &t.url,
                &title,
                t.favicon.clone(),
                Some(&folder),
                None,
            );
        }
        self.close_group(group_id);
    }

    fn loose(&self, id: &str) -> bool {
        self.tabs.get(id).is_some_and(|t| !t.pinned_page())
            && self.group_of(id).is_none()
            && self.split_of(id).is_none()
    }

    /// The tabs Tidy may sort in the window's space, in sidebar order: loose web pages.
    pub fn tidy_candidates(&self, window_id: &str, space_id: Option<&str>) -> Vec<String> {
        let Some((space, key)) = self.space_and_list_key(window_id, space_id) else {
            return Vec::new();
        };
        let (grouped, in_splits) = self.grouped_and_split_tabs();
        self.list_ids(key)
            .iter()
            .filter(|id| {
                self.tabs.get(*id).is_some_and(|t| {
                    t.space_id == space
                        && !t.pinned_page()
                        && is_tidy_url(&t.url)
                        && !grouped.contains(id.as_str())
                        && !in_splits.contains(id.as_str())
                })
            })
            .cloned()
            .collect()
    }

    /// Short-circuiting check for whether Tidy is offered (min unpinned tabs and at least one unseen loose web tab).
    pub fn has_tidy_offer(
        &self,
        window_id: &str,
        space_id: Option<&str>,
        min_tabs: usize,
        tidied: Option<&HashSet<String>>,
    ) -> bool {
        let Some((space, key)) = self.space_and_list_key(window_id, space_id) else {
            return false;
        };
        let ids = self.list_ids(key);
        if ids.len() < min_tabs {
            return false;
        }
        let mut unpinned = 0usize;
        let mut found_loose = false;
        for id in ids {
            let Some(t) = self.tabs.get(id).filter(|t| t.space_id == space) else {
                continue;
            };
            if t.pinned_page() {
                continue;
            }
            unpinned += 1;
            if !found_loose
                && is_tidy_url(&t.url)
                && tidied.is_none_or(|seen| !seen.contains(id))
                && self.group_of(id).is_none()
                && self.split_of(id).is_none()
            {
                found_loose = true;
            }
            if unpinned >= min_tabs && found_loose {
                return true;
            }
        }
        false
    }

    /// The grouping that needs no model: a group per site with two or more tabs, the rest under "Other".
    pub fn site_tidy_plan(&self, ids: &[String]) -> TabTidyPlan {
        let mut clusters: Vec<(String, Vec<String>)> = Vec::new();
        let mut leftovers: Vec<String> = Vec::new();
        for id in ids {
            let host = host_of(&self.tabs[id].url);
            if host.is_empty() {
                leftovers.push(id.clone());
                continue;
            }
            match clusters.iter_mut().find(|(h, _)| *h == host) {
                Some((_, list)) => list.push(id.clone()),
                None => clusters.push((host, vec![id.clone()])),
            }
        }
        let mut new_groups = Vec::new();
        for (_, tab_ids) in clusters {
            if tab_ids.len() < 2 {
                leftovers.extend(tab_ids);
            } else {
                new_groups.push((None, tab_ids));
            }
        }
        if leftovers.len() >= 2 {
            new_groups.push((Some("Other".to_owned()), leftovers));
        }
        TabTidyPlan {
            new_groups,
            joins: Vec::new(),
        }
    }

    /// Sorts the loose tabs into groups as `plan` says, or by site without one; the number of groups made or added
    /// to. The plan may be seconds old (a model was thinking): only tabs still loose move.
    pub fn tidy_tabs(&mut self, window_id: &str, plan: Option<TabTidyPlan>) -> usize {
        let plan =
            plan.unwrap_or_else(|| self.site_tidy_plan(&self.tidy_candidates(window_id, None)));
        let mut made = 0;
        for (group_id, tab_ids) in &plan.joins {
            let mut joined = false;
            for id in tab_ids
                .iter()
                .filter(|id| self.loose(id))
                .cloned()
                .collect::<Vec<_>>()
            {
                let fits = self
                    .groups
                    .get(group_id)
                    .is_some_and(|g| g.space_id == self.tabs[&id].space_id);
                let Some(list) = self.list_of_tab(&id).filter(|_| fits) else {
                    continue;
                };
                self.join_group(&list, group_id, &id);
                joined = true;
            }
            made += usize::from(joined);
        }
        for (name, tab_ids) in &plan.new_groups {
            let ids: Vec<String> = tab_ids
                .iter()
                .filter(|id| self.loose(id))
                .cloned()
                .collect();
            if ids.len() < 2 {
                continue;
            }
            let options = GroupOptions {
                name: name.clone(),
                ..Default::default()
            };
            made += usize::from(self.with_group(&ids, options).is_some());
        }
        made
    }

    fn closed_entries(&self, ids: &[String], batch: &CleanupBatch) -> Vec<ClosedTab> {
        let now = JsNumber(self.now());
        // Index each list once. As with position() and group_of(), the first match wins
        // even if damaged data repeats an ID.
        let mut lists: HashMap<String, HashMap<&str, usize>> = HashMap::new();
        let mut place = |t: &Tab| {
            let key = self.tab_list_key(t);
            let places = lists.entry(key).or_insert_with_key(|key| {
                let ids = self.list_ids(key);
                let mut places = HashMap::with_capacity(ids.len());
                for (at, id) in ids.iter().enumerate() {
                    places.entry(id.as_str()).or_insert(at);
                }
                places
            });
            places.get(t.id.as_str()).copied().unwrap_or(0)
        };
        let mut groups = HashMap::new();
        for group in self.groups.values() {
            for id in &group.tab_ids {
                groups.entry(id.as_str()).or_insert(group);
            }
        }
        ids.iter()
            .filter_map(|id| self.tabs.get(id))
            .map(|t| ClosedTab {
                batch: Some(batch.clone()),
                kind: "tab".to_owned(),
                id: self.new_id("ct"),
                tab: snapshot_tab(t),
                tab_id: Some(t.id.clone()),
                window_id: t.window_id.clone(),
                index: JsNumber(place(t) as f64),
                group: groups.get(t.id.as_str()).map(|g| GroupRef {
                    id: g.id.clone(),
                    name: g.name.clone(),
                    icon: g.icon.clone(),
                    color: g.color.clone(),
                    extra: Default::default(),
                }),
                closed_at: now,
                pinned_tile: None,
                small: None,
                extra: Default::default(),
            })
            .collect()
    }

    /// Cleans up the tabs of the space the window shows (or `space_id`) unused for `inactive_for_ms` (the space's or
    /// the settings' time by default) into Recently Cleaned; how many went.
    pub fn clean_up_tabs(
        &mut self,
        window_id: &str,
        inactive_for_ms: Option<f64>,
        space_id: Option<&str>,
    ) -> usize {
        let space = self.space_or_shown(window_id, space_id);
        let Some(after) =
            inactive_for_ms.or_else(|| self.clean_up_hours(&space).map(|hours| hours * 3_600_000.))
        else {
            return 0;
        };
        let ids = self.clean_up_candidates(window_id, after, self.now(), Some(&space));
        let source = if after == 0. {
            CleanupSource::Clear
        } else {
            CleanupSource::Inactive
        };
        self.archive_checked(window_id, &space, &ids, after, source)
    }

    /// Commit only the checked subset, in current sidebar order. Hosts stage this
    /// on a copy and publish it only after the complete session is durable.
    pub fn archive_checked(
        &mut self,
        window_id: &str,
        space: &str,
        checked: &[String],
        after: f64,
        source: CleanupSource,
    ) -> usize {
        self.try_archive_checked(window_id, space, checked, after, source)
            .unwrap_or(0)
    }

    /// None means even the mandatory recovery records exceed the storage budget.
    pub fn try_archive_checked(
        &mut self,
        window_id: &str,
        space: &str,
        checked: &[String],
        after: f64,
        source: CleanupSource,
    ) -> Option<usize> {
        let Some(w) = self.windows.get(window_id) else {
            return Some(0);
        };
        if w.is_small()
            || (w.incognito && space != w.space_id)
            || (!w.incognito && !self.spaces.contains_key(space))
        {
            return Some(0);
        }
        let checked: HashSet<_> = checked.iter().collect();
        let mut ids = self.clean_up_candidates(window_id, after, self.now(), Some(space));
        ids.retain(|id| checked.contains(id));
        if ids.is_empty() {
            return Some(0);
        }
        let batch = CleanupBatch {
            version: 1,
            id: self.new_id("batch"),
            source,
            notify: source == CleanupSource::Automatic,
        };
        let entries = self.closed_entries(&ids, &batch);
        let private = self.windows.get(window_id).is_some_and(|w| w.incognito);
        let add = |archive: &mut Vec<ClosedTab>| retain_batches(archive, entries);
        let committed = if private {
            add(self
                .private_cleaned_tabs
                .entry(window_id.to_owned())
                .or_default())
        } else {
            self.cleaned_tabs.update(add)
        };
        if !committed {
            return None;
        }
        self.close_quietly(&ids);
        Some(ids.len())
    }

    /// The automatic clean-up (Arc's archive): every space, each after its own time, through a main window; a
    /// private window its own.
    pub fn cleanup_spaces(&self) -> Vec<(String, String)> {
        let main = self
            .window_order
            .iter()
            .find(|id| {
                self.windows
                    .get(*id)
                    .is_some_and(|w| !w.incognito && !w.is_small())
            })
            .cloned();
        let mut runs: Vec<(String, String)> = main
            .map(|m| {
                self.space_order
                    .iter()
                    .map(|s| (m.clone(), s.clone()))
                    .collect()
            })
            .unwrap_or_default();
        runs.extend(
            self.windows
                .values()
                .filter(|w| w.incognito)
                .map(|w| (w.id.clone(), w.space_id.clone())),
        );
        runs
    }

    pub fn clean_up_inactive_tabs(&mut self) -> usize {
        let mut count = 0;
        for (window_id, space_id) in self.cleanup_spaces() {
            if let Some(hours) = self.clean_up_hours(&space_id)
                && self.windows.contains_key(&window_id)
            {
                let after = hours * 3_600_000.;
                let ids = self.clean_up_candidates(&window_id, after, self.now(), Some(&space_id));
                count += self.archive_checked(
                    &window_id,
                    &space_id,
                    &ids,
                    after,
                    CleanupSource::Automatic,
                );
            }
        }
        count
    }

    /// Puts cleaned-up tabs back: one entry (its tab's id), or every one.
    pub fn restore_cleaned(
        &mut self,
        entry_id: Option<&str>,
        from_window_id: Option<&str>,
    ) -> Option<String> {
        self.restore_archive(entry_id, None, from_window_id).1
    }

    /// A retry consumes only surviving members of this Space's batch.
    pub fn restore_batch(&mut self, window: &str, space: &str, batch: &str) -> usize {
        self.restore_archive(None, Some((space, batch)), Some(window))
            .0
    }

    fn restore_archive(
        &mut self,
        entry_id: Option<&str>,
        batch: Option<(&str, &str)>,
        from: Option<&str>,
    ) -> (usize, Option<String>) {
        if from.is_some_and(|id| !self.windows.contains_key(id)) {
            return (0, None);
        }
        let private = from.filter(|w| self.windows.get(*w).is_some_and(|w| w.incognito));
        let list = match private {
            Some(id) => self
                .private_cleaned_tabs
                .get(id)
                .map_or(&[][..], Vec::as_slice),
            None => &self.cleaned_tabs,
        };
        let mut entries: Vec<_> = list
            .iter()
            .filter(|e| {
                e.batch.as_ref().is_none_or(|info| info.version == 1)
                    && entry_id.is_none_or(|id| e.id == id)
                    && batch.is_none_or(|(space, batch)| {
                        e.tab.space_id == space
                            && e.batch
                                .as_ref()
                                .is_some_and(|b| b.id == batch && b.version == 1)
                    })
            })
            .cloned()
            .collect();
        // An individual item may come back before its predecessors. Its saved
        // position includes those missing rows, so discount them until restored.
        if entry_id.is_some()
            && let Some(item) = entries.first_mut()
            && let Some(info) = &item.batch
        {
            let missing = list
                .iter()
                .filter(|other| {
                    other.tab.space_id == item.tab.space_id
                        && other.batch.as_ref().is_some_and(|b| b.id == info.id)
                        && other.index.0 < item.index.0
                })
                .count();
            item.index.0 -= missing as f64;
        }
        // Restore newer removals first. Within a batch insert left to right.
        // Archive insertion order breaks ties when two sweeps share a clock tick.
        // Keep batches contiguous even when their original indices overlap.
        entries.reverse();
        let mut batch_order = HashMap::new();
        for (i, entry) in entries.iter().enumerate() {
            if let Some(info) = &entry.batch {
                batch_order.entry(info.id.clone()).or_insert(i);
            }
        }
        let rank = |e: &ClosedTab| e.batch.as_ref().map(|info| batch_order[&info.id]);
        entries.sort_by(|a, b| {
            b.closed_at
                .0
                .total_cmp(&a.closed_at.0)
                .then_with(|| rank(a).cmp(&rank(b)))
                .then_with(|| a.index.0.total_cmp(&b.index.0))
        });
        let mut restored = None;
        let mut consumed = HashSet::new();
        // Failed rows remain archived. Leave room for them only when they
        // actually return, including across an intervening restart.
        let mut failed = HashMap::new();
        for e in entries {
            let window_id = if let Some(w) = private {
                if self.windows[w].space_id != e.tab.space_id || e.window_id != w {
                    continue;
                }
                w.to_owned()
            } else {
                if !self.spaces.contains_key(&e.tab.space_id) || is_incognito_space(&e.tab.space_id)
                {
                    continue;
                }
                let Some(w) = self
                    .main_window_for(Some(&e.tab.space_id))
                    .or_else(|| self.main_window_for(None))
                else {
                    continue;
                };
                w
            };
            let skipped = e.batch.as_ref().map(|info| {
                failed
                    .entry((e.tab.space_id.clone(), info.id.clone()))
                    .or_insert(0usize)
            });
            let show = entry_id.is_some();
            let options = NewTab {
                url: (!e.tab.url.is_empty()).then(|| e.tab.url.clone()),
                space_id: Some(e.tab.space_id.clone()),
                snapshot: Some(e.tab.clone()),
                index: Some(
                    (e.index.0.max(0.) as usize)
                        .saturating_sub(skipped.as_deref().copied().unwrap_or(0)),
                ),
                background: true,
                ..Default::default()
            };
            let original = e.tab_id.as_deref().filter(|_| e.batch.is_some());
            let Some(id) = self.insert_new_tab(&window_id, &options, original) else {
                if let Some(count) = skipped {
                    *count += 1;
                }
                continue;
            };
            if !show {
                let tab = &mut self.tabs[&id];
                tab.navigation = None;
                tab.unloaded = Some(true);
            }
            consumed.insert(e.id);
            if let (Some(group), Some(list)) = (
                e.group
                    .as_ref()
                    .and_then(|g| self.groups.get(&g.id))
                    .cloned(),
                self.list_of_tab(&id),
            ) && group.space_id == self.tabs[&id].space_id
            {
                let mut members = group.tab_ids.clone();
                members.push(id.clone());
                let block: Vec<String> = list
                    .tab_ids
                    .iter()
                    .filter(|t| members.contains(t))
                    .cloned()
                    .collect();
                let next = TabList {
                    tab_ids: place_block(&list.tab_ids, &block, None),
                    key: list.key,
                };
                if let Some(g) = self.groups.get_mut(&group.id) {
                    g.tab_ids = members;
                }
                sync_group_order(&mut self.groups, &next);
                self.set_list(next);
            }
            if show {
                self.activate_in(&id, Some(&window_id));
            }
            // Control clients need a successful result even for a background restore.
            restored.get_or_insert(id);
        }
        if let Some(w) = private {
            if let Some(list) = self.private_cleaned_tabs.get_mut(w) {
                list.retain(|e| !consumed.contains(&e.id));
            }
        } else {
            self.cleaned_tabs.retain(|e| !consumed.contains(&e.id));
        }
        (consumed.len(), restored)
    }

    /// A closed private window's cleaned-up tabs and site mutes go with it.
    pub(crate) fn forget_closed_private_windows(&mut self) {
        let windows = &self.windows;
        self.private_cleaned_tabs
            .retain(|id, _| windows.contains_key(id));
        self.private_site_mutes
            .retain(|id, _| windows.contains_key(id));
    }
}

/// Private windows' site mutes, by window and host.
pub type PrivateSiteMutes = HashMap<String, HashMap<String, bool>>;

struct CountingWriter(usize);

impl std::io::Write for CountingWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0 = self.0.saturating_add(buf.len());
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn json_byte_len<T: serde::Serialize + ?Sized>(value: &T) -> usize {
    let mut counter = CountingWriter(0);
    if serde_json::to_writer(&mut counter, value).is_ok() {
        counter.0
    } else {
        usize::MAX
    }
}

/// Prefer whole recent batches. Each Space's newest batch is mandatory, even
/// when it alone exceeds the normal 100-entry history. Reject a new archive
/// if those guarantees cannot fit inside the session's recovery budget.
fn retain_batches(archive: &mut Vec<ClosedTab>, entries: Vec<ClosedTab>) -> bool {
    const BUDGET: usize = 16 * 1024 * 1024;
    let old_len = archive.len();
    archive.extend(entries);
    let mut remaining = BUDGET;
    let mut seen = HashSet::new();
    let mut keep = HashSet::new();
    let mut optional = Vec::new();
    let mut end = archive.len();
    while end > 0 {
        let entry = &archive[end - 1];
        let mut start = end - 1;
        if let Some(batch) = &entry.batch {
            while start > 0
                && archive[start - 1]
                    .batch
                    .as_ref()
                    .is_some_and(|b| b.id == batch.id)
            {
                start -= 1;
            }
        }
        let size = json_byte_len(&archive[start..end]);
        if entry.batch.is_some() && seen.insert(&entry.tab.space_id) {
            if size > remaining {
                archive.truncate(old_len);
                return false;
            }
            remaining -= size;
            keep.extend(start..end);
        } else {
            optional.push((start..end, size));
        }
        end = start;
    }
    // The old list's cap applies only to legacy entries. Keep earlier complete
    // batches (even a second large sweep in the same Space) while budget allows.
    let mut legacy = MAX_CLEANED;
    for (range, size) in optional {
        let ordinary = archive[range.start].batch.is_none();
        if size <= remaining && (!ordinary || legacy > 0) {
            remaining -= size;
            legacy -= usize::from(ordinary);
            keep.extend(range);
        }
    }
    let mut index = 0;
    archive.retain(|_| {
        index += 1;
        keep.contains(&(index - 1))
    });
    true
}
