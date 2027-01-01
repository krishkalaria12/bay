//! Tab groups: making, joining, closing and keeping them together in their list (store/groups.ts and the group
//! parts of store/tabTidying.ts).

use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;

use super::model::{TabList, is_incognito_space, snapshot_tab};
use super::tracked_map::TrackedMap;
use super::{Browser, DELETED_GROUP_MS, MAX_CLOSED_GROUPS, NewTab, keep_last};
use crate::model::{ClosedGroup, ClosedGroupRef, PinnedFolder, Tab, TabGroup};
use crate::number::JsNumber;

/// What `update_group` changes.
#[derive(Clone, Debug, Default)]
pub struct GroupPatch {
    pub name: Option<String>,
    pub icon: Option<Option<String>>,
    pub color: Option<Option<String>>,
    pub collapsed: Option<bool>,
    pub pinned: Option<bool>,
}

/// The groups' members, in the list's order.
pub(crate) fn sync_group_order(groups: &mut TrackedMap<TabGroup>, list: &TabList) {
    sync_group_order_ids(groups, &list.tab_ids);
}

/// The groups' members, in `tab_ids`'s order.
pub(crate) fn sync_group_order_ids(groups: &mut TrackedMap<TabGroup>, tab_ids: &[String]) {
    if groups.is_empty() || tab_ids.is_empty() {
        return;
    }
    let total_members: usize = groups.values().map(|g| g.tab_ids.len()).sum();
    if total_members == 0 {
        return;
    }
    // When group members are a small fraction of the list, index only member IDs so the lookup
    // table stays tiny instead of hashing every ungrouped tab in a 3,000-tab space.
    let pos: HashMap<&str, usize> = if total_members * 2 < tab_ids.len() {
        let mut m: HashMap<&str, usize> = HashMap::with_capacity(total_members);
        for g in groups.values() {
            for id in &g.tab_ids {
                m.insert(id.as_str(), usize::MAX);
            }
        }
        for (i, id) in tab_ids.iter().enumerate() {
            if let Some(slot) = m.get_mut(id.as_str()) {
                *slot = i;
            }
        }
        m.retain(|_, p| *p != usize::MAX);
        m
    } else {
        tab_ids
            .iter()
            .enumerate()
            .map(|(i, id)| (id.as_str(), i))
            .collect()
    };
    if pos.is_empty() {
        return;
    }
    // Scan immutably first so untouched groups are never cloned into the undo log.
    let mut updates: Vec<(String, Vec<String>)> = Vec::new();
    for (gid, g) in groups.iter() {
        let mut any_in_list = false;
        let mut all_in_list = true;
        let mut prev_pos: Option<usize> = None;
        let mut strictly_increasing = true;
        for id in &g.tab_ids {
            if let Some(&p) = pos.get(id.as_str()) {
                any_in_list = true;
                if prev_pos.is_some_and(|prev| p <= prev) {
                    strictly_increasing = false;
                }
                prev_pos = Some(p);
            } else {
                all_in_list = false;
            }
        }
        if !any_in_list || (all_in_list && strictly_increasing) {
            continue;
        }
        let mut ordered: Vec<(usize, String)> = g
            .tab_ids
            .iter()
            .filter_map(|id| pos.get(id.as_str()).map(|&p| (p, id.clone())))
            .collect();
        ordered.sort_unstable_by_key(|(p, _)| *p);
        ordered.dedup_by_key(|(p, _)| *p);
        updates.push((gid.clone(), ordered.into_iter().map(|(_, id)| id).collect()));
    }
    for (gid, new_ids) in updates {
        if let Some(g) = groups.get_mut(&gid) {
            g.tab_ids = new_ids;
        }
    }
}

/// The Essentials, the pinned rows (each folder's together), the pinned groups, then the rest.
pub(crate) fn order_sections(
    ids: &[String],
    tabs: &IndexMap<String, Tab>,
    groups: &IndexMap<String, TabGroup>,
    folders: &IndexMap<String, PinnedFolder>,
) -> Vec<String> {
    let mut out = ids.to_vec();
    order_sections_in_place(&mut out, tabs, groups, folders);
    out
}

/// In-place `order_sections` with a zero-allocation fast path when `ids` is already ordered.
pub(crate) fn order_sections_in_place(
    ids: &mut [String],
    tabs: &IndexMap<String, Tab>,
    groups: &IndexMap<String, TabGroup>,
    folders: &IndexMap<String, PinnedFolder>,
) {
    let has_pinned_group = groups.values().any(|g| g.pinned);
    let pinned_group: HashSet<&str> = if has_pinned_group {
        groups
            .values()
            .filter(|g| g.pinned)
            .flat_map(|g| g.tab_ids.iter().map(String::as_str))
            .collect()
    } else {
        HashSet::new()
    };
    let rank = |id: &String| -> u8 {
        match tabs.get(id) {
            Some(t) if t.pinned => 0,
            Some(t) if t.is_row() => 1,
            _ if !pinned_group.is_empty() && pinned_group.contains(id.as_str()) => 2,
            _ => 3,
        }
    };
    let mut already_sorted = true;
    let mut prev = 0u8;
    let mut folder_span: Option<(usize, usize)> = None;
    for (i, id) in ids.iter().enumerate() {
        let (r, has_folder) = match tabs.get(id) {
            Some(t) if t.pinned => (0, t.is_row() && t.folder_id.is_some()),
            Some(t) if t.is_row() => (1, t.folder_id.is_some()),
            _ if !pinned_group.is_empty() && pinned_group.contains(id.as_str()) => (2, false),
            _ => (3, false),
        };
        if r < prev {
            already_sorted = false;
        }
        prev = r;
        if has_folder {
            folder_span = Some(match folder_span {
                Some((first, _)) => (first, i),
                None => (i, i),
            });
        }
    }
    if !already_sorted {
        ids.sort_by_key(rank);
        // Recompute folder span after sorting, or pass the whole slice when sorted changed order.
        if folder_span.is_some() {
            folder_span = Some((0, ids.len() - 1));
        }
    }
    let Some((first, last)) = folder_span else {
        return;
    };
    if first == last {
        return;
    }
    let slice = &ids[first..=last];
    match place_folders_order(slice, tabs, folders) {
        Ok(None) => {}
        Ok(Some(order)) => {
            let mut slots: Vec<Option<String>> =
                ids[first..=last].iter().cloned().map(Some).collect();
            for (dst, src) in (first..=last).zip(order) {
                ids[dst] = slots[src].take().expect("valid permutation index");
            }
        }
        Err(()) => {
            let fixed = place_folders_fallback(slice, tabs, folders);
            ids[first..=last].clone_from_slice(&fixed);
        }
    }
}

enum FolderSlot {
    Item(usize),
    Child(usize),
}

fn emit_folder_level<'a>(
    items: &[usize],
    depth: usize,
    tab_paths: &[Option<usize>],
    paths: &[Vec<&'a str>],
    out: &mut Vec<usize>,
) {
    let mut slots: Vec<FolderSlot> = Vec::with_capacity(items.len());
    let mut child_idx_by_folder: HashMap<&'a str, usize> = HashMap::new();
    let mut children: Vec<Vec<usize>> = Vec::new();
    for &item in items {
        let folder_at_depth = tab_paths[item].and_then(|pid| paths[pid].get(depth).copied());
        match folder_at_depth {
            None => slots.push(FolderSlot::Item(item)),
            Some(fid) => {
                if let Some(&cidx) = child_idx_by_folder.get(fid) {
                    children[cidx].push(item);
                } else {
                    let cidx = children.len();
                    child_idx_by_folder.insert(fid, cidx);
                    children.push(vec![item]);
                    slots.push(FolderSlot::Child(cidx));
                }
            }
        }
    }
    for slot in slots {
        match slot {
            FolderSlot::Item(item) => out.push(item),
            FolderSlot::Child(cidx) => {
                let child = &children[cidx];
                if child.len() == 1
                    || !child.iter().any(|&item| {
                        tab_paths[item].is_some_and(|pid| paths[pid].len() > depth + 1)
                    })
                {
                    out.extend_from_slice(child);
                } else {
                    emit_folder_level(child, depth + 1, tab_paths, paths, out);
                }
            }
        }
    }
}

fn place_folders_fallback(
    ids: &[String],
    tabs: &IndexMap<String, Tab>,
    folders: &IndexMap<String, PinnedFolder>,
) -> Vec<String> {
    let mut blocks: IndexMap<String, (usize, HashSet<String>)> = IndexMap::new();
    for id in ids {
        let Some(tab) = tabs.get(id) else {
            continue;
        };
        let Some(folder) = tab.folder_id.as_ref().filter(|_| tab.is_row()) else {
            continue;
        };
        let mut path: Vec<String> = Vec::new();
        let mut at = Some(folder.clone());
        while let Some(f) = at.take().filter(|f| !path.contains(f)) {
            let parent = folders.get(&f).and_then(|x| x.parent_id.clone());
            at = parent.filter(|p| folders.get(p).is_some_and(|x| x.space_id == tab.space_id));
            path.insert(0, f);
        }
        for (depth, folder_id) in path.into_iter().enumerate() {
            blocks
                .entry(folder_id)
                .or_insert_with(|| (depth, HashSet::new()))
                .1
                .insert(id.clone());
        }
    }
    let mut ordered: Vec<&(usize, HashSet<String>)> = blocks.values().collect();
    ordered.sort_by_key(|(depth, _)| *depth);
    let mut out = ids.to_vec();
    for (_, members) in ordered {
        let block: Vec<String> = out
            .iter()
            .filter(|id| members.contains(*id))
            .cloned()
            .collect();
        out = place_block(&out, &block, None);
    }
    out
}

/// Computes the permutation of `ids` that keeps each folder's rows together in O(T + F).
/// Returns `Ok(None)` if no reordering is needed, `Ok(Some(order))` for an acyclic folder tree,
/// or `Err(())` if a corrupt parent cycle requires the legacy fallback.
fn place_folders_order(
    ids: &[String],
    tabs: &IndexMap<String, Tab>,
    folders: &IndexMap<String, PinnedFolder>,
) -> Result<Option<Vec<usize>>, ()> {
    if ids.len() <= 1 {
        return Ok(None);
    }
    let mut tab_paths: Vec<Option<usize>> = vec![None; ids.len()];
    let mut path_cache: HashMap<(&str, &str), usize> = HashMap::new();
    let mut paths: Vec<Vec<&str>> = Vec::new();
    let mut any_folder_tab = false;
    for (idx, id) in ids.iter().enumerate() {
        let Some(tab) = tabs.get(id) else {
            continue;
        };
        let Some(folder) = tab.folder_id.as_deref().filter(|_| tab.is_row()) else {
            continue;
        };
        any_folder_tab = true;
        let cache_key = (folder, tab.space_id.as_str());
        let pid = if let Some(&pid) = path_cache.get(&cache_key) {
            pid
        } else {
            let mut path: Vec<&str> = Vec::new();
            let mut at = Some(folder);
            while let Some(f) = at.take() {
                if path.contains(&f) {
                    return Err(());
                }
                let parent = folders
                    .get(f)
                    .and_then(|x| x.parent_id.as_deref())
                    .filter(|p| folders.get(*p).is_some_and(|x| x.space_id == tab.space_id));
                at = parent;
                path.push(f);
            }
            path.reverse();
            let pid = paths.len();
            paths.push(path);
            path_cache.insert(cache_key, pid);
            pid
        };
        tab_paths[idx] = Some(pid);
    }
    if !any_folder_tab {
        return Ok(None);
    }
    let root_items: Vec<usize> = (0..ids.len()).collect();
    let mut order = Vec::with_capacity(ids.len());
    emit_folder_level(&root_items, 0, &tab_paths, &paths, &mut order);
    if order.iter().enumerate().all(|(i, &idx)| i == idx) {
        return Ok(None);
    }
    Ok(Some(order))
}

/// Keeps each folder's rows together, its own rows free to sit before and after its child folders.
pub(crate) fn place_folders(
    ids: &[String],
    tabs: &IndexMap<String, Tab>,
    folders: &IndexMap<String, PinnedFolder>,
) -> Vec<String> {
    match place_folders_order(ids, tabs, folders) {
        Ok(None) => ids.to_vec(),
        Ok(Some(order)) => order.into_iter().map(|i| ids[i].clone()).collect(),
        Err(()) => place_folders_fallback(ids, tabs, folders),
    }
}

/// The block together, where its first tab in the list is, or where `anchor` is.
pub(crate) fn place_block(
    tab_ids: &[String],
    block: &[String],
    anchor: Option<&str>,
) -> Vec<String> {
    let members: HashSet<&String> = block.iter().collect();
    let at = anchor
        .and_then(|a| tab_ids.iter().position(|id| id == a))
        .or_else(|| tab_ids.iter().position(|id| members.contains(id)));
    // Without a place, the TypeScript's slice(0, -1): all but the last.
    let end = at.unwrap_or(tab_ids.len().saturating_sub(1));
    let mut rest: Vec<String> = tab_ids
        .iter()
        .filter(|id| !members.contains(id))
        .cloned()
        .collect();
    let before = tab_ids[..end]
        .iter()
        .filter(|id| !members.contains(id))
        .count();
    rest.splice(before..before, block.iter().cloned());
    rest
}

/// The tabs leave their groups; a group left empty goes, as does a group made for a link left with one tab.
pub(crate) fn leave_groups(groups: &mut TrackedMap<TabGroup>, ids: &HashSet<String>) {
    if groups.is_empty() || ids.is_empty() {
        return;
    }
    let affected: Vec<String> = groups
        .iter()
        .filter(|(_, g)| g.tab_ids.iter().any(|id| ids.contains(id)))
        .map(|(gid, _)| gid.clone())
        .collect();
    for gid in affected {
        let drop_group = groups.get(&gid).is_some_and(|g| {
            let kept = g.tab_ids.iter().filter(|id| !ids.contains(*id)).count();
            kept <= usize::from(g.auto_ungroup == Some(true))
        });
        if drop_group {
            groups.remove_discard(&gid);
        } else if let Some(g) = groups.get_mut(&gid) {
            g.tab_ids.retain(|id| !ids.contains(id));
        }
    }
}

/// The deleted groups that can still be brought back.
pub(crate) fn kept_deleted_groups(list: &mut Vec<ClosedGroup>, now: f64) {
    list.retain(|c| now - c.closed_at.0 < DELETED_GROUP_MS);
}

#[derive(Default)]
pub(crate) struct GroupOptions {
    pub name: Option<String>,
    pub pinned: bool,
    pub auto_ungroup: bool,
    pub pinned_opener_id: Option<String>,
    pub in_order: bool,
}

impl Browser {
    /// The first group (in the map's order) holding the tab.
    pub fn group_of(&self, tab_id: &str) -> Option<&TabGroup> {
        self.groups
            .values()
            .find(|g| g.tab_ids.iter().any(|id| id == tab_id))
    }

    /// The group gathering the links a pinned tab opened behind.
    pub(crate) fn pinned_child_group(&self, opener_id: &str, space_id: &str) -> Option<&TabGroup> {
        self.groups.values().find(|g| {
            g.pinned_opener_id.as_deref() == Some(opener_id)
                && g.space_id == space_id
                && !g.tab_ids.is_empty()
        })
    }

    /// A name the person gave, else one from the tabs' titles.
    pub fn group_label(&self, g: &TabGroup) -> String {
        if !g.name.is_empty() {
            return g.name.clone();
        }
        let members: Vec<&Tab> = g
            .tab_ids
            .iter()
            .filter_map(|id| self.tabs.get(id))
            .filter(|t| !t.url.is_empty())
            .collect();
        let name = super::names::auto_group_name(&members);
        if name.is_empty() {
            "New Group".to_owned()
        } else {
            name
        }
    }

    pub fn create_group(
        &mut self,
        tab_ids: &[String],
        name: Option<&str>,
        icon: Option<String>,
        color: Option<String>,
    ) -> Option<String> {
        let tabs: Vec<&Tab> = tab_ids
            .iter()
            .filter_map(|id| self.tabs.get(id))
            .filter(|t| !t.pinned_page())
            .collect();
        let first = *tabs.first()?;
        let list = self.list_of_tab(&first.id)?;
        if tabs.iter().any(|t| t.space_id != first.space_id) {
            return None;
        }
        let members: HashSet<String> = tabs.iter().map(|t| t.id.clone()).collect();
        let block: Vec<String> = list
            .tab_ids
            .iter()
            .filter(|id| members.contains(*id))
            .cloned()
            .collect();
        let window = TabList {
            key: list.key,
            tab_ids: place_block(&list.tab_ids, &block, None),
        };
        let group = TabGroup {
            id: self.new_id("g"),
            space_id: first.space_id.clone(),
            name: name.unwrap_or_default().to_owned(),
            icon,
            color,
            collapsed: false,
            pinned: false,
            tab_ids: window
                .tab_ids
                .iter()
                .filter(|id| members.contains(*id))
                .cloned()
                .collect(),
            created_at: JsNumber(self.now()),
            auto_ungroup: None,
            pinned_opener_id: None,
            extra: Default::default(),
        };
        let id = group.id.clone();
        leave_groups(&mut self.groups, &members);
        self.groups.insert(id.clone(), group);
        self.set_list(window);
        Some(id)
    }

    pub fn update_group(&mut self, id: &str, patch: GroupPatch) {
        let Some(g) = self.groups.get_mut(id) else {
            return;
        };
        let was_pinned = g.pinned;
        if let Some(name) = patch.name {
            g.name = name;
        }
        if let Some(icon) = patch.icon {
            g.icon = icon;
        }
        if let Some(color) = patch.color {
            g.color = color;
        }
        if let Some(collapsed) = patch.collapsed {
            g.collapsed = collapsed;
        }
        if let Some(pinned) = patch.pinned {
            g.pinned = pinned;
        }
        let first = g.tab_ids.first().cloned();
        if patch.pinned.is_none_or(|p| p == was_pinned) {
            return;
        }
        let Some(list) = first.and_then(|f| self.list_of_tab(&f)) else {
            return;
        };
        let next = TabList {
            tab_ids: order_sections(
                &list.tab_ids,
                &self.tabs,
                &self.groups,
                &self.pinned_folders,
            ),
            key: list.key,
        };
        sync_group_order(&mut self.groups, &next);
        self.set_list(next);
    }

    pub fn add_tabs_to_group(&mut self, group_id: &str, tab_ids: &[String]) {
        let Some(group) = self.groups.get(group_id) else {
            return;
        };
        let adding: Vec<String> = tab_ids
            .iter()
            .filter(|id| {
                self.tabs.get(*id).is_some_and(|t| {
                    !t.pinned_page() && t.space_id == group.space_id && !group.tab_ids.contains(id)
                })
            })
            .cloned()
            .collect();
        let Some(list) = adding.first().and_then(|id| self.list_of_tab(id)) else {
            return;
        };
        let mut members = group.tab_ids.clone();
        members.extend(adding.iter().cloned());
        let window = TabList {
            tab_ids: place_block(&list.tab_ids, &members, None),
            key: list.key,
        };
        // None of them is in this group, so it stays as it is while they leave theirs.
        leave_groups(&mut self.groups, &adding.into_iter().collect());
        if let Some(group) = self.groups.get_mut(group_id) {
            group.tab_ids = members;
        }
        self.set_list(window);
    }

    pub fn remove_tabs_from_group(&mut self, tab_ids: &[String]) {
        let leaving: HashSet<&String> = tab_ids.iter().collect();
        let ids: Vec<String> = self.groups.keys().cloned().collect();
        for gid in ids {
            let g = &self.groups[&gid];
            let kept: Vec<String> = g
                .tab_ids
                .iter()
                .filter(|id| !leaving.contains(id))
                .cloned()
                .collect();
            if kept.len() == g.tab_ids.len() {
                continue;
            }
            let list = g.tab_ids.first().and_then(|f| self.list_of_tab(f));
            let (Some(list), Some(last)) = (list, kept.last().cloned()) else {
                self.groups.shift_remove(&gid);
                continue;
            };
            let out: Vec<String> = g
                .tab_ids
                .iter()
                .filter(|id| leaving.contains(id))
                .cloned()
                .collect();
            let mut order: Vec<String> = list
                .tab_ids
                .into_iter()
                .filter(|id| !out.contains(id))
                .collect();
            let at = order.iter().position(|id| *id == last).map_or(0, |i| i + 1);
            order.splice(at..at, out);
            self.set_list(TabList {
                key: list.key,
                tab_ids: order,
            });
            if let Some(g) = self.groups.get_mut(&gid) {
                g.tab_ids = kept;
            }
        }
    }

    /// Groups the tabs (pinned unless asked otherwise); `in_order`: the group takes the first tab's place, its tabs in
    /// the order given (a tab dropped on another). The windows that had them selected select nothing.
    pub fn group_tabs(
        &mut self,
        ids: &[String],
        pinned: bool,
        name: Option<&str>,
        in_order: bool,
    ) -> Option<String> {
        let id = self.with_group(
            ids,
            GroupOptions {
                name: name.map(str::to_owned),
                pinned,
                in_order,
                ..Default::default()
            },
        )?;
        for selected in self.selection.values_mut() {
            if selected.iter().any(|t| ids.contains(t)) {
                selected.clear();
            }
        }
        Some(id)
    }

    pub fn ungroup(&mut self, group_id: &str) {
        self.groups.shift_remove(group_id);
    }

    pub fn close_group(&mut self, group_id: &str) {
        self.closing_group(group_id, false);
    }

    pub fn delete_group(&mut self, group_id: &str) {
        self.closing_group(group_id, true);
    }

    /// A group of these tabs in their list, made in place.
    pub(crate) fn with_group(&mut self, ids: &[String], o: GroupOptions) -> Option<String> {
        let tabs: Vec<&Tab> = ids
            .iter()
            .filter_map(|id| self.tabs.get(id))
            .filter(|t| !t.pinned_page())
            .collect();
        let first = *tabs.first()?;
        let w = self.list_of_tab(&first.id)?;
        if tabs
            .iter()
            .any(|t| t.space_id != first.space_id || !w.tab_ids.contains(&t.id))
        {
            return None;
        }
        let members: HashSet<String> = tabs.iter().map(|t| t.id.clone()).collect();
        let ordered: Vec<String> = if o.in_order {
            tabs.iter().map(|t| t.id.clone()).collect()
        } else {
            w.tab_ids
                .iter()
                .filter(|id| members.contains(*id))
                .cloned()
                .collect()
        };
        let anchor = o.in_order.then(|| first.id.clone());
        let tab_ids = place_block(&w.tab_ids, &ordered, anchor.as_deref());
        let group = TabGroup {
            id: self.new_id("g"),
            space_id: first.space_id.clone(),
            name: o.name.unwrap_or_default(),
            icon: None,
            color: None,
            collapsed: false,
            pinned: o.pinned,
            tab_ids: tab_ids
                .iter()
                .filter(|id| members.contains(*id))
                .cloned()
                .collect(),
            created_at: JsNumber(self.now()),
            auto_ungroup: o.auto_ungroup.then_some(true),
            pinned_opener_id: o.pinned_opener_id,
            extra: Default::default(),
        };
        let id = group.id.clone();
        leave_groups(&mut self.groups, &members);
        self.groups.insert(id.clone(), group);
        let list = TabList {
            tab_ids: order_sections(&tab_ids, &self.tabs, &self.groups, &self.pinned_folders),
            key: w.key,
        };
        sync_group_order(&mut self.groups, &list);
        self.set_list(list);
        Some(id)
    }

    /// A link joining its opener's group opens the group, so the tab is seen.
    pub(crate) fn join_group(&mut self, w: &TabList, group_id: &str, tab_id: &str) {
        let Some(group) = self.groups.get(group_id) else {
            return;
        };
        let mut members = group.tab_ids.clone();
        members.push(tab_id.to_owned());
        let block: Vec<String> = w
            .tab_ids
            .iter()
            .filter(|id| members.contains(id))
            .cloned()
            .collect();
        let list = TabList {
            key: w.key.clone(),
            tab_ids: place_block(&w.tab_ids, &block, None),
        };
        if let Some(group) = self.groups.get_mut(group_id) {
            group.collapsed = false;
            group.tab_ids = list
                .tab_ids
                .iter()
                .filter(|id| members.contains(id))
                .cloned()
                .collect();
        }
        self.set_list(list);
    }

    /// A tab opened from a link joins its opener's group, as in Chrome; opened behind from an ungrouped tab it starts
    /// one with it when the setting is on. A pinned tab's links opened behind gather in a group of their own, below
    /// the pinned tabs, as in Dia.
    pub(crate) fn group_with_opener(&mut self, tab_id: &str, opener_id: &str, background: bool) {
        let (Some(tab), Some(opener)) = (self.tabs.get(tab_id), self.tabs.get(opener_id)) else {
            return;
        };
        let space_id = tab.space_id.clone();
        let Some(w) = self.list_of_tab(tab_id) else {
            return;
        };
        if opener.space_id != space_id || !w.tab_ids.iter().any(|id| id == opener_id) {
            return;
        }
        let create = background && self.settings.cmd_click_creates_tab_group();
        if self.in_pinned_container(opener_id) {
            if let Some(gathered) = self
                .pinned_child_group(opener_id, &space_id)
                .map(|g| g.id.clone())
            {
                return self.join_group(&w, &gathered, tab_id);
            }
            if create {
                self.with_group(
                    &[tab_id.to_owned()],
                    GroupOptions {
                        auto_ungroup: true,
                        pinned_opener_id: Some(opener_id.to_owned()),
                        ..Default::default()
                    },
                );
            }
            return;
        }
        if let Some(existing) = self.group_of(opener_id).map(|g| g.id.clone()) {
            return self.join_group(&w, &existing, tab_id);
        }
        if !create {
            return;
        }
        // A split opener brings its other panes: a split is one row, inside or outside the group.
        let mut panes = self
            .splits
            .values()
            .find(|v| v.tab_ids.iter().any(|id| id == opener_id))
            .map_or_else(|| vec![opener_id.to_owned()], |v| v.tab_ids.clone());
        panes.push(tab_id.to_owned());
        self.with_group(
            &panes,
            GroupOptions {
                auto_ungroup: true,
                ..Default::default()
            },
        );
    }

    /// The window a group is in: the frontmost one on its space, else its first tab's page's.
    pub(crate) fn group_window(&self, g: &TabGroup) -> Option<String> {
        self.ui
            .focus_order
            .iter()
            .chain(&self.window_order)
            .find(|id| {
                self.windows
                    .get(*id)
                    .is_some_and(|w| w.space_id == g.space_id)
            })
            .cloned()
            .or_else(|| {
                let first = self.tabs.get(g.tab_ids.first()?)?;
                self.windows
                    .contains_key(&first.window_id)
                    .then(|| first.window_id.clone())
            })
    }

    /// Closes tabs without recording them, a window left without its space's tabs taking a new one.
    pub(crate) fn close_quietly(&mut self, ids: &[String]) {
        self.closing_quietly(ids, &[]);
    }

    /// As `close_quietly`, but the windows in `emptied` close.
    fn closing_quietly(&mut self, ids: &[String], emptied: &[String]) {
        let windows: Vec<String> = self.windows.keys().cloned().collect();
        for w in windows.into_iter().filter(|w| !emptied.contains(w)) {
            let view = self.view_tab_ids(&w, None);
            if !view.is_empty() && view.iter().all(|id| ids.contains(id)) {
                self.with_blank_tab(&w, &NewTab::default());
            }
        }
        self.remove_tabs(ids, false);
        for w in emptied {
            self.close_window(w);
        }
    }

    fn closing_group(&mut self, group_id: &str, deleted: bool) {
        let Some(g) = self.groups.get(group_id).cloned() else {
            return;
        };
        let Some(list) = g.tab_ids.first().and_then(|f| self.list_of_tab(f)) else {
            return;
        };
        let entry = ClosedGroup {
            kind: "group".to_owned(),
            id: self.new_id("cg"),
            group: ClosedGroupRef {
                id: g.id.clone(),
                name: self.group_label(&g),
                icon: g.icon.clone(),
                color: g.color.clone(),
                pinned: g.pinned,
                extra: Default::default(),
            },
            tabs: g
                .tab_ids
                .iter()
                .filter_map(|id| self.tabs.get(id))
                .map(snapshot_tab)
                .collect(),
            window_id: self.group_window(&g).unwrap_or_default(),
            index: JsNumber(
                list.tab_ids
                    .iter()
                    .position(|id| *id == g.tab_ids[0])
                    .map_or(-1.0, |i| i as f64),
            ),
            closed_at: JsNumber(self.now()),
            extra: Default::default(),
        };
        let recordable =
            !is_incognito_space(&g.space_id) && entry.tabs.iter().any(|t| !t.url.is_empty());
        // Closing a group that holds the page on screen shows the tab just above the group, as in Dia; at the top of
        // the list, the one below. Each window that showed one of its tabs, read before the tabs go.
        let above: Vec<(String, Vec<String>, usize)> = self
            .windows
            .values()
            .filter(|w| {
                w.active_tab_ids
                    .get(&g.space_id)
                    .is_some_and(|was| g.tab_ids.contains(was))
            })
            .map(|w| {
                let order: Vec<String> = self
                    .view_tab_ids(&w.id, Some(&g.space_id))
                    .into_iter()
                    .filter(|id| !self.in_pinned_container(id))
                    .collect();
                let at = order.iter().position(|id| *id == g.tab_ids[0]);
                (w.id.clone(), order, at.unwrap_or(usize::MAX))
            })
            .collect();
        let emptied = self.windows_emptied_by(&g.tab_ids);
        self.closing_quietly(&g.tab_ids, &emptied);
        for (window_id, order, at) in above {
            let stays = |id: &&String| {
                self.tabs.get(*id).is_some_and(|t| !t.is_unloaded()) && !g.tab_ids.contains(id)
            };
            // indexOf's -1 makes slice(0, -1) all but the last, and slice(-1) the last.
            let (head, tail) = if at == usize::MAX {
                let split = order.len().saturating_sub(1);
                order.split_at(split)
            } else {
                order.split_at(at)
            };
            let Some(pick) = head
                .iter()
                .rev()
                .find(stays)
                .or_else(|| tail.iter().find(stays))
                .cloned()
            else {
                continue;
            };
            match self.windows.get_mut(&window_id) {
                Some(window) if window.space_id != g.space_id => {
                    window.active_tab_ids.insert(g.space_id.clone(), pick);
                }
                Some(_) => self.activate_in(&pick, Some(&window_id)),
                None => {}
            }
        }
        if !recordable {
            return;
        }
        if deleted {
            let now = self.now();
            kept_deleted_groups(&mut self.deleted_groups, now);
            self.deleted_groups.push(entry);
        } else {
            self.closed_groups.push(entry);
            keep_last(&mut self.closed_groups, MAX_CLOSED_GROUPS);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn mk_row(id: &str, space: &str, folder: Option<&str>) -> (String, Tab) {
        let t: Tab = serde_json::from_value(json!({
            "id": id,
            "windowId": "w1",
            "spaceId": space,
            "url": format!("https://{id}.test"),
            "title": id,
            "pinned": false,
            "pinnedRow": true,
            "folderId": folder,
            "createdAt": 1.0,
            "lastActiveAt": 1.0,
        }))
        .unwrap();
        (id.to_owned(), t)
    }

    fn mk_folder(id: &str, space: &str, parent: Option<&str>) -> (String, PinnedFolder) {
        let f: PinnedFolder = serde_json::from_value(json!({
            "id": id,
            "spaceId": space,
            "name": id,
            "collapsed": false,
            "parentId": parent,
            "createdAt": 1.0,
        }))
        .unwrap();
        (id.to_owned(), f)
    }

    #[test]
    fn place_folders_matches_legacy_for_nested_and_interleaved_rows() {
        let folders: IndexMap<String, PinnedFolder> = [
            mk_folder("f1", "s1", None),
            mk_folder("c1", "s1", Some("f1")),
            mk_folder("c2", "s1", Some("f1")),
            mk_folder("g1", "s1", Some("c1")),
            mk_folder("f2", "s1", None),
        ]
        .into_iter()
        .collect();
        let tabs: IndexMap<String, Tab> = [
            mk_row("r0", "s1", None),
            mk_row("f1_a", "s1", Some("f1")),
            mk_row("r1", "s1", None),
            mk_row("f2_a", "s1", Some("f2")),
            mk_row("g1_a", "s1", Some("g1")),
            mk_row("f1_b", "s1", Some("f1")),
            mk_row("c2_a", "s1", Some("c2")),
            mk_row("c1_a", "s1", Some("c1")),
            mk_row("f2_b", "s1", Some("f2")),
            mk_row("g1_b", "s1", Some("g1")),
            mk_row("c2_b", "s1", Some("c2")),
            mk_row("orphan_a", "s1", Some("missing")),
            mk_row("r2", "s1", None),
            mk_row("orphan_b", "s1", Some("missing")),
        ]
        .into_iter()
        .collect();
        let ids: Vec<String> = tabs.keys().cloned().collect();
        let fast = place_folders(&ids, &tabs, &folders);
        let legacy = place_folders_fallback(&ids, &tabs, &folders);
        assert_eq!(fast, legacy);
        let mut in_place = ids.clone();
        order_sections_in_place(&mut in_place, &tabs, &IndexMap::new(), &folders);
        assert_eq!(in_place, legacy);
    }

    #[test]
    fn place_folders_handles_corrupt_parent_cycle_identically() {
        let folders: IndexMap<String, PinnedFolder> = [
            mk_folder("a", "s1", Some("b")),
            mk_folder("b", "s1", Some("a")),
        ]
        .into_iter()
        .collect();
        let tabs: IndexMap<String, Tab> = [
            mk_row("t1", "s1", Some("a")),
            mk_row("t2", "s1", None),
            mk_row("t3", "s1", Some("b")),
            mk_row("t4", "s1", Some("a")),
        ]
        .into_iter()
        .collect();
        let ids: Vec<String> = tabs.keys().cloned().collect();
        assert_eq!(
            place_folders(&ids, &tabs, &folders),
            place_folders_fallback(&ids, &tabs, &folders)
        );
    }

    #[test]
    fn sync_group_order_ids_orders_and_deduplicates_members() {
        let mut groups: TrackedMap<TabGroup> = [(
            "g1".to_owned(),
            serde_json::from_value(json!({
                "id": "g1",
                "spaceId": "s1",
                "name": "G1",
                "collapsed": false,
                "pinned": false,
                "tabIds": ["t3", "t1", "t3", "missing", "t2"],
                "createdAt": 1.0,
            }))
            .unwrap(),
        )]
        .into_iter()
        .collect();
        let list: Vec<String> = ["t1", "t2", "t3"].into_iter().map(str::to_owned).collect();
        sync_group_order_ids(&mut groups, &list);
        assert_eq!(groups["g1"].tab_ids, vec!["t1", "t2", "t3"]);
    }
}
