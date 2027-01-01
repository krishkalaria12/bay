//! Pinned tabs, folders and groups as sync brings them from the person's other devices (sync/adapters.ts pinnedAdapter):
//! the synced records become the space's, in the synced order, around whatever else its list holds.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;

use super::Browser;
use super::folders::normalize_pinned_folders;
use super::groups::{order_sections, sync_group_order};
use super::model::{TabList, pinned_first};
use crate::model::{PinnedFolder, TabGroup};
use crate::number::JsNumber;

/// A synced pinned tab: its folder or group, its address, names and place.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SyncedPin {
    pub group: Option<String>,
    pub url: String,
    pub custom_title: Option<String>,
    pub custom_icon: Option<String>,
    pub title: String,
    pub position: String,
    /// A row of the Pinned section (not a tile), and its place among all rows.
    pub row: bool,
    pub row_position: Option<String>,
    pub favorite_order: Option<u64>,
}

/// A synced pinned group, or a folder (`folder`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SyncedPinGroup {
    pub name: String,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub position: String,
    pub folder: bool,
    pub parent_id: Option<String>,
    pub before_id: Option<String>,
    pub created_at: Option<f64>,
}

/// A space's pins as the chain has them, and the ones that were removed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SyncedPins {
    pub pins: IndexMap<String, SyncedPin>,
    pub groups: IndexMap<String, SyncedPinGroup>,
    pub gone_pins: Vec<String>,
    pub gone_groups: Vec<String>,
}

fn by_place(a: &str, a_at: &str, b: &str, b_at: &str) -> Ordering {
    a_at.cmp(b_at).then_with(|| a.cmp(b))
}

impl Browser {
    /// Makes the space's pins the synced ones. False when the space is gone.
    pub fn apply_synced_pins(&mut self, space_id: &str, synced: &SyncedPins) -> bool {
        if !self.spaces.contains_key(space_id) {
            return false;
        }
        let mut group_order: Vec<(&String, &str)> = synced
            .groups
            .iter()
            .map(|(id, g)| (id, g.position.as_str()))
            .collect();
        group_order.sort_by(|(a, a_at), (b, b_at)| by_place(a, a_at, b, b_at));
        let group_order: Vec<&String> = group_order.into_iter().map(|(id, _)| id).collect();
        // Partition synced pins into loose tiles and per-group buckets in one O(P) pass.
        let mut tile_ids: Vec<(&String, &str)> = Vec::new();
        let mut grouped_ids: HashMap<&String, Vec<(&String, &str)>> =
            HashMap::with_capacity(group_order.len());
        for g in &group_order {
            grouped_ids.insert(*g, Vec::new());
        }
        for (id, pin) in &synced.pins {
            if let Some(group_id) = pin.group.as_ref()
                && let Some(bucket) = grouped_ids.get_mut(group_id)
            {
                bucket.push((id, pin.position.as_str()));
            } else {
                tile_ids.push((id, pin.position.as_str()));
            }
        }
        tile_ids.sort_by(|(a, a_at), (b, b_at)| by_place(a, a_at, b, b_at));
        let tile_order: Vec<String> = tile_ids.into_iter().map(|(id, _)| id.clone()).collect();
        let members: HashMap<&String, Vec<String>> = grouped_ids
            .into_iter()
            .map(|(g, mut ids)| {
                ids.sort_by(|(a, a_at), (b, b_at)| by_place(a, a_at, b, b_at));
                (g, ids.into_iter().map(|(id, _)| id.clone()).collect())
            })
            .collect();

        self.drop_synced_pins(space_id, &synced.gone_pins);
        for id in &synced.gone_groups {
            if self.groups.get(id).is_some_and(|g| g.space_id == space_id) {
                self.groups.shift_remove(id);
            }
            if self
                .pinned_folders
                .get(id)
                .is_some_and(|f| f.space_id == space_id)
            {
                self.pinned_folders.shift_remove(id);
            }
        }
        // A space move keeps the pin's id. Move its existing page and list ownership before rebuilding groups,
        // since leaving a source group can remove it. Receiving another space's tombstone must not undo this move.
        let moved_windows: Vec<String> = self
            .windows
            .values()
            .filter(|w| {
                w.space_id != space_id
                    && w.active_tab_ids
                        .get(&w.space_id)
                        .is_some_and(|id| synced.pins.contains_key(id))
            })
            .map(|w| w.id.clone())
            .collect();
        for id in synced.pins.keys() {
            if self.tabs.get(id).is_some_and(|t| t.space_id != space_id) {
                self.relocate_tab_to_space(id, space_id);
            }
        }
        self.take_synced_groups(space_id, synced, &group_order);
        let added = self.take_synced_tabs(space_id, &synced.pins);

        let in_group: HashSet<&String> = members.values().flatten().collect();
        let tabs = &self.tabs;
        for g in self.groups.values_mut().filter(|g| g.space_id == space_id) {
            g.tab_ids = match members.get(&g.id).filter(|_| g.pinned) {
                Some(ids) => ids
                    .iter()
                    .filter(|id| tabs.get(*id).is_some_and(|t| t.space_id == space_id))
                    .cloned()
                    .collect(),
                None => g
                    .tab_ids
                    .iter()
                    .filter(|id| !in_group.contains(id))
                    .cloned()
                    .collect(),
            };
        }
        self.groups
            .retain(|_, g| g.space_id != space_id || !g.tab_ids.is_empty());

        // The list in the synced order: its pins where its pins were, the rest as they are.
        let flat: Vec<String> = tile_order
            .into_iter()
            .chain(group_order.iter().flat_map(|g| members[g].clone()))
            .collect();
        let is =
            |id: &String, take: fn(&crate::model::Tab) -> bool| self.tabs.get(id).is_some_and(take);
        let mut rows: Vec<&String> = flat.iter().filter(|id| is(id, |t| t.is_row())).collect();
        rows.sort_by(|a, b| {
            let a_pos = synced.pins[*a].row_position.as_deref().unwrap_or("");
            let b_pos = synced.pins[*b].row_position.as_deref().unwrap_or("");
            a_pos.cmp(b_pos)
        });
        let rank: HashMap<&String, usize> = flat
            .iter()
            .filter(|id| is(id, |t| t.pinned))
            .chain(rows)
            .chain(flat.iter().filter(|id| !is(id, |t| t.pinned_page())))
            .enumerate()
            .map(|(i, id)| (id, i))
            .collect();
        let key = self.space_list_key(space_id);
        let mut ids: Vec<String> = self
            .list_ids(&key)
            .iter()
            .filter(|id| self.tabs.contains_key(*id))
            .cloned()
            .chain(added)
            .collect();
        let slots: Vec<usize> = (0..ids.len())
            .filter(|i| rank.contains_key(&ids[*i]))
            .collect();
        let mut sorted: Vec<String> = slots.iter().map(|i| ids[*i].clone()).collect();
        sorted.sort_by_key(|id| rank[id]);
        for (slot, id) in slots.into_iter().zip(sorted) {
            ids[slot] = id;
        }
        let list = TabList {
            key,
            tab_ids: order_sections(
                &pinned_first(&ids, &self.tabs),
                &self.tabs,
                &self.groups,
                &self.pinned_folders,
            ),
        };
        sync_group_order(&mut self.groups, &list);
        self.set_list(list);
        self.prune_pinned_folders();
        // The window stays in its source space. Its replacement page may be another saved pin.
        for window_id in moved_windows {
            self.activate_replacement(&window_id);
        }
        true
    }

    /// Pins removed elsewhere go; one whose page is open here stays, as a page.
    fn drop_synced_pins(&mut self, space_id: &str, gone: &[String]) {
        let open = |t: &crate::model::Tab| t.navigation.is_some() || t.adopt_id.is_some();
        let (kept, closed): (Vec<String>, Vec<String>) = gone
            .iter()
            .filter(|id| self.tabs.get(*id).is_some_and(|t| t.space_id == space_id))
            .cloned()
            .partition(|id| open(&self.tabs[id]));
        self.remove_tabs(&closed, false);
        for id in kept {
            if let Some(tab) = self.tabs.get_mut(&id) {
                tab.pinned = false;
                tab.favorite_order = None;
                tab.pinned_row = None;
                tab.folder_id = None;
                tab.pinned_url = None;
            }
        }
    }

    fn take_synced_groups(&mut self, space_id: &str, synced: &SyncedPins, order: &[&String]) {
        let now = JsNumber(self.now());
        for id in order.iter().copied() {
            let value = &synced.groups[id];
            if value.folder {
                let old = self.pinned_folders.get(id);
                let folder = PinnedFolder {
                    id: id.clone(),
                    parent_id: value.parent_id.clone(),
                    before_id: value.before_id.clone(),
                    space_id: space_id.to_owned(),
                    name: value.name.clone(),
                    icon: value.icon.clone(),
                    collapsed: old.is_some_and(|f| f.collapsed),
                    created_at: value
                        .created_at
                        .map(JsNumber)
                        .or(old.map(|f| f.created_at))
                        .unwrap_or_default(),
                    extra: old.map(|f| f.extra.clone()).unwrap_or_default(),
                };
                self.pinned_folders.insert(id.clone(), folder);
                self.groups.shift_remove(id);
                continue;
            }
            self.pinned_folders.shift_remove(id);
            let group = self.groups.entry(id.clone()).or_insert_with(|| TabGroup {
                id: id.clone(),
                space_id: space_id.to_owned(),
                name: String::new(),
                icon: None,
                color: None,
                collapsed: false,
                pinned: true,
                tab_ids: Vec::new(),
                created_at: now,
                auto_ungroup: None,
                pinned_opener_id: None,
                extra: Default::default(),
            });
            group.space_id = space_id.to_owned();
            group.name.clone_from(&value.name);
            group.icon.clone_from(&value.icon);
            group.color.clone_from(&value.color);
            group.pinned = true;
        }
        let place: HashMap<&String, usize> =
            order.iter().enumerate().map(|(i, id)| (*id, i)).collect();
        self.pinned_folders.mutate_all(|folders| {
            normalize_pinned_folders(folders);
            // The synced order includes empty folders too, so it also defines their sibling order.
            folders.sort_by_key(|id, _| place.get(id).map_or(0, |i| i + 1));
        });
    }

    /// The synced pins in this device's tabs; the new ones' ids (not shown in a window yet: a page loads in the first
    /// that shows it).
    fn take_synced_tabs(
        &mut self,
        space_id: &str,
        pins: &IndexMap<String, SyncedPin>,
    ) -> Vec<String> {
        let mut added = Vec::new();
        for (id, pin) in pins {
            let in_group = pin
                .group
                .as_ref()
                .is_some_and(|g| self.groups.get(g).is_some_and(|g| g.space_id == space_id));
            let folder = pin.group.clone().filter(|g| {
                self.pinned_folders
                    .get(g)
                    .is_some_and(|f| f.space_id == space_id)
            });
            let row = folder.is_some() || (pin.row && !in_group);
            if !self.tabs.contains_key(id) {
                let mut tab = self.make_tab("", space_id, &pin.url, None, false);
                tab.id.clone_from(id);
                tab.title.clone_from(&pin.title);
                tab.navigation = None;
                tab.unloaded = Some(true);
                added.push(id.clone());
                self.tabs.insert(id.clone(), tab);
            }
            let tab = self.tabs.get_mut(id).expect("tab exists");
            if tab.space_id != space_id {
                continue;
            }
            if tab.is_unloaded() {
                tab.url.clone_from(&pin.url);
                tab.title.clone_from(&pin.title);
            }
            tab.pinned = !in_group && !row;
            tab.favorite_order = pin.favorite_order.filter(|_| tab.pinned);
            tab.pinned_url = (!in_group).then(|| pin.url.clone());
            tab.custom_title.clone_from(&pin.custom_title);
            tab.custom_icon.clone_from(&pin.custom_icon);
            tab.pinned_row = row.then_some(true);
            tab.folder_id = folder;
            if !self.live.contains_key(id) {
                self.live.insert(id.clone(), Default::default());
            }
        }
        added
    }
}
