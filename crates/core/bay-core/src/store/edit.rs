//! A short-lived inverse of a tab grid edit. Keep placement and the affected pin only.
//! Navigation, titles, snapshots and unrelated collections can change while Undo is visible.
use super::{Action, BrowserData, PinnedSite, grid};
use std::collections::{HashMap, HashSet};

#[derive(uniffi::Object)]
pub struct TabEdit {
    pin_folder_missing: bool,
    change: Change,
    links: grid::Links,
}

enum Change {
    Group {
        // Reordering a stack touches only these slots. New pages and title updates stay intact.
        slots: Vec<(usize, String, String)>,
    },
    Pins {
        before: Vec<(usize, PinnedSite)>,
        after: Vec<(usize, PinnedSite)>,
    },
    MoveMany(Box<MoveMany>),
    Space(Order),
    Folder(Order),
    Tab(Order),
    Pin {
        before: Option<Box<(usize, PinnedSite)>>,
        after: Option<Box<(usize, PinnedSite)>>,
    },
    Move {
        id: String,
        from: String,
        folder: Option<String>,
        to: String,
        new_folder: Option<String>,
        previous: Option<String>,
        was_selected: bool,
        replacement: Option<String>,
    },
}

/// A batch move changes only locations and possibly the two remembered selections. The global
/// list order already preserves the original positions, including nonadjacent cards.
struct MoveMany {
    source: String,
    destination: String,
    folders: HashMap<String, Option<String>>,
    before: [Option<String>; 2],
    after: [Option<String>; 2],
}

impl MoveMany {
    fn capture(data: &BrowserData, next: &BrowserData, ids: &[String], destination: &str) -> Self {
        let moving: HashSet<_> = ids.iter().collect();
        let tabs = data.tabs.iter().filter(|t| moving.contains(&t.id));
        let source = tabs
            .clone()
            .next()
            .expect("move validated")
            .space_id
            .clone();
        let selections = |state: &BrowserData| {
            [source.as_str(), destination].map(|space| state.active_tab_ids.get(space).cloned())
        };
        Self {
            before: selections(data),
            after: selections(next),
            source,
            destination: destination.into(),
            folders: tabs
                .map(|tab| (tab.id.clone(), tab.folder_id.clone()))
                .collect(),
        }
    }

    fn restore(&self, data: &mut BrowserData) -> bool {
        if self
            .folders
            .values()
            .any(|folder| !valid_location(data, &self.source, folder.as_deref()))
            || data
                .tabs
                .iter()
                .filter(|t| {
                    self.folders.contains_key(&t.id)
                        && !t.private
                        && t.space_id == self.destination
                        && t.folder_id.is_none()
                })
                .count()
                != self.folders.len()
        {
            return false;
        }
        for tab in &mut data.tabs {
            if let Some(folder) = self.folders.get(&tab.id) {
                tab.space_id.clone_from(&self.source);
                tab.folder_id.clone_from(folder);
                tab.snapshot = None;
            }
        }
        // Follow the visible page only if it is itself returning. Respect new choices in either Space.
        let follows = self.folders.contains_key(&data.active_tab_id);
        for (i, space) in [&self.source, &self.destination].into_iter().enumerate() {
            if *space == data.active_space_id && !follows {
                continue;
            }
            let current = data.active_tab_ids.get(space);
            if current == self.after[i].as_ref()
                || current.is_some_and(|id| self.folders.contains_key(id))
            {
                data.active_tab_ids.remove(space);
                if let Some(old) = &self.before[i]
                    && data
                        .tabs
                        .iter()
                        .any(|t| t.id == *old && t.space_id == *space)
                {
                    data.active_tab_ids.insert(space.clone(), old.clone());
                }
            }
        }
        if follows {
            data.active_space_id.clone_from(&self.source);
            data.active_tab_ids
                .insert(self.source.clone(), data.active_tab_id.clone());
        }
        true
    }
}

struct Order {
    id: String,
    before: usize,
    after: usize,
}

impl Order {
    fn new<T>(id: &str, before: &[T], after: &[T], key: fn(&T) -> &String) -> Option<Self> {
        let before = before.iter().position(|entry| key(entry) == id)?;
        let after = after.iter().position(|entry| key(entry) == id)?;
        (before != after).then(|| Self {
            id: id.into(),
            before,
            after,
        })
    }

    fn restore<T>(&self, list: &mut Vec<T>, key: fn(&T) -> &String) -> bool {
        if self.before >= list.len() || list.get(self.after).map(key) != Some(&self.id) {
            return false;
        }
        let entry = list.remove(self.after);
        list.insert(self.before, entry);
        true
    }
}

fn pin(data: &BrowserData, id: &str) -> Option<Box<(usize, PinnedSite)>> {
    data.pinned_sites
        .iter()
        .enumerate()
        .find(|(_, item)| item.id == id)
        .map(|(index, item)| Box::new((index, item.clone())))
}

fn valid_location(data: &BrowserData, space: &str, folder: Option<&str>) -> bool {
    super::model::FolderLocation::new(data, space, folder).is_some()
}

/// A reversible move temporarily selects the moved card in the destination. Plain moves
/// retain that Space’s remembered selection, as in the original store.
fn reduce_edit(data: &BrowserData, action: &Action) -> Option<BrowserData> {
    let mut next = grid::reduce(data, action)?;
    if let Action::MoveTab { id, space_id, .. } = action
        && (&data.active_tab_id == id || data.active_tab_ids.get(space_id) == Some(id))
    {
        next.active_tab_ids.insert(space_id.clone(), id.clone());
    }
    Some(next)
}

#[uniffi::export]
impl TabEdit {
    /// Captured with the edit so a later sync cannot change the Undo notice.
    pub fn pin_folder_missing(&self) -> bool {
        self.pin_folder_missing
    }
}

impl TabEdit {
    pub(super) fn apply(data: &mut BrowserData, action: &Action) -> Option<Self> {
        let next = reduce_edit(data, action)?;
        if next == *data {
            return None;
        }
        let change = match action {
            Action::GroupTabs { .. } | Action::UngroupTabs { .. } => {
                let slots = data
                    .tabs
                    .iter()
                    .zip(&next.tabs)
                    .enumerate()
                    .filter(|(_, (a, b))| a.id != b.id)
                    .map(|(i, (a, b))| (i, a.id.clone(), b.id.clone()))
                    .collect();
                Change::Group { slots }
            }
            Action::MoveTabs { ids, space_id } => {
                Change::MoveMany(Box::new(MoveMany::capture(data, &next, ids, space_id)))
            }
            Action::PinTabs { ids, .. } => {
                let affected: HashSet<_> = next
                    .pin_tabs
                    .iter()
                    .filter(|(_, tab)| ids.contains(tab))
                    .map(|(pin, _)| pin)
                    .collect();
                let pins = |state: &BrowserData| {
                    state
                        .pinned_sites
                        .iter()
                        .enumerate()
                        .filter(|(_, pin)| affected.contains(&pin.id))
                        .map(|(i, pin)| (i, pin.clone()))
                        .collect()
                };
                Change::Pins {
                    before: pins(data),
                    after: pins(&next),
                }
            }
            Action::MoveFolder { id, .. } => {
                Change::Folder(Order::new(id, &data.folders, &next.folders, |f| &f.id)?)
            }
            Action::ReorderSpace { id, .. } => {
                Change::Space(Order::new(id, &data.spaces, &next.spaces, |s| &s.id)?)
            }
            Action::ReorderTab { id, .. } => {
                Change::Tab(Order::new(id, &data.tabs, &next.tabs, |t| &t.id)?)
            }
            Action::PinSite { tab_id, pin_id, .. } => {
                let tab = data.tabs.iter().find(|t| &t.id == tab_id && !t.private)?;
                let id = data
                    .pinned_sites
                    .iter()
                    .find(|p| p.space_id == tab.space_id && p.url == tab.url)
                    .map_or(pin_id, |p| &p.id);
                Change::Pin {
                    before: pin(data, id),
                    after: pin(&next, id),
                }
            }
            Action::MovePin { id, .. }
            | Action::RemovePin { id }
            | Action::AddPin {
                site: PinnedSite { id, .. },
                ..
            } => {
                let before = pin(data, id);
                let after = pin(&next, id);
                if before == after {
                    return None;
                }
                Change::Pin { before, after }
            }
            Action::MoveTab {
                id,
                space_id,
                folder_id,
            } => {
                let tab = data.tabs.iter().find(|t| &t.id == id && !t.private)?;
                if !valid_location(data, space_id, folder_id.as_deref()) {
                    return None;
                }
                Change::Move {
                    id: id.clone(),
                    from: tab.space_id.clone(),
                    folder: tab.folder_id.clone(),
                    to: space_id.clone(),
                    new_folder: folder_id.clone(),
                    previous: data.active_tab_ids.get(space_id).cloned(),
                    was_selected: data.active_tab_ids.get(&tab.space_id) == Some(id),
                    replacement: next.active_tab_ids.get(&tab.space_id).cloned(),
                }
            }
            _ => return None,
        };
        let links = grid::Metadata::read(data).diff(&next);
        *data = next;
        let pin_folder_missing = match action {
            Action::MovePin {
                kind: super::PinKind::Row,
                folder_id: Some(id),
                ..
            }
            | Action::PinTabs {
                kind: super::PinKind::Row,
                folder_id: Some(id),
                ..
            } => !data.folders.iter().any(|folder| &folder.id == id),
            _ => false,
        };
        Some(Self {
            change,
            links,
            pin_folder_missing,
        })
    }

    pub(super) fn restore(&self, data: &mut BrowserData) -> bool {
        let restored = self.restore_layout(data);
        if restored {
            self.links.restore(data);
        }
        restored
    }

    fn restore_layout(&self, data: &mut BrowserData) -> bool {
        match &self.change {
            Change::Group { slots } => {
                if slots
                    .iter()
                    .any(|(i, _, id)| data.tabs.get(*i).map(|t| &t.id) != Some(id))
                {
                    return false;
                }
                let mut by_id: HashMap<_, _> = slots
                    .iter()
                    .map(|(i, _, id)| (id, data.tabs[*i].clone()))
                    .collect();
                for (i, id, _) in slots {
                    data.tabs[*i] = by_id
                        .remove(id)
                        .expect("the permutation contains every original ID");
                }
                true
            }
            Change::MoveMany(movement) => movement.restore(data),
            Change::Pins { before, after } => {
                let changed: HashSet<_> = after.iter().map(|(_, pin)| &pin.id).collect();
                if after
                    .iter()
                    .any(|(i, pin)| data.pinned_sites.get(*i) != Some(pin))
                    || before.iter().any(|(_, pin)| {
                        !valid_location(data, &pin.space_id, pin.folder_id.as_deref())
                            || data.pinned_sites.iter().any(|current| {
                                !changed.contains(&current.id)
                                    && current.space_id == pin.space_id
                                    && current.url == pin.url
                            })
                    })
                {
                    return false;
                }
                data.pinned_sites.retain(|pin| !changed.contains(&pin.id));
                for (i, pin) in before {
                    data.pinned_sites
                        .insert((*i).min(data.pinned_sites.len()), pin.clone());
                }
                true
            }
            Change::Space(order) => order.restore(&mut data.spaces, |s| &s.id),
            Change::Folder(order) => order.restore(&mut data.folders, |f| &f.id),
            Change::Tab(order) => order.restore(&mut data.tabs, |t| &t.id),
            Change::Pin { before, after } => {
                let Some(affected) = after.as_ref().or(before.as_ref()) else {
                    return false;
                };
                if &pin(data, &affected.1.id) != after {
                    return false;
                }
                if let Some(old) = before {
                    let site = &old.1;
                    if !valid_location(data, &site.space_id, site.folder_id.as_deref())
                        || data.pinned_sites.iter().any(|p| {
                            p.id != site.id && p.space_id == site.space_id && p.url == site.url
                        })
                    {
                        return false;
                    }
                }
                if let Some(current) = after {
                    data.pinned_sites.remove(current.0);
                }
                if let Some(old) = before {
                    data.pinned_sites
                        .insert(old.0.min(data.pinned_sites.len()), old.1.clone());
                }
                true
            }
            Change::Move {
                id,
                from,
                folder,
                to,
                new_folder,
                previous,
                was_selected,
                replacement,
            } => {
                if !valid_location(data, from, folder.as_deref())
                    || !data.tabs.iter().any(|t| {
                        &t.id == id && &t.space_id == to && &t.folder_id == new_folder && !t.private
                    })
                {
                    return false;
                }
                let action = Action::MoveTab {
                    id: id.clone(),
                    space_id: from.clone(),
                    folder_id: folder.clone(),
                };
                let Some(mut next) = reduce_edit(data, &action) else {
                    return false;
                };
                // A new selection in the destination should not change which page the source reopens.
                if *was_selected
                    && from != to
                    && &data.active_space_id != from
                    && data.active_tab_ids.get(from) == replacement.as_ref()
                {
                    next.active_tab_ids.insert(from.clone(), id.clone());
                }
                // Restore the destination's selection only if the user hasn't selected another page there.
                if from != to
                    && data.active_tab_ids.get(to) == Some(id)
                    && let Some(old) = previous
                    && next.tabs.iter().any(|t| &t.space_id == to && &t.id == old)
                {
                    next.active_tab_ids.insert(to.clone(), old.clone());
                }
                *data = next;
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::handle::BrowserStore;
    use crate::store::model::{PERSONAL_SPACE_ID as HOME, create_tab};
    use crate::store::{BrowserFolder, PinKind, TabUpdate};
    use std::sync::Arc;

    fn setup() -> (tempfile::TempDir, Arc<BrowserStore>) {
        let dir = tempfile::tempdir().unwrap();
        let store = BrowserStore::open(dir.path().to_string_lossy().into(), "first".into(), 0);
        for id in ["one", "two", "three"] {
            store.dispatch(Action::NewTab {
                tab: create_tab(id, 1, &format!("https://{id}.example/"), false, HOME),
                background: false,
            });
        }
        (dir, store)
    }

    fn pin_action(id: &str) -> Action {
        Action::PinSite {
            tab_id: id.into(),
            pin_id: format!("pin-{id}"),
            kind: PinKind::Essential,
            folder_id: None,
        }
    }

    #[test]
    fn pin_undo_is_one_shot_and_preserves_other_pins() {
        let (_dir, store) = setup();
        let edit = store.edit_tabs(pin_action("one")).unwrap();
        store.dispatch(pin_action("two"));
        assert!(store.undo_tab_edit(edit.clone()));
        assert!(!store.undo_tab_edit(edit));
        assert_eq!(store.pinned_sites(HOME.into())[0].id, "pin-two");
        store.dispatch(pin_action("one"));
        let original = store.pinned_sites(HOME.into());
        let moved = store
            .edit_tabs(Action::MovePin {
                id: "pin-one".into(),
                kind: PinKind::Row,
                folder_id: None,
                beside: Some("pin-two".into()),
                after: false,
            })
            .unwrap();
        assert_eq!(store.pinned_sites(HOME.into())[0].id, "pin-one");
        assert!(store.undo_tab_edit(moved));
        assert_eq!(store.pinned_sites(HOME.into()), original);
        let removed = store
            .edit_tabs(Action::RemovePin {
                id: "pin-two".into(),
            })
            .unwrap();
        assert!(store.undo_tab_edit(removed));
        assert_eq!(store.pinned_sites(HOME.into()), original);
    }

    #[test]
    fn reorder_keeps_navigation_and_selection() {
        let (_dir, store) = setup();
        let edit = store
            .edit_tabs(Action::ReorderTab {
                id: "one".into(),
                beside: "three".into(),
                after: true,
            })
            .unwrap();
        assert_eq!(store.tabs().last().unwrap().id, "one");
        assert_eq!(store.active_tab_id(), "three");
        store.dispatch(Action::UpdateTab {
            id: "one".into(),
            update: TabUpdate {
                title: Some("New".into()),
                ..Default::default()
            },
        });
        assert!(store.undo_tab_edit(edit));
        assert_eq!(store.tabs()[1].id, "one");
        assert_eq!(store.tabs()[1].title, "New");
        assert_eq!(store.active_tab_id(), "three");
    }

    #[test]
    fn undo_move_restores_both_space_selections_without_losing_a_new_selection() {
        let (_dir, store) = setup();
        store.dispatch(Action::CreateSpace {
            space: store.new_space("work".into(), "Work".into()),
            blank_tab: create_tab("work-page", 2, "", false, "work"),
        });
        store.dispatch(Action::SelectSpace {
            id: HOME.into(),
            blank_tab: None,
        });
        let move_tab = || {
            store
                .edit_tabs(Action::MoveTab {
                    id: "three".into(),
                    space_id: "work".into(),
                    folder_id: None,
                })
                .unwrap()
        };
        let edit = move_tab();
        assert_eq!(store.active_space_id(), "work");
        assert_eq!(store.snapshot().active_tab_ids["work"], "three");
        assert!(store.undo_tab_edit(edit));
        assert_eq!(store.active_space_id(), HOME);
        assert_eq!(store.active_tab_id(), "three");
        assert_eq!(store.snapshot().active_tab_ids["work"], "work-page");
        let edit = move_tab();
        store.dispatch(Action::ActivateTab {
            id: "work-page".into(),
            now: 3,
        });
        assert!(store.undo_tab_edit(edit));
        assert_eq!(store.active_space_id(), "work");
        assert_eq!(store.active_tab_id(), "work-page");
        assert_eq!(store.snapshot().active_tab_ids[HOME], "three");
        assert_eq!(store.space_tabs(HOME.into()).last().unwrap().id, "three");
    }

    #[test]
    fn reordering_folders_or_spaces_and_undo_keeps_renames() {
        let (_dir, store) = setup();
        for id in ["a", "b"] {
            store.dispatch(Action::NewFolder {
                folder: BrowserFolder {
                    id: id.into(),
                    space_id: HOME.into(),
                    name: id.into(),
                },
            });
        }
        let edit = store
            .edit_tabs(Action::MoveFolder {
                id: "b".into(),
                beside: "a".into(),
                after: false,
            })
            .unwrap();
        store.dispatch(Action::RenameFolder {
            id: "b".into(),
            name: "Beta".into(),
        });
        assert!(store.undo_tab_edit(edit));
        assert_eq!(store.folders(HOME.into())[1].name, "Beta");
        store.dispatch(Action::CreateSpace {
            space: store.new_space("work".into(), "Work".into()),
            blank_tab: create_tab("work-page", 2, "", false, "work"),
        });
        let edit = store
            .edit_tabs(Action::ReorderSpace {
                id: "work".into(),
                to: 0,
            })
            .unwrap();
        store.dispatch(Action::RenameSpace {
            id: "work".into(),
            name: "Office".into(),
        });
        assert!(store.undo_tab_edit(edit));
        assert_eq!(store.spaces()[1].name, "Office");
    }

    #[test]
    fn private_and_stale_edits_cannot_reappear() {
        let (_dir, store) = setup();
        store.dispatch(Action::NewTab {
            tab: create_tab("private", 2, "https://secret.example/", true, HOME),
            background: true,
        });
        assert!(store.edit_tabs(pin_action("private")).is_none());
        assert!(store.pinned_sites(HOME.into()).is_empty());
        let old = store.edit_tabs(pin_action("one")).unwrap();
        let current = store.edit_tabs(pin_action("two")).unwrap();
        assert!(!store.undo_tab_edit(old));
        let close = store
            .close_tabs(
                vec!["three".into()],
                create_tab("blank", 3, "", false, HOME),
                false,
                3,
            )
            .unwrap();
        assert!(!store.undo_tab_edit(current));
        let next = store.edit_tabs(pin_action("one")).unwrap();
        assert_eq!(store.undo_close(close), 0);
        store.clear_everything("fresh", 4);
        assert!(!store.undo_tab_edit(next));
        assert!(store.pinned_sites(HOME.into()).is_empty());
    }
}
