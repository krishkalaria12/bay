//! Moving tabs in and out of the Essentials, the Pinned section's rows and groups (store/tabTidying.ts `placing`).

use std::collections::{HashMap, HashSet};

use super::Browser;
use super::groups::{leave_groups, order_sections, place_block, sync_group_order};
use super::model::TabList;

/// Where `placing` puts tabs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabPlacement {
    /// An Essential (a pinned tile).
    pub pinned: bool,
    /// A pinned row; `Some(false)` unpins one, `None` keeps a pinned row one.
    pub row: Option<bool>,
    pub before_id: Option<String>,
    pub group_id: Option<String>,
    /// The pinned folder a row goes into (with `row: Some(true)`); none puts it loose.
    pub folder_id: Option<String>,
}

impl Browser {
    pub(crate) fn placing(&mut self, ids: &[String], p: &TabPlacement) {
        let Some(first) = ids.first().and_then(|id| self.tabs.get(id)).cloned() else {
            return;
        };
        // Order the profile's tiles as one strip while keeping the underlying
        // per-Space lists intact. An anchor can belong to a different list.
        let shared = self
            .space_order
            .iter()
            .any(|s| s != &first.space_id && self.shares_favorites(s, &first.space_id));
        if shared && p.pinned {
            let mut tiles = self.profile_favorites(&first.space_id);
            let mut moving: Vec<_> = tiles
                .iter()
                .filter(|id| ids.contains(id))
                .cloned()
                .collect();
            for id in ids {
                if !moving.contains(id)
                    && self
                        .tabs
                        .get(id)
                        .is_some_and(|t| t.space_id == first.space_id)
                {
                    moving.push(id.clone());
                }
            }
            tiles.retain(|id| !moving.contains(id));
            let at = p
                .before_id
                .as_ref()
                .and_then(|before| tiles.iter().position(|id| id == before))
                .unwrap_or(tiles.len());
            tiles.splice(at..at, moving);
            self.remember_favorite_order(&tiles);
        }
        let Some(w) = self.list_of_tab(&first.id) else {
            return;
        };
        let order: HashMap<&String, usize> = w
            .tab_ids
            .iter()
            .enumerate()
            .map(|(i, id)| (id, i))
            .collect();
        // The shared order is already recorded. Edit only this list here.
        let moves = |id: &String| {
            order.contains_key(id)
                && self
                    .tabs
                    .get(id)
                    .is_some_and(|t| t.space_id == first.space_id)
        };
        let mut moving: Vec<String> = Vec::new();
        for id in ids {
            if moves(id) && !moving.contains(id) {
                moving.push(id.clone());
            }
        }
        moving.sort_by_key(|id| order[id]);
        if moving.is_empty() {
            return;
        }
        let target = (!p.pinned && p.row != Some(true))
            .then(|| p.group_id.as_ref().and_then(|g| self.groups.get(g)))
            .flatten()
            .cloned();
        if target
            .as_ref()
            .is_some_and(|t| t.space_id != first.space_id)
        {
            return;
        }
        let folder = (!p.pinned && p.row == Some(true))
            .then(|| {
                p.folder_id
                    .as_ref()
                    .and_then(|f| self.pinned_folders.get(f))
            })
            .flatten()
            .cloned();
        if p.folder_id.is_some()
            && p.row == Some(true)
            && folder.as_ref().is_none_or(|f| f.space_id != first.space_id)
        {
            return;
        }
        let moving_set: HashSet<String> = moving.iter().cloned().collect();
        let tidy_setting = self.settings.flag("tidyTabTitles") == Some(true);
        for id in &moving {
            let t = &self.tabs[id];
            // A tab into a group leaves the Pinned section; one placed with no word on it keeps its row.
            let row = !p.pinned && target.is_none() && p.row.unwrap_or(t.is_row());
            let folder_id = match (row, p.row) {
                (false, _) => None,
                (true, Some(true)) => folder.as_ref().map(|f| f.id.clone()),
                (true, _) => t.folder_id.clone(),
            };
            if t.pinned == p.pinned && t.is_row() == row && t.folder_id == folder_id {
                continue;
            }
            let pinned_url = if p.pinned || row {
                if t.pinned_page() {
                    t.pinned_url.clone()
                } else {
                    (!t.url.is_empty()).then(|| t.url.clone())
                }
            } else {
                None
            };
            // A tab becoming a pinned row takes a tidied title, with the setting on.
            let tidy = tidy_setting && row && !t.is_row() && t.custom_title.is_none();
            let tidied = tidy
                .then(|| super::names::tidy_tab_title(&t.title, &t.url))
                .flatten()
                .filter(|short| *short != t.title);
            let t = &mut self.tabs[id];
            if tidied.is_some() {
                t.custom_title = tidied;
            }
            if !p.pinned {
                t.favorite_order = None;
            }
            t.pinned = p.pinned;
            t.pinned_url = pinned_url;
            t.pinned_row = row.then_some(true);
            t.folder_id = folder_id;
        }
        let mut rest: Vec<String> = w
            .tab_ids
            .iter()
            .filter(|id| !moving_set.contains(*id))
            .cloned()
            .collect();
        let after_last = |test: &dyn Fn(&String) -> bool| {
            rest.iter()
                .enumerate()
                .fold(0, |last, (i, id)| if test(id) { i + 1 } else { last })
        };
        let at = if let Some(before) = p
            .before_id
            .as_ref()
            .and_then(|b| rest.iter().position(|id| id == b))
        {
            before
        } else if let Some(target) = &target {
            match target.tab_ids.iter().rfind(|id| !moving_set.contains(*id)) {
                Some(last) => rest.iter().position(|id| id == last).map_or(0, |i| i + 1),
                None => order
                    .get(&target.tab_ids[0])
                    .copied()
                    .unwrap_or(0)
                    .min(rest.len()),
            }
        } else if let Some(folder) = &folder {
            let subtree: HashSet<String> =
                self.folder_tab_ids(&folder.id, true).into_iter().collect();
            if subtree.iter().any(|id| !moving_set.contains(id)) {
                after_last(&|id| subtree.contains(id))
            } else {
                match self
                    .folder_insertion_before_id(&folder.id, &moving)
                    .and_then(|a| rest.iter().position(|id| *id == a))
                {
                    Some(at) => at,
                    None => after_last(&|id| self.tabs.get(id).is_some_and(|t| t.pinned_page())),
                }
            }
        } else if p.pinned {
            after_last(&|id| self.tabs.get(id).is_some_and(|t| t.pinned))
        } else if p.row == Some(true) {
            after_last(&|id| self.tabs.get(id).is_some_and(|t| t.pinned_page()))
        } else {
            rest.len()
        };
        rest.splice(at..at, moving.iter().cloned());

        leave_groups(&mut self.groups, &moving_set);
        if let Some(target) = &target {
            let members: HashSet<&String> = target.tab_ids.iter().chain(&moving).collect();
            let mut joined = target.clone();
            joined.tab_ids = rest
                .iter()
                .filter(|id| members.contains(id))
                .cloned()
                .collect();
            self.groups.insert(target.id.clone(), joined);
        }
        let mut tab_ids = rest;
        for g in self.groups.values() {
            if g.tab_ids.len() <= 1 || !g.tab_ids.iter().any(|id| order.contains_key(id)) {
                continue;
            }
            let member_set: HashSet<&str> = g.tab_ids.iter().map(String::as_str).collect();
            let mut first = None;
            let mut last = 0usize;
            let mut count = 0usize;
            for (i, id) in tab_ids.iter().enumerate() {
                if member_set.contains(id.as_str()) {
                    if first.is_none() {
                        first = Some(i);
                    }
                    last = i;
                    count += 1;
                }
            }
            if let Some(first) = first
                && last - first + 1 != count
            {
                let block: Vec<String> = tab_ids
                    .iter()
                    .filter(|id| member_set.contains(id.as_str()))
                    .cloned()
                    .collect();
                tab_ids = place_block(&tab_ids, &block, None);
            }
        }
        let tab_ids = order_sections(&tab_ids, &self.tabs, &self.groups, &self.pinned_folders);
        let list = TabList {
            key: w.key,
            tab_ids,
        };
        sync_group_order(&mut self.groups, &list);
        self.set_list(list);
    }

    /// Pins the tabs as Essentials, or unpins them to the top of the list, below anything pinned.
    pub fn pin_tabs(&mut self, ids: &[String], pinned: bool) {
        let Some(w) = ids.first().and_then(|id| self.list_of_tab(id)) else {
            return;
        };
        let before_id = if pinned {
            None
        } else {
            w.tab_ids
                .iter()
                .find(|id| !self.in_pinned_container(id) && !ids.contains(id))
                .cloned()
        };
        self.placing(
            ids,
            &TabPlacement {
                pinned,
                before_id,
                ..Default::default()
            },
        );
    }

    /// Pins the tabs (and their splits) as rows of the Pinned section, or unpins them to the top of the list.
    pub fn pin_rows(&mut self, ids: &[String], pinned: bool) {
        let Some(w) = ids.first().and_then(|id| self.list_of_tab(id)) else {
            return;
        };
        let rows = self.with_split_panes(ids);
        let before_id = if pinned {
            None
        } else {
            w.tab_ids
                .iter()
                .find(|id| !self.in_pinned_container(id) && !rows.contains(id))
                .cloned()
        };
        self.placing(
            &rows,
            &TabPlacement {
                pinned: false,
                row: Some(pinned),
                before_id,
                group_id: None,
                folder_id: None,
            },
        );
    }
}
