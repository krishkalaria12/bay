//! Local tab-grid metadata. Membership refers to stable IDs; document navigation never changes the
//! saved pin URL or the position of a card. Neither stacks nor pin-to-page links sync between devices.
use std::collections::{BTreeMap, HashMap, HashSet};

use super::{Action, BrowserData, BrowserTab, PinKind, PinnedSite, TabGroup};
use crate::js;

/// Reject duplicate, missing, private or cross-Space members, including on legacy or damaged documents.
/// The canonical order is always the tab list, even after a single card reorder.
pub(super) fn normalize(data: &mut BrowserData) {
    super::pairs::normalize(data);
    if data.tab_groups.is_empty() && data.pin_tabs.is_empty() {
        return;
    }
    let tabs: HashMap<_, _> = data
        .tabs
        .iter()
        .enumerate()
        .filter(|(_, tab)| !tab.private)
        .map(|(i, tab)| (tab.id.as_str(), (i, tab.space_id.as_str())))
        .collect();
    let pins: HashMap<_, _> = data
        .pinned_sites
        .iter()
        .map(|p| (p.id.as_str(), p.space_id.as_str()))
        .collect();
    let mut taken = HashSet::new();
    data.pin_tabs.retain(|pin, tab| {
        tabs.get(tab.as_str())
            .is_some_and(|(_, space)| pins.get(pin.as_str()) == Some(space))
            && taken.insert(tab.clone())
    });
    let mut groups = HashSet::new();
    data.tab_groups.retain_mut(|group| {
        if group.id.is_empty() || group.title.trim().is_empty() || !groups.insert(group.id.clone())
        {
            return false;
        }
        group.title = js::slice(group.title.trim(), 40);
        group.tab_ids.retain(|id| {
            tabs.get(id.as_str())
                .is_some_and(|(_, space)| *space == group.space_id)
                && taken.insert(id.clone())
        });
        group.tab_ids.sort_by_key(|id| tabs[id.as_str()].0);
        !group.tab_ids.is_empty()
    });
    data.tab_groups
        .sort_by_key(|g| tabs[g.tab_ids[0].as_str()].0);
}

/// Match legacy pins once by exact address. A different card visiting the same URL later must
/// never take over an existing pin or disappear from the grid.
pub(super) fn migrate_legacy_pins(data: &mut BrowserData) {
    let mut used: HashSet<_> = data
        .pin_tabs
        .values()
        .cloned()
        .chain(
            data.tab_groups
                .iter()
                .flat_map(|g| g.tab_ids.iter().cloned()),
        )
        .collect();
    for pin in &data.pinned_sites {
        if data.pin_tabs.contains_key(&pin.id) {
            continue;
        }
        if let Some(tab) = data
            .tabs
            .iter()
            .filter(|t| {
                !t.private
                    && t.space_id == pin.space_id
                    && t.url == pin.url
                    && !used.contains(&t.id)
            })
            .max_by_key(|tab| (tab.last_visit, tab.id == data.active_tab_id))
        {
            used.insert(tab.id.clone());
            data.pin_tabs.insert(pin.id.clone(), tab.id.clone());
        }
    }
}

/// Applies `action` directly to `data`, preserving local pin-to-tab bindings for `PinSite`.
pub(super) fn apply_in_place(data: &mut BrowserData, action: &Action) -> bool {
    if !super::model::apply_in_place(data, action) {
        return false;
    }
    if let Action::PinSite { tab_id, .. } = action {
        let pin_id = data
            .tabs
            .iter()
            .find(|t| t.id == *tab_id)
            .and_then(|tab| {
                data.pinned_sites
                    .iter()
                    .find(|p| p.url == tab.url && p.space_id == tab.space_id)
            })
            .map(|p| p.id.clone());
        if let Some(pin_id) = pin_id {
            data.pin_tabs.retain(|_, id| id != tab_id);
            data.pin_tabs.insert(pin_id, tab_id.clone());
            normalize(data);
        }
    }
    true
}

/// The legacy PinSite action toggles pins. Capture its exact page even when multiple tabs have
/// the same address. Sync never establishes a local tab binding.
pub(super) fn reduce(data: &BrowserData, action: &Action) -> Option<BrowserData> {
    let mut next = data.clone();
    apply_in_place(&mut next, action).then_some(next)
}

/// All-or-nothing validation. A UI selection can go stale between the menu opening and release.
fn selected<'a>(data: &'a BrowserData, ids: &[String]) -> Option<Vec<&'a BrowserTab>> {
    let wanted: HashSet<_> = ids.iter().collect();
    let tabs: Vec<_> = data
        .tabs
        .iter()
        .filter(|tab| wanted.contains(&tab.id))
        .collect();
    let space = &tabs.first()?.space_id;
    (tabs.len() == ids.len()
        && tabs
            .iter()
            .all(|tab| !tab.private && &tab.space_id == space))
    .then_some(tabs)
}

/// Keep the remaining cards in a stack together, even when an interior member is removed.
fn compact(tabs: &mut Vec<BrowserTab>, members: &HashSet<String>) {
    if members.len() < 2 {
        return;
    }
    let Some(first) = tabs.iter().position(|tab| members.contains(&tab.id)) else {
        return;
    };
    if tabs
        .iter()
        .skip(first)
        .take(members.len())
        .all(|tab| members.contains(&tab.id))
    {
        return;
    }
    let (cards, rest): (Vec<_>, Vec<_>) = tabs.drain(..).partition(|tab| members.contains(&tab.id));
    *tabs = rest;
    tabs.splice(first..first, cards);
}

pub(super) fn apply(data: &mut BrowserData, action: &Action) -> Option<()> {
    match action {
        Action::BindPin { id, tab_id } => {
            let pin = data.pinned_sites.iter().find(|pin| pin.id == *id)?;
            data.tabs.iter().find(|tab| {
                !tab.private
                    && tab.id == *tab_id
                    && tab.space_id == pin.space_id
                    && tab.url == pin.url
            })?;
            if data.pin_tabs.values().any(|used| used == tab_id) {
                return None;
            }
            data.pin_tabs.insert(id.clone(), tab_id.clone());
        }
        Action::GroupTabs {
            ids,
            group_id,
            title,
            color,
            collapsed,
        } => {
            let tabs = selected(data, ids)?;
            let space_id = tabs[0].space_id.clone();
            let title = js::slice(title.trim(), 40);
            let existing = data.tab_groups.iter().find(|group| group.id == *group_id);
            if group_id.is_empty()
                || title.is_empty()
                || (existing.is_none() && ids.len() < 2)
                || existing.is_some_and(|g| g.space_id != space_id)
                || tabs
                    .iter()
                    .any(|tab| tab.url.is_empty() || data.pin_tabs.values().any(|id| id == &tab.id))
            {
                return None;
            }
            let mut members: HashSet<_> = ids.iter().cloned().collect();
            if let Some(existing) = existing {
                members.extend(existing.tab_ids.iter().cloned());
            }
            compact(&mut data.tabs, &members);
            let tab_ids = data
                .tabs
                .iter()
                .filter(|t| members.contains(&t.id))
                .map(|t| t.id.clone())
                .collect();
            data.tab_groups.retain(|g| g.id != *group_id);
            for group in &mut data.tab_groups {
                let count = group.tab_ids.len();
                group.tab_ids.retain(|tab| !members.contains(tab));
                if count != group.tab_ids.len() {
                    compact(&mut data.tabs, &group.tab_ids.iter().cloned().collect());
                }
            }
            data.tab_groups.push(TabGroup {
                id: group_id.clone(),
                space_id,
                title,
                color: *color,
                collapsed: *collapsed,
                tab_ids,
            });
        }
        Action::UngroupTabs { ids } => {
            selected(data, ids)?;
            let removed: HashSet<_> = ids.iter().collect();
            for group in &mut data.tab_groups {
                let count = group.tab_ids.len();
                group.tab_ids.retain(|tab| !removed.contains(tab));
                if count != group.tab_ids.len() {
                    compact(&mut data.tabs, &group.tab_ids.iter().cloned().collect());
                }
            }
        }
        Action::MoveTabs { ids, space_id } => {
            let source = selected(data, ids)?[0].space_id.clone();
            if source == *space_id || !data.spaces.iter().any(|space| space.id == *space_id) {
                return None;
            }
            let moving: HashSet<_> = ids.iter().collect();
            for pair in &mut data.tab_pairs {
                if moving.contains(&pair.left_id) && moving.contains(&pair.right_id) {
                    pair.space_id.clone_from(space_id);
                }
            }
            for group in &mut data.tab_groups {
                if group.tab_ids.iter().all(|id| moving.contains(id)) {
                    group.space_id = space_id.clone();
                }
            }
            for tab in &mut data.tabs {
                if moving.contains(&tab.id) {
                    tab.space_id = space_id.clone();
                    tab.folder_id = None;
                    tab.snapshot = None;
                }
            }
            if data
                .active_tab_ids
                .get(&source)
                .is_some_and(|id| moving.contains(id))
            {
                data.active_tab_ids.remove(&source);
                if let Some(left) = data.tabs.iter().rev().find(|tab| tab.space_id == source) {
                    data.active_tab_ids.insert(source, left.id.clone());
                }
            }
            if moving.contains(&data.active_tab_id) {
                data.active_space_id = space_id.clone();
                data.active_tab_ids
                    .insert(space_id.clone(), data.active_tab_id.clone());
            }
        }
        Action::PinTabs {
            ids,
            pin_ids,
            kind,
            folder_id,
            beside,
            after,
        } => {
            let tabs = selected(data, ids)?;
            let space = &tabs[0].space_id;
            let target = super::model::FolderLocation::drop_target(data, folder_id.as_deref());
            if pin_ids.len() != ids.len()
                || (*kind != PinKind::Row && folder_id.is_some())
                || super::model::FolderLocation::new(data, space, target).is_none()
            {
                return None;
            }
            let names: HashMap<_, _> = ids.iter().zip(pin_ids).collect();
            let mut seen = HashSet::new();
            let mut bindings = BTreeMap::new();
            let mut cards = Vec::new();
            for tab in tabs {
                if !js::is_web_address(&tab.url) {
                    return None;
                }
                if !seen.insert(&tab.url) {
                    continue;
                }
                let mut pin = if let Some(old) = data
                    .pinned_sites
                    .iter()
                    .find(|p| &p.space_id == space && p.url == tab.url)
                {
                    old.clone()
                } else {
                    let id = names[&tab.id];
                    if id.is_empty() || data.pinned_sites.iter().any(|p| p.id == *id) {
                        return None;
                    }
                    PinnedSite {
                        id: id.clone(),
                        url: tab.url.clone(),
                        title: tab.title.clone(),
                        favicon: tab.favicon.clone(),
                        space_id: space.clone(),
                        kind: *kind,
                        folder_id: None,
                    }
                };
                pin.kind = *kind;
                pin.folder_id = target.map(str::to_owned);
                if bindings.insert(pin.id.clone(), tab.id.clone()).is_some() {
                    return None;
                }
                cards.push(pin);
            }
            let index = if let Some(beside) = beside {
                let index = data.pinned_sites.iter().position(|p| {
                    p.id == *beside
                        && &p.space_id == space
                        && p.kind == *kind
                        && p.folder_id.as_deref() == target
                        && !bindings.contains_key(&p.id)
                })?;
                data.pinned_sites[..index]
                    .iter()
                    .filter(|p| !bindings.contains_key(&p.id))
                    .count()
                    + usize::from(*after)
            } else {
                data.pinned_sites
                    .iter()
                    .filter(|p| !bindings.contains_key(&p.id))
                    .count()
            };
            data.pinned_sites.retain(|p| !bindings.contains_key(&p.id));
            data.pinned_sites.splice(index..index, cards);
            data.pin_tabs
                .retain(|_, id| !bindings.values().any(|tab| id == tab));
            data.pin_tabs.extend(bindings);
        }
        _ => return None,
    }
    Some(())
}

/// Retain only a changed group or pin-to-tab association, never a page, its current title or its
/// navigation state. The same inverse works for close, move, group and pin.
pub(super) struct Links {
    before: Metadata,
    after: Metadata,
}

#[derive(Clone)]
pub(super) struct Metadata {
    groups: Vec<TabGroup>,
    pairs: Vec<super::TabPair>,
    bindings: BTreeMap<String, String>,
}

impl Metadata {
    pub(super) fn read(data: &BrowserData) -> Self {
        Self {
            groups: data.tab_groups.clone(),
            pairs: data.tab_pairs.clone(),
            bindings: data.pin_tabs.clone(),
        }
    }

    pub(super) fn diff(mut self, data: &BrowserData) -> Links {
        let mut after = Self::read(data);
        after.pairs.retain(|p| !self.pairs.contains(p));
        self.pairs.retain(|p| !data.tab_pairs.contains(p));
        after.groups.retain(|g| !self.groups.contains(g));
        self.groups.retain(|g| !data.tab_groups.contains(g));
        after
            .bindings
            .retain(|id, tab| self.bindings.get(id) != Some(tab));
        self.bindings
            .retain(|id, tab| data.pin_tabs.get(id) != Some(tab));
        Links {
            before: self,
            after,
        }
    }
}

impl Links {
    pub(super) fn restore(&self, data: &mut BrowserData) {
        // Newer pairs take priority if the survivor was paired again while Undo was visible.
        data.tab_pairs.retain(|p| !self.after.pairs.contains(p));
        data.tab_pairs.extend(self.before.pairs.iter().cloned());
        // If a group was renamed or folded in the meantime, preserve its current presentation.
        for g in &self.after.groups {
            if !self.before.groups.iter().any(|old| old.id == g.id) {
                data.tab_groups.retain(|current| current.id != g.id);
            }
        }
        for old in &self.before.groups {
            let mut restored = old.clone();
            if let Some(current) = data.tab_groups.iter_mut().find(|g| g.id == old.id) {
                if let Some(after) = self.after.groups.iter().find(|g| g.id == old.id) {
                    if current.title != after.title {
                        restored.title.clone_from(&current.title);
                    }
                    if current.color != after.color {
                        restored.color = current.color;
                    }
                    if current.collapsed != after.collapsed {
                        restored.collapsed = current.collapsed;
                    }
                    restored.tab_ids.extend(
                        current
                            .tab_ids
                            .iter()
                            .filter(|id| !after.tab_ids.contains(id))
                            .cloned(),
                    );
                }
                *current = restored;
            } else {
                data.tab_groups.push(restored);
            }
        }
        for (pin, tab) in &self.after.bindings {
            if data.pin_tabs.get(pin) == Some(tab) {
                data.pin_tabs.remove(pin);
            }
        }
        for (pin, tab) in &self.before.bindings {
            data.pin_tabs
                .entry(pin.clone())
                .or_insert_with(|| tab.clone());
        }
        normalize(data);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::handle::BrowserStore;
    use crate::store::model::{PERSONAL_SPACE_ID as HOME, create_tab};
    use crate::store::{BrowserFolder, SpaceColor, TabUpdate};
    use std::sync::Arc;

    fn ids(values: &[&str]) -> Vec<String> {
        values.iter().map(|id| (*id).to_owned()).collect()
    }

    fn open(dir: &tempfile::TempDir) -> Arc<BrowserStore> {
        BrowserStore::open(dir.path().to_string_lossy().into(), "start".into(), 0)
    }

    fn setup() -> (tempfile::TempDir, Arc<BrowserStore>) {
        let dir = tempfile::tempdir().unwrap();
        let store = open(&dir);
        for id in ["a", "b", "c", "d", "secret"] {
            let mut tab = create_tab(id, 1, &format!("https://{id}.test/"), id == "secret", HOME);
            tab.title = format!("Title {id}");
            store.dispatch(Action::NewTab {
                tab,
                background: id == "secret",
            });
        }
        (dir, store)
    }

    fn group(values: &[&str]) -> Action {
        Action::GroupTabs {
            ids: ids(values),
            group_id: "stack".into(),
            title: "Reading".into(),
            color: SpaceColor::Violet,
            collapsed: true,
        }
    }

    fn movement(values: &[&str]) -> Action {
        Action::MoveTabs {
            ids: ids(values),
            space_id: "work".into(),
        }
    }

    fn pins(values: &[&str], folder: Option<&str>, beside: Option<&str>, after: bool) -> Action {
        Action::PinTabs {
            ids: ids(values),
            pin_ids: values.iter().map(|id| format!("pin-{id}")).collect(),
            kind: PinKind::Row,
            folder_id: folder.map(str::to_owned),
            beside: beside.map(str::to_owned),
            after,
        }
    }

    fn order(store: &BrowserStore) -> Vec<String> {
        store
            .space_tabs(HOME.into())
            .iter()
            .map(|t| t.id.clone())
            .collect()
    }

    fn work(store: &BrowserStore) {
        store.dispatch(Action::CreateSpace {
            space: store.new_space("work".into(), "Work".into()),
            blank_tab: create_tab("w", 2, "", false, "work"),
        });
        store.dispatch(Action::SelectSpace {
            id: HOME.into(),
            blank_tab: None,
        });
    }

    #[test]
    fn stack_survives_partial_move_relaunch_archive_and_undo() {
        let (dir, store) = setup();
        work(&store);
        let _edit = store.edit_tabs(group(&["d", "a", "c"])).unwrap();
        assert_eq!(order(&store), ["start", "a", "c", "d", "b"]);
        let _move = store.edit_tabs(movement(&["c"])).unwrap();
        assert_eq!(store.active_tab_id(), "d");
        store.flush().unwrap();
        let reopened = open(&dir);
        let stack = reopened.tab_groups(HOME.into());
        assert_eq!(stack[0].tab_ids, ["a", "d"]);
        assert!(stack[0].collapsed);
        assert_eq!(stack[0].color, SpaceColor::Violet);
        assert_eq!(stack[0].title, "Reading");
        let before = reopened.space_tabs(HOME.into());
        let close = reopened
            .close_tabs(
                ids(&["d", "a"]),
                create_tab("blank", 4, "", false, HOME),
                true,
                4,
            )
            .unwrap();
        assert!(reopened.tab_groups(HOME.into()).is_empty());
        assert_eq!(reopened.undo_close(close), 2);
        assert_eq!(reopened.space_tabs(HOME.into()), before);
        assert_eq!(reopened.tab_groups(HOME.into()), stack);
        assert_eq!(reopened.active_tab_id(), "d");
        assert!(reopened.snapshot().archive.is_empty());
    }

    #[test]
    fn stack_edits_undo_in_one_step_without_rewinding_navigation() {
        let (_dir, store) = setup();
        let before = order(&store);
        let edit = store.edit_tabs(group(&["c", "a"])).unwrap();
        store.dispatch(Action::UpdateTab {
            id: "c".into(),
            update: TabUpdate {
                title: Some("Updated".into()),
                ..Default::default()
            },
        });
        assert!(store.undo_tab_edit(edit));
        assert_eq!(order(&store), before);
        assert_eq!(store.tabs()[3].title, "Updated");
        assert!(store.tab_groups(HOME.into()).is_empty());
        store.dispatch(group(&["a", "b"]));
        let initial = store.tab_groups(HOME.into());
        let added = store.edit_tabs(group(&["d"])).unwrap();
        assert_eq!(store.tab_groups(HOME.into())[0].tab_ids, ["a", "b", "d"]);
        assert!(store.undo_tab_edit(added));
        assert_eq!(store.tab_groups(HOME.into()), initial);
        let split = store
            .edit_tabs(Action::UngroupTabs { ids: ids(&["a"]) })
            .unwrap();
        assert_eq!(store.tab_groups(HOME.into())[0].tab_ids, ["b"]);
        assert!(store.undo_tab_edit(split));
        assert_eq!(store.tab_groups(HOME.into()), initial);
    }

    #[test]
    fn move_preserves_stacks_and_restores_nonadjacent_selection_and_both_spaces() {
        let (_dir, store) = setup();
        work(&store);
        store.dispatch(group(&["a", "b"]));
        let before = order(&store);
        let edit = store.edit_tabs(movement(&["d", "b", "a"])).unwrap();
        assert_eq!(store.active_space_id(), "work");
        assert_eq!(store.active_tab_id(), "d");
        assert_eq!(store.tab_groups("work".into())[0].tab_ids, ["a", "b"]);
        assert!(store.undo_tab_edit(edit.clone()));
        assert!(!store.undo_tab_edit(edit));
        assert_eq!(store.tab_groups(HOME.into())[0].tab_ids, ["a", "b"]);
        assert_eq!(store.active_space_id(), HOME);
        assert_eq!(store.snapshot().active_tab_ids["work"], "w");
        assert_eq!(order(&store), before);
        let edit = store.edit_tabs(movement(&["d", "a"])).unwrap();
        store.dispatch(Action::ActivateTab {
            id: "w".into(),
            now: 100,
        });
        assert!(store.undo_tab_edit(edit));
        assert_eq!(store.active_tab_id(), "w");
        assert_eq!(store.snapshot().active_tab_ids[HOME], "d");
    }

    #[test]
    fn a_vanished_folder_falls_back_with_undo_but_a_foreign_folder_rejects_the_drop() {
        let (_dir, store) = setup();
        work(&store);
        for (id, space) in [("source", HOME), ("target", HOME), ("foreign", "work")] {
            store.dispatch(Action::NewFolder {
                folder: BrowserFolder {
                    id: id.into(),
                    space_id: space.into(),
                    name: id.into(),
                },
            });
        }
        let original = store
            .edit_tabs(pins(&["a"], Some("source"), None, false))
            .unwrap();
        assert!(!original.pin_folder_missing());
        let movement = |id: &str| Action::MovePin {
            id: "pin-a".into(),
            kind: PinKind::Row,
            folder_id: Some(id.into()),
            beside: None,
            after: false,
        };
        let pending = movement("target");
        store.dispatch(Action::DeleteFolder {
            id: "target".into(),
        });
        let before = store.pinned_sites(HOME.into());
        for action in [
            movement("foreign"),
            pins(&["b"], Some("foreign"), None, false),
        ] {
            assert!(store.edit_tabs(action).is_none());
            assert_eq!(store.pinned_sites(HOME.into()), before);
        }
        for action in [pending, pins(&["b", "c"], Some("target"), None, false)] {
            let edit = store.edit_tabs(action).unwrap();
            assert!(edit.pin_folder_missing());
            let rows = store.pinned_sites(HOME.into());
            assert!(rows.last().unwrap().folder_id.is_none());
            assert!(
                rows.iter()
                    .all(|p| p.space_id == HOME && p.kind == PinKind::Row)
            );
            assert!(store.pinned_sites("work".into()).is_empty());
            assert!(store.undo_tab_edit(edit));
            assert_eq!(store.pinned_sites(HOME.into()), before);
        }
    }

    #[test]
    fn pin_drop_uses_the_visible_slot_deduplicates_and_restores_membership() {
        let (_dir, store) = setup();
        store.dispatch(Action::NewFolder {
            folder: BrowserFolder {
                id: "folder".into(),
                space_id: HOME.into(),
                name: "Folder".into(),
            },
        });
        let folder = Some("folder");
        store.dispatch(group(&["a", "c"]));
        let _before = store
            .edit_tabs(pins(&["b", "d"], folder, None, false))
            .unwrap();
        let drop = store
            .edit_tabs(pins(&["c", "a"], folder, Some("pin-b"), true))
            .unwrap();
        let names = || {
            store
                .pinned_sites(HOME.into())
                .into_iter()
                .map(|p| p.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(names(), ["pin-b", "pin-a", "pin-c", "pin-d"]);
        assert_eq!(store.pin_tabs(HOME.into())["pin-a"], "a");
        assert!(store.tab_groups(HOME.into()).is_empty());
        assert!(store.undo_tab_edit(drop));
        assert_eq!(names(), ["pin-b", "pin-d"]);
        assert_eq!(store.tab_groups(HOME.into())[0].tab_ids, ["a", "c"]);
        let before = store
            .edit_tabs(pins(&["c"], folder, Some("pin-b"), false))
            .unwrap();
        assert_eq!(names(), ["pin-c", "pin-b", "pin-d"]);
        assert!(store.undo_tab_edit(before));
        let unpin = store
            .edit_tabs(Action::RemovePin { id: "pin-b".into() })
            .unwrap();
        assert!(!store.pin_tabs(HOME.into()).contains_key("pin-b"));
        assert!(store.undo_tab_edit(unpin));
        assert_eq!(store.pin_tabs(HOME.into())["pin-b"], "b");
        assert!(
            store
                .edit_tabs(pins(&["c"], folder, Some("gone"), false))
                .is_none()
        );
        assert_eq!(names(), ["pin-b", "pin-d"]);
    }

    #[test]
    fn a_pin_resumes_the_same_page_after_navigation_and_restart_even_with_a_duplicate() {
        let (dir, store) = setup();
        store.dispatch(Action::NewTab {
            tab: create_tab("duplicate", 20, "https://a.test/", false, HOME),
            background: false,
        });
        let edit = store
            .edit_tabs(pins(&["duplicate", "a"], None, None, false))
            .unwrap();
        assert_eq!(store.pinned_sites(HOME.into()).len(), 1);
        assert_eq!(store.pin_tabs(HOME.into())["pin-a"], "a");
        store.dispatch(Action::UpdateTab {
            id: "a".into(),
            update: TabUpdate {
                url: Some("https://a.test/deep".into()),
                ..Default::default()
            },
        });
        store.flush().unwrap();
        let reopened = open(&dir);
        assert_eq!(reopened.pin_tabs(HOME.into())["pin-a"], "a");
        assert_eq!(reopened.pinned_sites(HOME.into())[0].url, "https://a.test/");
        assert!(store.undo_tab_edit(edit));
        assert_eq!(store.tabs()[1].url, "https://a.test/deep");
    }

    #[test]
    fn reorder_skips_neighbor_stacks_and_undo_keeps_disclosure_changes() {
        let (_dir, store) = setup();
        let mut expanded = group(&["b", "c", "d"]);
        store.dispatch(expanded.clone());
        let outside = store
            .edit_tabs(Action::ReorderTab {
                id: "a".into(),
                beside: "b".into(),
                after: true,
            })
            .unwrap();
        assert_eq!(order(&store), ["start", "b", "c", "d", "a"]);
        assert!(store.undo_tab_edit(outside));
        let inside = store
            .edit_tabs(Action::ReorderTab {
                id: "d".into(),
                beside: "c".into(),
                after: false,
            })
            .unwrap();
        assert_eq!(store.tab_groups(HOME.into())[0].tab_ids, ["b", "d", "c"]);
        if let Action::GroupTabs { collapsed, .. } = &mut expanded {
            *collapsed = false;
        }
        store.dispatch(expanded);
        assert!(store.undo_tab_edit(inside));
        let group = &store.tab_groups(HOME.into())[0];
        assert!(!group.collapsed);
        assert_eq!(group.tab_ids, ["b", "c", "d"]);
        let split = store
            .edit_tabs(Action::UngroupTabs { ids: ids(&["c"]) })
            .unwrap();
        assert_eq!(order(&store), ["start", "a", "b", "d", "c"]);
        assert!(store.undo_tab_edit(split));
        assert_eq!(order(&store), ["start", "a", "b", "c", "d"]);
    }

    #[test]
    fn closing_and_reopening_a_pin_cannot_bind_it_to_an_unrelated_page() {
        let (_dir, store) = setup();
        store.dispatch(pins(&["a"], None, None, false));
        let close = store
            .close_tabs(
                ids(&["a"]),
                create_tab("blank", 2, "", false, HOME),
                false,
                2,
            )
            .unwrap();
        assert!(store.pin_tabs(HOME.into()).is_empty());
        assert!(!store.dispatch(Action::BindPin {
            id: "pin-a".into(),
            tab_id: "b".into()
        }));
        assert_eq!(store.undo_close(close), 1);
        assert_eq!(store.pin_tabs(HOME.into())["pin-a"], "a");
        store.close_tabs(
            ids(&["a"]),
            create_tab("blank", 3, "", false, HOME),
            false,
            3,
        );
        store.dispatch(Action::NewTab {
            tab: create_tab("fresh", 4, "https://a.test/", false, HOME),
            background: false,
        });
        assert!(store.dispatch(Action::BindPin {
            id: "pin-a".into(),
            tab_id: "fresh".into()
        }));
        assert_eq!(store.pin_tabs(HOME.into())["pin-a"], "fresh");
    }

    #[test]
    fn closing_a_bound_tab_leaves_its_duplicate_visible_through_restart_and_sync() {
        let (dir, store) = setup();
        store.dispatch(pins(&["a"], None, None, false));
        store.dispatch(Action::NewTab {
            tab: create_tab("copy", 4, "https://a.test/", false, HOME),
            background: false,
        });
        let sync = Action::SyncSpacePins {
            space_id: HOME.into(),
            pins: store.pinned_sites(HOME.into()),
            folders: Vec::new(),
        };
        store.dispatch(sync.clone());
        assert_eq!(store.pin_tabs(HOME.into())["pin-a"], "a");
        store.close_tabs(
            ids(&["a"]),
            create_tab("blank", 5, "", false, HOME),
            false,
            5,
        );
        store.dispatch(sync.clone());
        assert!(store.pin_tabs(HOME.into()).is_empty());
        store.flush().unwrap();
        let reopened = open(&dir);
        assert!(reopened.pin_tabs(HOME.into()).is_empty());
        reopened.dispatch(sync);
        assert!(reopened.pin_tabs(HOME.into()).is_empty());
        assert_eq!(reopened.active_tab_id(), "copy");
        assert_eq!(reopened.pinned_sites(HOME.into()).len(), 1);
    }

    #[test]
    fn legacy_pins_migrate_once_before_navigation_changes_the_page() {
        let (dir, store) = setup();
        store.dispatch(pins(&["a"], None, None, false));
        store.flush().unwrap();
        drop(store);
        let path = dir.path().join("browser.json");
        let mut legacy: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        legacy.as_object_mut().unwrap().remove("pinTabs");
        std::fs::write(path, serde_json::to_vec(&legacy).unwrap()).unwrap();
        let migrated = open(&dir);
        assert_eq!(migrated.pin_tabs(HOME.into())["pin-a"], "a");
        migrated.dispatch(Action::UpdateTab {
            id: "a".into(),
            update: TabUpdate {
                url: Some("https://a.test/deep".into()),
                ..Default::default()
            },
        });
        migrated.flush().unwrap();
        assert_eq!(open(&dir).pin_tabs(HOME.into())["pin-a"], "a");
    }

    #[test]
    fn private_stale_and_mixed_space_selections_cannot_mutate_or_leak() {
        let (dir, store) = setup();
        work(&store);
        let before = store.snapshot();
        for values in [["a", "secret"], ["a", "w"], ["a", "gone"], ["b", "b"]] {
            assert!(store.edit_tabs(group(&values)).is_none());
            assert!(store.edit_tabs(movement(&values)).is_none());
            assert!(store.edit_tabs(pins(&values, None, None, false)).is_none());
        }
        assert_eq!(store.snapshot(), before);
        assert_eq!(
            store.share_tab_urls(ids(&["secret", "d", "a", "start"])),
            ["https://a.test/", "https://d.test/"]
        );
        store.flush().unwrap();
        let json = std::fs::read_to_string(dir.path().join("browser.json")).unwrap();
        assert!(!json.contains("secret"));
    }
}
