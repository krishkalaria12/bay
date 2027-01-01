//! Opening, showing, closing and moving tabs.

use std::collections::{HashMap, HashSet};

use super::groups::{leave_groups, order_sections_in_place, sync_group_order};
use super::model::{TabList, is_incognito_space, most_recent, snapshot_tab};
use super::names::host_of;
use super::splits::remove_from_splits;
use super::{Browser, MAX_CLOSED_TABS, Panel, TabLive, keep_last};
use crate::model::{BrowserWindow, ClosedTab, GroupRef, Tab, TabGroup, TabSnapshot};
use crate::number::JsNumber;

/// How many tabs load behind the shown ones when one action opens many.
pub const BATCH_LOADS: usize = 5;

/// How `new_tab` opens a tab.
#[derive(Clone, Debug, Default)]
pub struct NewTab {
    /// Typed text or an address; resolved with the settings' search engine.
    pub url: Option<String>,
    /// Opened behind: the window keeps showing its tab.
    pub background: bool,
    /// A page the engine already made, to adopt instead of loading `url`.
    pub adopt_id: Option<String>,
    pub opener_id: Option<String>,
    pub space_id: Option<String>,
    pub pinned: Option<bool>,
    pub snapshot: Option<TabSnapshot>,
    pub index: Option<usize>,
    /// Loads only when first shown, adopting this (a restored tab: "restore:<id>").
    pub wake_adopt_id: Option<String>,
}

/// A window's next tab for each space whose shown one goes; none when the space has no tab left there.
pub(crate) type Successors = Vec<(String, Option<String>)>;

impl Browser {
    /// Include implicit selections (a closed tab's successor, a restored window).
    pub fn record_tab_visits(&mut self) {
        for (id, window) in &self.windows {
            if let Some(ui) = self.window_ui.get_mut(id) {
                ui.tab_trails.retain(|space, _| {
                    window.space_id == *space || self.spaces.contains_key(space)
                });
            }
            if let Some(tab) = window.active_tab_ids.get(&window.space_id)
                && self.tabs.contains_key(tab)
            {
                let ui = self.window_ui.entry(id.clone()).or_default();
                ui.tab_trails
                    .entry(window.space_id.clone())
                    .or_default()
                    .record(tab);
            }
        }
    }

    fn tab_destination(&self, window_id: &str, forward: bool) -> Option<usize> {
        let w = self.windows.get(window_id)?;
        let trail = self.window_ui.get(window_id)?.tab_trails.get(&w.space_id)?;
        trail.destination(forward, |id| {
            self.tabs.get(id).is_some_and(|tab| {
                tab.space_id == w.space_id && !tab.is_unloaded() && self.can_show(w, tab)
            })
        })
    }

    pub fn can_jump_tab(&self, window_id: &str, forward: bool) -> bool {
        self.tab_destination(window_id, forward).is_some()
    }

    pub fn jump_tab(&mut self, window_id: &str, forward: bool) -> bool {
        let Some(index) = self.tab_destination(window_id, forward) else {
            return false;
        };
        let space = &self.windows[window_id].space_id;
        let Some(tab) = self
            .window_ui
            .get_mut(window_id)
            .and_then(|ui| ui.tab_trails.get_mut(space))
            .and_then(|trail| trail.jump(index))
        else {
            return false;
        };
        self.activate(&tab, Some(window_id));
        true
    }

    /// Whether the window can show the tab: a main window any tab of a space (it switches to it), a private window
    /// its own, a Little Bay its page.
    fn can_show(&self, w: &BrowserWindow, tab: &Tab) -> bool {
        if w.is_small()
            || self
                .windows
                .get(&tab.window_id)
                .is_some_and(BrowserWindow::is_small)
        {
            return tab.window_id == w.id;
        }
        if w.incognito || is_incognito_space(&tab.space_id) {
            return tab.space_id == w.space_id;
        }
        self.window_takes(w, &tab.space_id)
    }

    /// The window a tab opens in: the one asked for, else the frontmost one on its list (the focused one first),
    /// else the focused one, else the one with its page, else any.
    pub fn window_for(&self, tab: &Tab, requested: Option<&str>) -> Option<String> {
        if let Some(asked) = requested.and_then(|id| self.windows.get(id))
            && self.can_show(asked, tab)
        {
            return Some(asked.id.clone());
        }
        let key = self.tab_list_key(tab);
        let mut seen: HashSet<&String> = HashSet::new();
        let order: Vec<&BrowserWindow> = self
            .ui
            .focus_order
            .iter()
            .chain(std::iter::once(&tab.window_id))
            .chain(&self.window_order)
            .filter(|id| seen.insert(id))
            .filter_map(|id| self.windows.get(id))
            .filter(|w| self.can_show(w, tab))
            .collect();
        let on_list = |w: &&&BrowserWindow| self.window_list_key(w) == key;
        let focused = self.ui.focused_window_id.as_ref();
        order
            .iter()
            .find(|w| on_list(w) && Some(&w.id) == focused)
            .or_else(|| order.iter().find(on_list))
            .or(order.first())
            .map(|w| w.id.clone())
    }

    /// Shows the tab in a window (`window_id`, else `window_for`'s): its page moves there, as Arc's, from a window that
    /// showed it. A tab that hasn't loaded loads.
    pub(crate) fn activate_in(&mut self, id: &str, window_id: Option<&str>) {
        let Some(wid) = self.window_to_show(id, window_id) else {
            return;
        };
        let now = JsNumber(self.now());
        let tab = &self.tabs[id];
        if !tab.url.is_empty() && !tab.is_loaded() {
            self.wake_tab(id);
        }
        let next = &mut self.tabs[id];
        next.unloaded = None;
        next.window_id.clone_from(&wid);
        next.last_active_at = now;
        let space_id = next.space_id.clone();
        self.follow_peek_parent(id);
        if let Some(w) = self.windows.get_mut(&wid) {
            if !w.incognito {
                w.space_id.clone_from(&space_id);
            }
            self.window_ui
                .entry(wid.clone())
                .or_default()
                .tab_trails
                .entry(space_id.clone())
                .or_default()
                .record(id);
            w.active_tab_ids.insert(space_id, id.to_owned());
        }
        if let Some(ui) = self.window_ui.get_mut(&wid).filter(|ui| ui.panel.open) {
            ui.panel = Panel::default();
        }
    }

    /// The new tab's id, or None when the window is gone.
    pub(crate) fn with_new_tab(&mut self, window_id: &str, o: &NewTab) -> Option<String> {
        self.insert_new_tab(window_id, o, None)
    }

    pub(super) fn insert_new_tab(
        &mut self,
        window_id: &str,
        o: &NewTab,
        restored_id: Option<&str>,
    ) -> Option<String> {
        let w = self.windows.get(window_id)?;
        let space_id = match &o.space_id {
            _ if w.incognito => w.space_id.clone(),
            Some(space) if self.spaces.contains_key(space) => space.clone(),
            _ => w.space_id.clone(),
        };
        let own;
        let window_id = if self.window_takes(w, &space_id) {
            window_id
        } else {
            // Behind, with no page made yet, it waits in its space's list for a window to show it.
            own = match self.main_window_for(Some(&space_id)) {
                None if o.background && o.adopt_id.is_none() => String::new(),
                None => self.open_window_on(&space_id, o.background),
                Some(on) => {
                    if !o.background {
                        self.set_focused_window(&on);
                    }
                    on
                }
            };
            own.as_str()
        };
        let key = if let Some(w) = self.windows.get(window_id).filter(|w| w.is_small()) {
            w.id.clone()
        } else {
            self.space_list_key(&space_id)
        };
        // A link opened in front starts a new task: Chrome forgets the list's other openers.
        if o.opener_id.is_some() && !o.background {
            self.forget_openers(&key, None);
        }
        let url = o
            .url
            .as_deref()
            .map_or_else(String::new, |raw| self.resolve_input(raw));
        let pinned = o
            .pinned
            .or(o.snapshot.as_ref().map(|s| s.pinned))
            .unwrap_or(false);
        let mut tab = self.make_tab(window_id, &space_id, &url, o.snapshot.as_ref(), pinned);
        if let Some(id) = restored_id {
            if self.tabs.contains_key(id) {
                return None;
            }
            tab.id = id.to_owned();
        }
        // Keep a restored tab visible even if the space named in its snapshot is gone.
        tab.space_id.clone_from(&space_id);
        if tab.navigation.is_some() && o.snapshot.is_none() {
            tab.navigation = Some(self.navigation_to(&url, true));
        }
        tab.opener_id.clone_from(&o.opener_id);
        tab.pinned_url = if tab.pinned_page() {
            tab.pinned_url
                .take()
                .filter(|u| !u.is_empty())
                .or_else(|| (!url.is_empty()).then(|| url.clone()))
        } else {
            None
        };
        if let Some(adopt) = &o.adopt_id {
            // The adopted page is already loading `url`; reloading drops POST data and opener state.
            tab.adopt_id = Some(adopt.clone());
            tab.navigation = None;
        } else if let Some(wake) = &o.wake_adopt_id {
            tab.wake_adopt_id = Some(wake.clone());
            tab.navigation = None;
        }
        if window_id.is_empty() {
            tab.navigation = None;
            tab.unloaded = Some(true);
        }
        let id = tab.id.clone();
        self.opened.tabs += usize::from(!is_incognito_space(&space_id));
        let list = self.list_ids(&key);
        let at = o.index.unwrap_or_else(|| {
            if tab.pinned {
                list.iter()
                    .rposition(|t| self.tabs.get(t).is_some_and(|t| t.pinned))
                    .map_or(0, |i| i + 1)
            } else {
                self.insertion_index(list, &tab, o.background)
            }
        });
        self.tabs.insert(id.clone(), tab);
        self.live.insert(id.clone(), TabLive::default());
        if let Some(w) = self.windows.get_mut(window_id) {
            w.active_tab_ids
                .entry(space_id)
                .or_insert_with(|| id.clone());
        }
        self.insert_tab_id(key, at, id.clone());
        if !o.background {
            self.activate_in(&id, Some(window_id));
        }
        Some(id)
    }

    /// The tab Bay puts in a window left with none to show; not one the person opened.
    pub(crate) fn with_blank_tab(&mut self, window_id: &str, o: &NewTab) -> Option<String> {
        self.uncounted(|b| b.with_new_tab(window_id, o))
    }

    /// The window's shown tab for each space, with each of `gone` replaced by the tab it shows next: one its opener
    /// opened, else the next one (awake first), else the one before.
    pub(crate) fn successors_of(
        &self,
        w: &BrowserWindow,
        gone: &HashSet<String>,
    ) -> Vec<(String, Option<String>)> {
        w.active_tab_ids
            .iter()
            .filter(|(_, active)| gone.contains(*active))
            .map(|(space_id, active)| {
                let before = self.view_tab_ids(&w.id, Some(space_id));
                let left: Vec<String> = before
                    .iter()
                    .filter(|id| !gone.contains(*id))
                    .cloned()
                    .collect();
                let next = self.opener_successor(active, &before, &left).or_else(|| {
                    let has_awake = left.iter().any(|id| !self.tabs[id].is_unloaded());
                    let eligible = |id: &&String| {
                        !gone.contains(*id) && (!has_awake || !self.tabs[*id].is_unloaded())
                    };
                    let after = before
                        .iter()
                        .position(|id| id == active)
                        .and_then(|index| before[index + 1..].iter().find(eligible).cloned());
                    after.or_else(|| before.iter().rev().find(eligible).cloned())
                });
                (space_id.clone(), next)
            })
            .collect()
    }

    pub(crate) fn set_window_successors(&mut self, window_id: &str, picks: Successors) {
        let Some(w) = self.windows.get_mut(window_id) else {
            return;
        };
        for (space_id, next) in picks {
            match next {
                Some(id) => {
                    w.active_tab_ids.insert(space_id, id);
                }
                None => {
                    w.active_tab_ids.shift_remove(&space_id);
                }
            }
        }
    }

    /// The tabs go from their lists; `record` keeps them in Recently Closed. A private window and a Little Bay with
    /// nothing left go.
    pub(crate) fn remove_tabs(&mut self, ids: &[String], record: bool) {
        let mut gone: HashSet<String> = ids
            .iter()
            .filter(|id| self.tabs.contains_key(*id))
            .cloned()
            .collect();
        if gone.is_empty() {
            return;
        }
        // Preview children never enter a list, Recently Closed, or an unrelated parent's undo.
        self.peeks.retain(|parent, peek| {
            if gone.contains(parent) {
                if self.tabs.contains_key(&peek.tab_id) {
                    gone.insert(peek.tab_id.clone());
                }
                return false;
            }
            !gone.contains(&peek.tab_id)
        });
        self.closed_peeks
            .retain(|_, peek| !gone.contains(&peek.from_id));
        let now = JsNumber(self.now());
        let mut closed: Vec<ClosedTab> = Vec::new();
        let keys: Vec<String> = self.tab_lists.keys().cloned().collect();
        let mut lists: Vec<TabList> = Vec::new();
        // Each tab's group (the first holding it, as group_of), found once for the tabs recorded.
        let mut groups: HashMap<&str, &TabGroup> = HashMap::new();
        if record {
            for g in self.groups.values() {
                for id in g.tab_ids.iter().filter(|id| gone.contains(*id)) {
                    groups.entry(id.as_str()).or_insert(g);
                }
            }
        }
        for key in keys {
            let list = &self.tab_lists[&key];
            if !list.iter().any(|id| gone.contains(id)) {
                continue;
            }
            if record {
                for (index, id) in list.iter().enumerate() {
                    if !gone.contains(id) {
                        continue;
                    }
                    let t = &self.tabs[id];
                    if t.url.is_empty() && !t.pinned {
                        continue;
                    }
                    let group = groups.get(id.as_str()).map(|g| GroupRef {
                        id: g.id.clone(),
                        name: g.name.clone(),
                        icon: g.icon.clone(),
                        color: g.color.clone(),
                        extra: Default::default(),
                    });
                    closed.push(ClosedTab {
                        batch: None,
                        kind: "tab".to_owned(),
                        id: self.new_id("ct"),
                        tab: snapshot_tab(t),
                        tab_id: Some(id.clone()),
                        window_id: t.window_id.clone(),
                        index: JsNumber(index as f64),
                        group,
                        closed_at: now,
                        pinned_tile: None,
                        small: self
                            .windows
                            .get(&key)
                            .is_some_and(BrowserWindow::is_small)
                            .then_some(true),
                        extra: Default::default(),
                    });
                }
            }
            lists.push(TabList {
                tab_ids: list
                    .iter()
                    .filter(|id| !gone.contains(*id))
                    .cloned()
                    .collect(),
                key,
            });
        }
        // Read before anything changes: the windows' next tabs, and the openers of the tabs that go.
        let successors: Vec<(String, Successors)> = self
            .windows
            .values()
            .filter(|w| w.active_tab_ids.values().any(|id| gone.contains(id)))
            .map(|w| (w.id.clone(), self.successors_of(w, &gone)))
            .collect();
        let openers: std::collections::HashMap<String, Option<String>> = gone
            .iter()
            .map(|id| (id.clone(), self.tabs[id].opener_id.clone()))
            .collect();
        for list in lists {
            self.set_list(list);
        }
        let removed: Vec<String> = self
            .windows
            .values()
            .filter(|w| {
                (w.incognito || w.is_small())
                    && !self.tab_lists.contains_key(&self.window_list_key(w))
            })
            .map(|w| w.id.clone())
            .collect();
        let changed: Vec<String> = successors.iter().map(|(id, _)| id.clone()).collect();
        for (window_id, picks) in successors {
            self.set_window_successors(&window_id, picks);
        }
        // Remove closed tabs without cloning kept entries into the undo log.
        if gone.len() == 1 {
            if let Some(only) = gone.iter().next() {
                self.tabs.remove_discard(only);
            }
        } else {
            self.tabs.retain_keys(|id, _| !gone.contains(id));
        }
        for id in &gone {
            self.live.remove(id);
            self.find.remove(id);
        }
        // A closed tab's tabs take its opener (TabStripModel::FixOpeners).
        // Scan immutably first so untouched tabs are never snapshotted into the undo log.
        let fix_openers: Vec<String> = self
            .tabs
            .values()
            .filter(|t| t.opener_id.as_ref().is_some_and(|o| gone.contains(o)))
            .map(|t| t.id.clone())
            .collect();
        for id in fix_openers {
            let Some(t) = self.tabs.get_mut(&id) else {
                continue;
            };
            let mut opener = t.opener_id.clone();
            // Bounded: closed tabs that opened each other would otherwise go round for ever.
            for _ in 0..=gone.len() {
                let Some(o) = opener.as_ref().filter(|o| gone.contains(*o)) else {
                    break;
                };
                opener = openers.get(o).cloned().flatten();
            }
            if opener != t.opener_id {
                t.opener_id = opener.filter(|o| *o != t.id);
            }
        }
        leave_groups(&mut self.groups, &gone);
        remove_from_splits(&mut self.splits, &gone);
        for selected in self.selection.values_mut() {
            selected.retain(|id| !gone.contains(id));
        }
        if !closed.is_empty() {
            self.closed_tabs.extend(closed);
            keep_last(&mut self.closed_tabs, MAX_CLOSED_TABS);
        }
        self.without_windows(&removed);
        // A tab a window now shows that hasn't loaded loads; it's that window's.
        for window_id in changed {
            self.activate_replacement(&window_id);
        }
    }

    pub(super) fn activate_replacement(&mut self, window_id: &str) {
        let Some(w) = self.windows.get(window_id) else {
            return;
        };
        let Some(id) = w.active_tab_ids.get(&w.space_id).cloned() else {
            return;
        };
        if self
            .tabs
            .get(&id)
            .is_some_and(|t| !t.url.is_empty() && t.navigation.is_none() && t.adopt_id.is_none())
        {
            self.activate_in(&id, Some(window_id));
        }
    }

    /// Closing a pinned page unloads it, back at the page it was pinned at; a pinned split unloads whole.
    fn unload_pinned_tabs(&mut self, ids: &[String]) {
        // A pinned split stays a split, less any pane that never had a page.
        let mut whole: Vec<String> = Vec::new();
        for id in ids {
            for pane in self
                .pinned_split_of(id)
                .map(|v| v.tab_ids.clone())
                .unwrap_or_default()
            {
                if !whole.contains(&pane) {
                    whole.push(pane);
                }
            }
        }
        let blank: Vec<String> = whole
            .iter()
            .filter(|id| self.tabs[*id].url.is_empty())
            .cloned()
            .collect();
        if !blank.is_empty() {
            self.remove_tabs(&blank, false);
        }
        let mut closing: Vec<String> = ids.to_vec();
        for id in whole {
            if !closing.contains(&id) {
                closing.push(id);
            }
        }
        let pinned: Vec<String> = closing
            .iter()
            .filter(|id| self.in_pinned_container(id))
            .cloned()
            .collect();
        if pinned.is_empty() {
            return;
        }
        let previews: Vec<_> = pinned
            .iter()
            .filter_map(|id| self.peeks.get(id).map(|p| p.tab_id.clone()))
            .collect();
        self.remove_tabs(&previews, false);
        let gone: HashSet<String> = pinned.iter().cloned().collect();
        let closing: HashSet<String> = closing.into_iter().collect();
        let now = JsNumber(self.now());
        // Read before anything changes: each window's replacement for the pinned tabs it showed.
        let replacements: Vec<(String, String, Option<String>)> = self
            .windows
            .values()
            .flat_map(|w| {
                w.active_tab_ids
                    .iter()
                    .filter(|(_, active)| gone.contains(*active))
                    .map(|(space, active)| {
                        let pick = self
                            .last_regular_tab(w, active, &closing)
                            .or_else(|| self.last_live_pinned_tab(w, active, &closing));
                        (w.id.clone(), space.clone(), pick)
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        let alone: HashSet<String> = pinned
            .iter()
            .filter(|id| self.pinned_split_of(id).is_none())
            .cloned()
            .collect();
        for id in &pinned {
            let t = self.tabs[id].clone();
            if t.is_loaded() {
                let index = self
                    .list_ids(&self.tab_list_key(&t))
                    .iter()
                    .position(|x| x == id)
                    .unwrap_or(0);
                let entry = ClosedTab {
                    batch: None,
                    kind: "tab".to_owned(),
                    id: self.new_id("ct"),
                    tab: snapshot_tab(&t),
                    tab_id: Some(id.clone()),
                    window_id: t.window_id.clone(),
                    index: JsNumber(index as f64),
                    group: None,
                    closed_at: now,
                    pinned_tile: Some(true),
                    small: None,
                    extra: Default::default(),
                };
                self.closed_tabs.push(entry);
            }
            let mut next = self.back_to_pin(t);
            next.navigation = None;
            next.adopt_id = None;
            next.wake_adopt_id = None;
            next.unloaded = Some(true);
            self.tabs.insert(id.clone(), next);
            self.live.insert(id.clone(), TabLive::default());
            self.find.remove(id);
        }
        remove_from_splits(&mut self.splits, &alone);
        for selected in self.selection.values_mut() {
            selected.retain(|id| !gone.contains(id));
        }
        keep_last(&mut self.closed_tabs, MAX_CLOSED_TABS);
        for (window_id, space_id, pick) in replacements {
            let shown = self
                .windows
                .get(&window_id)
                .is_some_and(|w| w.space_id == space_id);
            let pick = pick.or_else(|| {
                self.with_blank_tab(
                    &window_id,
                    &NewTab {
                        space_id: Some(space_id.clone()),
                        background: !shown,
                        ..Default::default()
                    },
                )
            });
            let Some(pick) = pick else {
                continue;
            };
            if shown {
                self.activate_in(&pick, Some(&window_id));
            } else if let Some(w) = self.windows.get_mut(&window_id) {
                w.active_tab_ids.insert(space_id, pick);
            }
        }
    }

    /// A pinned page back at the address it was pinned at.
    fn back_to_pin(&self, mut t: Tab) -> Tab {
        let Some(home) = t.pinned_url.clone() else {
            return t;
        };
        if t.url.is_empty() || same_page(&t.url, &home) {
            return t;
        }
        self.on_url_change(&mut t, &home);
        // The page's title and icon from history, when it was visited.
        let visited = self
            .history_of(&t.space_id)
            .iter()
            .find(|e| same_page(&e.url, &home));
        if let Some(entry) = visited {
            t.title.clone_from(&entry.title);
        }
        // Never prefer the departed page's icon over Chrome's cached icon for the pin.
        t.favicon = visited.and_then(|entry| entry.favicon.clone());
        t.url = home;
        t
    }

    fn last_regular_tab(
        &self,
        w: &BrowserWindow,
        id: &str,
        closing: &HashSet<String>,
    ) -> Option<String> {
        let space_id = &self.tabs[id].space_id;
        let candidates: Vec<String> = self
            .view_tab_ids(&w.id, Some(space_id))
            .into_iter()
            .filter(|t| !closing.contains(t) && !self.in_pinned_container(t))
            .collect();
        let panes: Vec<&String> = self
            .split_of(id)
            .map(|v| {
                v.tab_ids
                    .iter()
                    .filter(|t| candidates.contains(t))
                    .collect()
            })
            .unwrap_or_default();
        if panes.is_empty() {
            most_recent(&self.tabs, &candidates)
        } else {
            most_recent(&self.tabs, panes)
        }
    }

    fn last_live_pinned_tab(
        &self,
        w: &BrowserWindow,
        id: &str,
        closing: &HashSet<String>,
    ) -> Option<String> {
        let space_id = &self.tabs[id].space_id;
        let live: Vec<String> = self
            .view_tab_ids(&w.id, Some(space_id))
            .into_iter()
            .filter(|t| {
                let tab = &self.tabs[t];
                !closing.contains(t)
                    && self.in_pinned_container(t)
                    && (tab.navigation.is_some() || tab.adopt_id.is_some())
            })
            .collect();
        most_recent(&self.tabs, &live)
    }

    /// What an address change brings: a muted site's mute, and a pinned page's first address.
    pub(crate) fn on_url_change(&self, tab: &mut Tab, url: &str) {
        let before = host_of(&tab.url);
        let after = host_of(url);
        if before != after {
            if self.is_site_muted(tab, &after) {
                tab.muted = true;
            } else if self.is_site_muted(tab, &before) {
                tab.muted = false;
            }
        }
        if tab.pinned_page() && tab.pinned_url.is_none() && !url.is_empty() {
            tab.pinned_url = Some(url.to_owned());
        }
    }

    // MARK: Commands

    /// Opens a tab in the window; its id, or None when nothing opened.
    pub fn new_tab(&mut self, window_id: &str, options: NewTab) -> Option<String> {
        if let Some(small) = self.windows.get(window_id).filter(|w| w.is_small())
            && !self.list_ids(&small.id).is_empty()
        {
            // Little Bay keeps its one page; new tabs go to a main window of that space.
            let space_id = options
                .space_id
                .clone()
                .unwrap_or_else(|| small.space_id.clone());
            let Some(main) = self.main_window_for(Some(&space_id)) else {
                let created = self.create_window(super::CreateWindow {
                    space_id: Some(space_id),
                    url: options.url,
                    adopt_id: options.adopt_id.or(options.wake_adopt_id),
                    background: options.background,
                    ..Default::default()
                });
                return self.active_tab_id(&created, None);
            };
            // The Little Bay page stays the opener, so the tabs it sends keep their order.
            return self.new_tab(
                &main,
                NewTab {
                    space_id: Some(space_id),
                    index: None,
                    ..options
                },
            );
        }
        if options.adopt_id.is_none()
            && let Some(url) = options.url.as_deref().map(|raw| self.resolve_input(raw))
            && self.opens_app_url(&url, window_id)
        {
            return None;
        }
        let id = self.with_new_tab(window_id, &options)?;
        if let Some(opener) = &options.opener_id {
            self.group_with_opener(&id, opener, options.background);
        }
        Some(id)
    }

    /// Runs one action that may open many tabs. The shown ones load, then the first `BATCH_LOADS` in list order; the
    /// rest wait, unloaded, until opened. Tabs opened one by one don't go through this.
    pub fn opening_together<R>(&mut self, open: impl FnOnce(&mut Self) -> R) -> R {
        let before: HashSet<String> = self
            .tabs
            .values()
            .filter(|t| t.wants_page())
            .map(|t| t.id.clone())
            .collect();
        let result = open(self);
        let shown = self.shown_tab_ids();
        let held: Vec<String> = self
            .tab_lists
            .values()
            .flatten()
            .filter(|id| !before.contains(*id) && !shown.contains(*id))
            .filter(|id| {
                self.tabs
                    .get(*id)
                    .is_some_and(|t| t.wants_page() && t.adopt_id.is_none() && !t.opens_blank())
            })
            .skip(BATCH_LOADS)
            .cloned()
            .collect();
        for id in &held {
            let tab = &mut self.tabs[id];
            self.tabs_held_back += u64::from(!is_incognito_space(&tab.space_id));
            tab.navigation = None;
            tab.unloaded = Some(true);
        }
        result
    }

    pub fn close_tab(&mut self, id: &str) {
        let Some(tab) = self.tabs.get(id) else {
            return;
        };
        if self.in_pinned_container(id) {
            return self.unload_pinned_tabs(&[id.to_owned()]);
        }
        // Its window's last open tab: the tab closes, then the window (its space keeps its other tabs).
        let last = self.closes_window(id).then(|| tab.window_id.clone());
        self.remove_tabs(&[id.to_owned()], true);
        if let Some(last) = last.filter(|w| self.windows.contains_key(w)) {
            self.close_window(&last);
        }
    }

    pub fn close_tabs(&mut self, ids: &[String]) {
        self.closing_tabs(ids, false);
    }

    /// Closes the tabs around one that stays, so no window closes with them.
    pub fn close_other_tabs(&mut self, ids: &[String]) {
        self.closing_tabs(ids, true);
    }

    fn closing_tabs(&mut self, ids: &[String], keep_windows: bool) {
        self.unload_pinned_tabs(ids);
        let closing: Vec<String> = ids
            .iter()
            .filter(|id| !self.in_pinned_container(id))
            .cloned()
            .collect();
        let closes: HashSet<&String> = closing.iter().collect();
        let emptied = if keep_windows {
            Vec::new()
        } else {
            self.windows_emptied_by(&closing)
        };
        let windows: Vec<String> = self.windows.keys().cloned().collect();
        for w in windows.into_iter().filter(|w| !emptied.contains(w)) {
            let view = self.view_tab_ids(&w, None);
            if view.iter().any(|id| closes.contains(id))
                && view
                    .iter()
                    .all(|id| closes.contains(id) || self.put_away(id, &w))
            {
                self.with_blank_tab(&w, &NewTab::default());
            }
        }
        self.remove_tabs(&closing, true);
        for w in emptied {
            self.close_window(&w);
        }
    }

    /// Removes the tab from its list even when it's pinned; Reopen Closed Tab brings it back.
    pub fn remove_tab(&mut self, id: &str) {
        self.remove_tabs(&[id.to_owned()], true);
    }

    /// Removes a provisional tab without offering a navigation that never opened for restore.
    pub fn discard_tab(&mut self, id: &str) {
        self.remove_tabs(&[id.to_owned()], false);
    }

    /// Shows the tab: in `window_id`, else the window `window_for` picks.
    /// A peek's page shows only over its opener, so asking for it (Chrome does when it makes the page) shows the opener.
    pub fn activate(&mut self, id: &str, window_id: Option<&str>) {
        let opener = self.tabs.get(id).and_then(|t| t.peek_of.clone());
        let id = opener.as_deref().unwrap_or(id);
        // A favorite its profile's spaces share comes to the window asked for, not the window to it.
        if self.one_window_per_space()
            && self.tabs.get(id).is_some_and(|t| t.pinned)
            && let Some(asked) = window_id
        {
            self.bring_favorites(asked, std::slice::from_ref(&id.to_owned()));
        }
        let Some(w) = self.window_to_show(id, window_id) else {
            return;
        };
        let tab = &self.tabs[id];
        if tab.pinned && tab.space_id != self.windows[&w].space_id {
            self.bring_favorites(&w, std::slice::from_ref(&id.to_owned()));
        }
        let forget = self
            .active_tab_id_ref(&w, None)
            .is_some_and(|s| s != id && !self.switch_keeps_openers(s, id));
        self.activate_in(id, Some(&w));
        if forget {
            let key = self.tab_list_key(&self.tabs[id]);
            self.forget_openers(&key, None);
        }
    }

    /// Shows the window's tab at zero-based `index`.
    pub fn activate_index(&mut self, window_id: &str, index: usize) {
        let view = self.visible_tab_ids(window_id, None);
        if let Some(id) = view.get(index).cloned() {
            self.activate(&id, Some(window_id));
        }
    }

    /// Shows the next (1) or previous (-1) tab, round the list.
    pub fn cycle(&mut self, window_id: &str, delta: isize) {
        let view = self.visible_tab_ids(window_id, None);
        if view.is_empty() {
            return;
        }
        let shown = self
            .windows
            .get(window_id)
            .and_then(|w| w.active_tab_ids.get(&w.space_id));
        let i = shown
            .and_then(|s| view.iter().position(|id| id == s))
            .map_or(-1, |i| i as isize);
        let n = view.len() as isize;
        let next = view[(i + delta + n).rem_euclid(n) as usize].clone();
        self.activate(&next, Some(window_id));
    }

    pub fn duplicate_tab(&mut self, id: &str) -> Option<String> {
        let source = self.tabs.get(id)?;
        let w = self.window_for(source, Some(&source.window_id))?;
        let mut snapshot = snapshot_tab(source);
        snapshot.pinned = false;
        snapshot.pinned_row = None;
        let index = self
            .list_ids(&self.tab_list_key(source))
            .iter()
            .position(|x| x == id)
            .map_or(0, |i| i + 1);
        let options = NewTab {
            url: (!source.url.is_empty()).then(|| source.url.clone()),
            space_id: Some(source.space_id.clone()),
            snapshot: Some(snapshot),
            index: Some(index),
            adopt_id: (!source.url.is_empty()).then(|| format!("clone:{id}")),
            ..Default::default()
        };
        self.with_new_tab(&w, &options)
    }

    pub fn toggle_pin(&mut self, id: &str) {
        if let Some(pinned) = self.tabs.get(id).map(|t| t.pinned) {
            self.pin_tabs(&[id.to_owned()], !pinned);
        }
    }

    /// Moves the tab within its section of its list (the Essentials, or everything else).
    pub fn move_tab(&mut self, id: &str, to_index: usize) {
        let Some(tab) = self.tabs.get(id) else {
            return;
        };
        let target_space = tab.space_id.clone();
        let target_pinned = tab.pinned;
        let key = self.tab_list_key(tab);
        let mut placed = self.list_ids(&key).to_vec();
        let in_section = |t: &String| {
            self.tabs
                .get(t)
                .is_some_and(|x| x.space_id == target_space && x.pinned == target_pinned)
        };
        let section_idx: Vec<usize> = placed
            .iter()
            .enumerate()
            .filter_map(|(i, t)| in_section(t).then_some(i))
            .collect();
        if let Some(from_sec) = section_idx.iter().position(|&i| placed[i] == id) {
            let to_sec = to_index.min(section_idx.len().saturating_sub(1));
            if from_sec < to_sec {
                for s in from_sec..to_sec {
                    placed.swap(section_idx[s], section_idx[s + 1]);
                }
            } else if from_sec > to_sec {
                for s in (to_sec..from_sec).rev() {
                    placed.swap(section_idx[s], section_idx[s + 1]);
                }
            }
        }
        // The pinned rows share a section with the list here (both aren't Essentials): neither crosses into the other.
        order_sections_in_place(&mut placed, &self.tabs, &self.groups, &self.pinned_folders);
        let next = TabList {
            tab_ids: placed,
            key,
        };
        sync_group_order(&mut self.groups, &next);
        self.set_list(next);
    }
}

/// The same page, a fragment or a trailing slash aside.
pub(crate) fn same_page(a: &str, b: &str) -> bool {
    let norm = |u: &str| {
        let u = u.split('#').next().unwrap_or(u);
        u.strip_suffix('/').unwrap_or(u).to_owned()
    };
    norm(a) == norm(b)
}
