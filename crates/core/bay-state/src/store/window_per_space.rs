//! One window per space (settings.oneWindowPerSpace), as Chrome keeps its profiles apart: a main window holds one
//! space's tabs and never changes space. A space can have several windows. Private windows and Little Bay are as ever.

use std::collections::HashSet;

use indexmap::IndexMap;

use super::{Browser, NewTab};
use crate::model::BrowserWindow;

impl Browser {
    pub fn one_window_per_space(&self) -> bool {
        self.settings.flag("oneWindowPerSpace").unwrap_or(false)
    }

    /// Whether the window may hold the space's tabs.
    pub fn window_takes(&self, w: &BrowserWindow, space_id: &str) -> bool {
        w.space_id == space_id || w.is_small() || w.incognito || !self.one_window_per_space()
    }

    /// The spaces the window pages between, in order: every one, or only its own with one window per space. None in a
    /// private window.
    pub fn window_spaces(&self, window_id: &str) -> &[String] {
        let Some(w) = self.windows.get(window_id).filter(|w| !w.incognito) else {
            return &[];
        };
        if w.is_small() || !self.one_window_per_space() {
            return &self.space_order;
        }
        self.space_order
            .iter()
            .position(|id| *id == w.space_id)
            .map_or(&[], |at| &self.space_order[at..=at])
    }

    /// The space's most recent window comes forward; one opens if it has none.
    pub fn show_space(&mut self, space_id: &str) {
        if !self.spaces.contains_key(space_id) {
            return;
        }
        let on_space = self
            .main_window_for(Some(space_id))
            .filter(|w| self.windows[w].space_id == space_id);
        if let Some(on) = on_space {
            return self.set_focused_window(&on);
        }
        let opened = self.open_window_on(space_id, false);
        self.show_something(&opened);
    }

    /// The window that shows the space once `asked` was told to: with one window per space that's the space's own.
    pub fn window_showing(&self, asked: &str, space_id: &str) -> String {
        let stays = self
            .windows
            .get(asked)
            .is_some_and(|w| self.window_takes(w, space_id));
        self.main_window_for(Some(space_id))
            .filter(|_| !stays)
            .unwrap_or_else(|| asked.to_owned())
    }

    /// The tab, from anywhere in the app: the window goes to its space, or its space's own window comes forward.
    pub fn show_tab(&mut self, tab_id: &str, window_id: &str) {
        let Some(space) = self.tabs.get(tab_id).map(|t| t.space_id.clone()) else {
            return;
        };
        if !self.one_window_per_space() {
            self.switch_space(window_id, &space);
        }
        self.activate(tab_id, Some(window_id));
    }

    /// The window to show the tab in, as `window_for` picks it. With one window per space that's a window on its
    /// space, which comes forward when it isn't the one asked for and opens when there's none.
    pub(crate) fn window_to_show(&mut self, id: &str, requested: Option<&str>) -> Option<String> {
        let tab = self.tabs.get(id)?;
        let found = self.window_for(tab, requested);
        if !self.one_window_per_space() {
            return found;
        }
        let Some(found) = found else {
            let space = tab.space_id.clone();
            return (tab.peek_of.is_none() && self.spaces.contains_key(&space))
                .then(|| self.open_window_on(&space, false));
        };
        let elsewhere = requested
            .and_then(|w| self.windows.get(w))
            .is_some_and(|w| w.id != found && !w.is_small() && !w.incognito);
        if elsewhere {
            self.set_focused_window(&found);
        }
        Some(found)
    }

    /// An empty window on the space, for its caller to show a tab in.
    pub(crate) fn open_window_on(&mut self, space_id: &str, background: bool) -> String {
        let id = self.new_id("w");
        let focused = self.ui.focused_window_id.clone();
        self.with_window(self.empty_window(&id, space_id, false, None));
        if let Some(focused) = focused.filter(|_| background) {
            self.put_behind(&id, focused);
        }
        id
    }

    /// The window shows the tab its space showed last, else a new one.
    fn show_something(&mut self, window_id: &str) {
        let space = self.windows[window_id].space_id.clone();
        match self.tab_to_show(window_id, &space) {
            Some(tab) => self.activate_in(&tab, Some(window_id)),
            None => {
                self.with_blank_tab(window_id, &NewTab::default());
            }
        }
    }

    /// Whether every regular tab open in the window is one of `ids`. Pinned pages don't keep a window open, nor do
    /// tabs another window has, or that wait in the sidebar since theirs closed.
    pub(crate) fn keeps_no_tab_without(&self, window_id: &str, ids: &[String]) -> bool {
        self.view_tab_ids(window_id, None).iter().all(|id| {
            ids.contains(id) || self.tabs[id].window_id != window_id || self.in_pinned_container(id)
        })
    }

    /// The windows whose last regular tabs are among `ids`, which close with them. None without one window per space.
    pub(crate) fn windows_emptied_by(&self, ids: &[String]) -> Vec<String> {
        if !self.one_window_per_space() {
            return Vec::new();
        }
        let losing: HashSet<&str> = ids
            .iter()
            .filter(|id| !self.in_pinned_container(id))
            .filter_map(|id| self.tabs.get(id))
            .filter(|t| t.peek_of.is_none())
            .map(|t| t.window_id.as_str())
            .collect();
        self.windows
            .values()
            .filter(|w| !w.incognito && !w.is_small() && losing.contains(w.id.as_str()))
            .filter(|w| self.keeps_no_tab_without(&w.id, ids))
            .map(|w| w.id.clone())
            .collect()
    }

    /// Windows holding several spaces' tabs become one window for each. Nothing happens with the setting off.
    pub(crate) fn split_mixed_windows(&mut self) {
        for window in self.part_mixed_windows() {
            self.show_something(&window);
        }
    }

    /// Each main window keeps its own space's tabs. The others go to their space's window, or to a new one behind if
    /// it has none: the new windows, still to show a tab. Pins that aren't open, and blank tabs, don't open a window.
    pub(crate) fn part_mixed_windows(&mut self) -> Vec<String> {
        let mut opened = Vec::new();
        if !self.one_window_per_space() {
            return opened;
        }
        let main: Vec<(String, String)> = self
            .window_order
            .iter()
            .filter_map(|id| self.windows.get(id))
            .filter(|w| !w.incognito && !w.is_small())
            .map(|w| (w.id.clone(), w.space_id.clone()))
            .collect();
        for (from, own) in main {
            let mut leaving: IndexMap<String, Vec<String>> = IndexMap::new();
            for id in self.window_tab_ids(&from) {
                let space = &self.tabs[&id].space_id;
                if *space != own {
                    leaving.entry(space.clone()).or_default().push(id);
                }
            }
            for (space, ids) in leaving {
                let open = ids
                    .iter()
                    .any(|id| !self.tabs[id].url.is_empty() && !self.put_away(id, &from));
                let target = match self.main_window_for(Some(&space)) {
                    None if open => {
                        let id = self.uncounted(|b| b.open_window_on(&space, true));
                        if let Some(shown) = self.windows[&from].active_tab_ids.get(&space).cloned()
                        {
                            self.windows[&id].active_tab_ids.insert(space, shown);
                        }
                        opened.push(id.clone());
                        id
                    }
                    found => found.unwrap_or_default(),
                };
                let (blank, moving): (Vec<String>, Vec<String>) = ids.into_iter().partition(|id| {
                    target.is_empty()
                        && self.tabs[id].url.is_empty()
                        && !self.in_pinned_container(id)
                });
                self.remove_tabs(&blank, false);
                for id in moving {
                    self.page_to_window(&id, &target);
                }
            }
            if let Some(w) = self.windows.get_mut(&from) {
                w.active_tab_ids.retain(|space, _| *space == own);
            }
        }
        opened
    }
}
