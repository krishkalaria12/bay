//! Reading the state: which list a tab is in, what a window shows, which tab it shows next (store/model.ts).

use std::collections::HashSet;

use indexmap::IndexMap;

use super::Browser;
use super::groups::{leave_groups, order_sections, sync_group_order};
use super::splits::remove_from_splits;
use super::tabs::Successors;
use crate::model::{BrowserWindow, ClosedTab, GroupRef, Tab, TabGroup, TabSnapshot};
use crate::number::JsNumber;

pub fn incognito_space_id(window_id: &str) -> String {
    format!("incognito:{window_id}")
}

pub fn is_incognito_space(space_id: &str) -> bool {
    space_id.starts_with("incognito:")
}

/// A list's key and its tabs, in order.
#[derive(Clone, Debug, PartialEq)]
pub struct TabList {
    pub key: String,
    pub tab_ids: Vec<String>,
}

/// What a closed tab keeps of its tab.
pub fn snapshot_tab(t: &Tab) -> TabSnapshot {
    TabSnapshot {
        url: t.url.clone(),
        title: t.title.clone(),
        favicon: t.favicon.clone(),
        pinned: t.pinned,
        muted: t.muted,
        zoom: t.zoom,
        custom_title: t.custom_title.clone(),
        custom_icon: t.custom_icon.clone(),
        space_id: t.space_id.clone(),
        pinned_url: Some(t.pinned_url.clone()),
        pinned_row: t.is_row().then_some(true),
        engine: t.engine.clone(),
        engine_pick: t.engine_pick.clone(),
        extra: Default::default(),
    }
}

/// A list's order keeps the Essentials first, then the pinned rows, then every other tab.
pub fn pinned_first(ids: &[String], tabs: &IndexMap<String, Tab>) -> Vec<String> {
    let mut out = ids.to_vec();
    sort_pinned_first(&mut out, tabs);
    out
}

fn sort_pinned_first(ids: &mut [String], tabs: &IndexMap<String, Tab>) {
    ids.sort_by_key(|id| match tabs.get(id) {
        Some(t) if t.pinned => 0,
        Some(t) if t.is_row() => 1,
        _ => 2,
    });
}

/// Two id lists as one, each id once, in order.
pub(crate) fn unique_ids<'a>(first: &'a [String], then: &'a [String]) -> Vec<&'a String> {
    let mut out: Vec<&String> = Vec::new();
    for id in first.iter().chain(then) {
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// The index right after the last item matching `pred`, or 0 when none match.
pub(crate) fn after_last<T>(items: &[T], pred: impl Fn(&T) -> bool) -> usize {
    items.iter().rposition(pred).map_or(0, |i| i + 1)
}

pub(crate) fn group_ref(g: &TabGroup) -> GroupRef {
    GroupRef {
        id: g.id.clone(),
        name: g.name.clone(),
        icon: g.icon.clone(),
        color: g.color.clone(),
        extra: Default::default(),
    }
}

/// The tab with the latest `lastActiveAt`; the first of those on a tie.
pub(crate) fn most_recent<'a>(
    tabs: &IndexMap<String, Tab>,
    ids: impl IntoIterator<Item = &'a String>,
) -> Option<String> {
    let mut best: Option<(&String, f64)> = None;
    for id in ids {
        let at = tabs[id].last_active_at.0;
        if best.is_none_or(|(_, top)| at > top) {
            best = Some((id, at));
        }
    }
    best.map(|(id, _)| id.clone())
}

impl Browser {
    /// Every window on a space lists that space's tabs.
    pub fn space_list_key(&self, space_id: &str) -> String {
        space_id.to_owned()
    }

    /// The list a window shows: its space's, or a Little Bay's own.
    pub fn window_list_key(&self, w: &BrowserWindow) -> String {
        if w.is_small() {
            w.id.clone()
        } else {
            self.space_list_key(&w.space_id)
        }
    }

    /// The list the tab is in.
    pub fn tab_list_key(&self, t: &Tab) -> String {
        if self
            .windows
            .get(&t.window_id)
            .is_some_and(BrowserWindow::is_small)
        {
            t.window_id.clone()
        } else {
            self.space_list_key(&t.space_id)
        }
    }

    pub fn list_ids(&self, key: &str) -> &[String] {
        self.tab_lists.get(key).map_or(&[], Vec::as_slice)
    }

    /// The list the tab is in, by key and ids.
    pub fn list_of_tab(&self, id: &str) -> Option<TabList> {
        let key = self.tab_list_key(self.tabs.get(id)?);
        let tab_ids = self.list_ids(&key).to_vec();
        Some(TabList { key, tab_ids })
    }

    /// The list's ids; an empty list goes.
    pub(crate) fn set_list(&mut self, list: TabList) {
        if list.tab_ids.is_empty() {
            self.tab_lists.shift_remove(&list.key);
        } else {
            self.tab_lists.insert(list.key, list.tab_ids);
        }
    }

    /// Syncs group member order to `tab_ids` and stores the list.
    pub(crate) fn sync_and_set_list(&mut self, key: String, tab_ids: Vec<String>) {
        let list = TabList { key, tab_ids };
        sync_group_order(&mut self.groups, &list);
        self.set_list(list);
    }

    /// Enforces section ordering, syncs group member order, and stores the list.
    pub(crate) fn commit_list(&mut self, key: String, tab_ids: Vec<String>) {
        let ordered = order_sections(&tab_ids, &self.tabs, &self.groups, &self.pinned_folders);
        self.sync_and_set_list(key, ordered);
    }

    /// Filters a list in place, dropping the entry if it becomes empty.
    pub(crate) fn retain_in_list(&mut self, key: &str, keep: impl FnMut(&String) -> bool) {
        if let Some(ids) = self.tab_lists.get_mut(key) {
            ids.retain(keep);
            if ids.is_empty() {
                self.tab_lists.shift_remove(key);
            }
        }
    }

    /// Appends ids to a list, optionally keeping pinned tabs first.
    pub(crate) fn extend_list(
        &mut self,
        key: String,
        ids: impl IntoIterator<Item = String>,
        sort_pinned: bool,
    ) {
        let list = self.tab_lists.entry(key).or_default();
        list.extend(ids);
        if sort_pinned {
            sort_pinned_first(list, &self.tabs);
        }
    }

    /// Removes tabs from any groups and splits they belong to.
    pub(crate) fn remove_from_containers(&mut self, ids: &HashSet<String>) {
        leave_groups(&mut self.groups, ids);
        remove_from_splits(&mut self.splits, ids);
    }

    /// Computes successor active tabs for every window (other than `exclude`) showing a tab in `gone`.
    pub(crate) fn collect_successors(
        &self,
        gone: &HashSet<String>,
        exclude: Option<&str>,
    ) -> Vec<(String, Successors)> {
        self.windows
            .values()
            .filter(|w| {
                exclude != Some(w.id.as_str())
                    && w.active_tab_ids.values().any(|id| gone.contains(id))
            })
            .map(|w| (w.id.clone(), self.successors_of(w, gone)))
            .collect()
    }

    pub(crate) fn apply_successors(&mut self, successors: Vec<(String, Successors)>) {
        for (window_id, picks) in successors {
            self.set_window_successors(&window_id, picks);
        }
    }

    /// Wakes each window's currently shown tab if it has a URL and isn't loaded yet.
    pub(crate) fn wake_shown_tabs(&mut self, window_ids: &[String]) {
        for window_id in window_ids {
            let Some(id) = self
                .windows
                .get(window_id)
                .and_then(|w| w.active_tab_ids.get(&w.space_id))
                .cloned()
            else {
                continue;
            };
            if self
                .tabs
                .get(&id)
                .is_some_and(|t| !t.url.is_empty() && !t.is_loaded())
            {
                self.activate_in(&id, Some(window_id));
            }
        }
    }

    pub(crate) fn closed_tab(&self, t: &Tab, index: usize, closed_at: JsNumber) -> ClosedTab {
        ClosedTab {
            kind: "tab".to_owned(),
            id: self.new_id("ct"),
            tab: snapshot_tab(t),
            window_id: t.window_id.clone(),
            index: JsNumber(index as f64),
            closed_at,
            ..Default::default()
        }
    }

    pub(crate) fn make_group_record(
        &self,
        id: String,
        space_id: String,
        name: String,
        tab_ids: Vec<String>,
    ) -> TabGroup {
        TabGroup {
            id,
            space_id,
            name,
            tab_ids,
            created_at: JsNumber(self.now()),
            ..Default::default()
        }
    }

    /// The space and tab-list key a window views for `space_id` (its own space by default).
    pub(crate) fn view_space_and_key<'a>(
        &'a self,
        window_id: &str,
        space_id: Option<&'a str>,
    ) -> Option<(&'a str, &'a str)> {
        let w = self.windows.get(window_id)?;
        let space = if w.is_small() {
            w.space_id.as_str()
        } else {
            space_id.unwrap_or(&w.space_id)
        };
        let key = if w.is_small() { w.id.as_str() } else { space };
        Some((space, key))
    }

    /// Insert in the existing list so adding one page never copies every tab id.
    pub(crate) fn insert_tab_id(&mut self, key: String, index: usize, id: String) {
        let ids = self.tab_lists.entry(key).or_default();
        ids.insert(index.min(ids.len()), id);
        sort_pinned_first(ids, &self.tabs);
    }

    /// The tabs the window lists for a space (its shown one by default), in the list's order.
    pub fn view_tab_ids(&self, window_id: &str, space_id: Option<&str>) -> Vec<String> {
        self.view_tabs(window_id, space_id).cloned().collect()
    }

    /// How many tabs `view_tab_ids` holds, without collecting them.
    pub fn view_tab_count(&self, window_id: &str, space_id: Option<&str>) -> usize {
        self.view_tabs(window_id, space_id).count()
    }

    fn view_tabs<'a>(
        &'a self,
        window_id: &str,
        space_id: Option<&'a str>,
    ) -> impl Iterator<Item = &'a String> {
        let (space, ids) = match self.view_space_and_key(window_id, space_id) {
            Some((space, key)) => (space, self.list_ids(key)),
            None => ("", &[][..]),
        };
        ids.iter()
            .filter(move |id| self.tabs.get(*id).is_some_and(|t| t.space_id == space))
    }

    /// A space's tabs, in their list's order.
    pub fn space_tab_ids(&self, space_id: &str) -> Vec<String> {
        self.list_ids(&self.space_list_key(space_id))
            .iter()
            .filter(|id| self.tabs.get(*id).is_some_and(|t| t.space_id == space_id))
            .cloned()
            .collect()
    }

    /// A profile's Favorites appear in every Space sharing its sign-ins. Each live
    /// tab still belongs to exactly one list for persistence and sync.
    pub fn favorite_tab_ids(&self, window_id: &str, space_id: Option<&str>) -> Vec<String> {
        let Some(w) = self.windows.get(window_id).filter(|w| !w.is_small()) else {
            return Vec::new();
        };
        let space = if w.incognito {
            &w.space_id
        } else {
            space_id.unwrap_or(&w.space_id)
        };
        self.profile_favorites(space)
    }

    pub(crate) fn shares_favorites(&self, a: &str, b: &str) -> bool {
        self.spaces
            .get(a)
            .zip(self.spaces.get(b))
            .is_some_and(|(a, b)| {
                super::spaces::profile_id_of(a) == super::spaces::profile_id_of(b)
            })
    }

    pub(crate) fn profile_favorites(&self, space: &str) -> Vec<String> {
        let mut ids = Vec::new();
        let mut append = |key: &str| {
            ids.extend(
                self.list_ids(key)
                    .iter()
                    .filter(|id| {
                        self.tabs
                            .get(*id)
                            .is_some_and(|t| t.pinned && t.space_id == key)
                    })
                    .cloned(),
            );
        };
        if !self.spaces.contains_key(space) {
            append(space);
            return ids;
        }
        for key in &self.space_order {
            if self.shares_favorites(space, key) {
                append(key);
            }
        }
        // Old sessions have no ranks. Preserve list order within each Space.
        ids.sort_by_key(|id| self.tabs[id].favorite_order.unwrap_or(u64::MAX));
        ids
    }

    pub(crate) fn remember_favorite_order(&mut self, ids: &[String]) {
        for (index, id) in ids.iter().enumerate() {
            self.tabs[id].favorite_order = Some(index as u64);
        }
    }

    /// Keyboard navigation and the tab strip follow the visible tile order.
    /// Ownership-sensitive commands continue to use view_tab_ids.
    pub fn visible_tab_ids(&self, window: &str, space: Option<&str>) -> Vec<String> {
        if self
            .windows
            .get(window)
            .is_some_and(|w| w.is_small() || w.incognito)
        {
            return self.view_tab_ids(window, None);
        }
        let mut ids = self.favorite_tab_ids(window, space);
        ids.extend(
            self.view_tabs(window, space)
                .filter(|id| !self.tabs[*id].pinned)
                .cloned(),
        );
        ids
    }

    /// Whether another window shows the tab now.
    pub fn shown_elsewhere(&self, id: &str, window_id: &str) -> bool {
        self.windows.values().any(|w| {
            w.id != window_id && w.active_tab_ids.get(&w.space_id).map(String::as_str) == Some(id)
        })
    }

    /// The tab a window shows for a space it comes to: the one it showed there, else the space's most recent one,
    /// unless another window shows it now. None: the window takes a new tab.
    pub fn tab_to_show(&self, window_id: &str, space_id: &str) -> Option<String> {
        let view: Vec<String> = self
            .view_tab_ids(window_id, Some(space_id))
            .into_iter()
            .filter(|id| !self.shown_elsewhere(id, window_id))
            .collect();
        let remembered = self
            .windows
            .get(window_id)
            .and_then(|w| w.active_tab_ids.get(space_id));
        if let Some(id) = remembered.filter(|id| view.contains(id)) {
            return Some(id.clone());
        }
        most_recent(&self.tabs, &view)
    }

    /// A blank tab the window can show for a space, so launches don't pile up new tabs.
    pub fn blank_tab_to_show(&self, window_id: &str, space_id: &str) -> Option<String> {
        self.view_tab_ids(window_id, Some(space_id))
            .into_iter()
            .find(|id| {
                self.tabs[id].url.is_empty()
                    && !self.in_pinned_container(id)
                    && !self.shown_elsewhere(id, window_id)
            })
    }

    /// The tabs whose page is in the window, in their lists' order.
    pub fn window_tab_ids(&self, window_id: &str) -> Vec<String> {
        self.tab_lists
            .values()
            .flatten()
            .filter(|id| self.tabs.get(*id).is_some_and(|t| t.window_id == window_id))
            .cloned()
            .collect()
    }

    /// Only moves within a Space reuse a page by default. Synced moves reset native state.
    pub fn shares_profile(&self, a: &str, b: &str) -> bool {
        a == b && self.spaces.contains_key(a)
    }

    /// A pinned page, or a tab of a pinned group.
    pub fn in_pinned_container(&self, id: &str) -> bool {
        let Some(tab) = self.tabs.get(id) else {
            return false;
        };
        tab.pinned_page()
            || self
                .groups
                .values()
                .any(|g| g.pinned && g.tab_ids.iter().any(|t| t == id))
    }

    /// Closing the tab closes its window: the last open tab of the space it shows,
    /// or the last open tab owned by this window when another window already shows the space.
    pub fn closes_window(&self, id: &str) -> bool {
        let Some(tab) = self.tabs.get(id) else {
            return false;
        };
        let Some(w) = self.windows.get(&tab.window_id) else {
            return false;
        };
        if tab.space_id != w.space_id || self.in_pinned_container(id) {
            return false;
        }
        let other_window_in_space = !w.is_small()
            && !w.incognito
            && self.windows.values().any(|other| {
                other.id != w.id
                    && !other.is_small()
                    && !other.incognito
                    && other.space_id == w.space_id
            });
        if other_window_in_space {
            return self
                .view_tab_ids(&w.id, None)
                .iter()
                .all(|t| t == id || self.tabs[t].window_id != w.id || self.tabs[t].is_unloaded());
        }
        self.view_tab_ids(&w.id, None)
            .iter()
            .all(|t| t == id || self.tabs[t].is_unloaded())
    }

    /// The tab the window shows for a space (its shown one by default), borrowed.
    pub fn active_tab_id_ref(&self, window_id: &str, space_id: Option<&str>) -> Option<&str> {
        let w = self.windows.get(window_id)?;
        let space = space_id.unwrap_or(&w.space_id);
        let id = w.active_tab_ids.get(space)?;
        let t = self.tabs.get(id)?;
        let ok = if w.is_small() {
            t.window_id == window_id
        } else {
            !self
                .windows
                .get(&t.window_id)
                .is_some_and(BrowserWindow::is_small)
                && t.space_id == space
        };
        ok.then_some(id.as_str())
    }

    /// The tab the window shows for a space (its shown one by default).
    pub fn active_tab_id(&self, window_id: &str, space_id: Option<&str>) -> Option<String> {
        self.active_tab_id_ref(window_id, space_id)
            .map(str::to_owned)
    }

    /// The window named, else the most recently focused main window.
    pub fn resolve_window_id(&self, id: Option<&str>) -> Option<String> {
        if let Some(id) = id.filter(|id| self.windows.contains_key(*id)) {
            return Some(id.to_owned());
        }
        let main = |w: &&String| self.windows.get(*w).is_some_and(|w| !w.is_small());
        self.ui
            .focus_order
            .iter()
            .find(main)
            .or_else(|| self.window_order.iter().find(main))
            .cloned()
    }

    /// A new tab's record, as `makeTab` makes it: a snapshot's fields over the defaults.
    pub(crate) fn make_tab(
        &self,
        window_id: &str,
        space_id: &str,
        url: &str,
        snapshot: Option<&TabSnapshot>,
        pinned: bool,
    ) -> Tab {
        let now = JsNumber(self.now());
        let mut tab = Tab {
            id: self.new_id("tab"),
            window_id: window_id.to_owned(),
            space_id: space_id.to_owned(),
            url: url.to_owned(),
            pinned,
            created_at: now,
            last_active_at: now,
            ..Default::default()
        };
        if let Some(s) = snapshot {
            tab.url.clone_from(&s.url);
            tab.title.clone_from(&s.title);
            tab.favicon.clone_from(&s.favicon);
            tab.muted = s.muted;
            tab.zoom = s.zoom;
            tab.custom_title.clone_from(&s.custom_title);
            tab.custom_icon.clone_from(&s.custom_icon);
            tab.space_id.clone_from(&s.space_id);
            if let Some(pinned_url) = &s.pinned_url {
                tab.pinned_url.clone_from(pinned_url);
            }
            tab.pinned_row = s.pinned_row;
            tab.engine.clone_from(&s.engine);
            tab.engine_pick.clone_from(&s.engine_pick);
        }
        if !url.is_empty() {
            tab.navigation = Some(self.navigation_to(url, false));
        }
        tab
    }
}
