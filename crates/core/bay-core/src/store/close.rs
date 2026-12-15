//! The toast holds one reversible close. Unlike the persistent archive it can
//! distinguish two tabs showing the same address and retains their session keys.

use std::collections::{HashMap, HashSet};

use super::Action;
use super::model::archive_tabs;
use super::types::{BrowserData, BrowserTab};

#[derive(uniffi::Object)]
pub struct TabClose {
    tabs: Vec<BrowserTab>,
    // The original order in this Space includes the survivors, used as anchors.
    order: Vec<String>,
    selected: Option<String>,
    replacement: String,
    fallback: BrowserTab,
    archived: bool,
    links: super::grid::Links,
}

impl TabClose {
    pub(super) fn apply(
        data: &mut BrowserData,
        ids: &[String],
        fallback: BrowserTab,
        archive: bool,
        now: i64,
    ) -> Option<Self> {
        let space = &fallback.space_id;
        let ids: HashSet<_> = ids.iter().collect();
        let closing = |tab: &BrowserTab| &tab.space_id == space && ids.contains(&tab.id);
        if fallback.private
            || !fallback.url.is_empty()
            || !data.tabs.iter().any(closing)
            || data.tabs.iter().any(|tab| tab.id == fallback.id)
        {
            return None;
        }
        let mut order = Vec::new();
        let mut tabs = Vec::new();
        let selected = if &data.active_space_id == space {
            Some(&data.active_tab_id)
        } else {
            data.active_tab_ids.get(space)
        };
        let mut before = None;
        let mut after = None;
        let mut seen_selection = false;
        for tab in data.tabs.iter().filter(|tab| &tab.space_id == space) {
            seen_selection |= Some(&tab.id) == selected;
            if !closing(tab) {
                if seen_selection {
                    after.get_or_insert(&tab.id);
                } else {
                    before = Some(&tab.id);
                }
            } else if tab.private || tab.url.is_empty() {
                continue;
            } else {
                tabs.push(tab.clone());
            }
            order.push(tab.id.clone());
        }
        let selected = selected
            .filter(|id| tabs.iter().any(|tab| &tab.id == *id))
            .cloned();
        let partner = selected
            .as_ref()
            .and_then(|id| data.tab_pairs.iter().find_map(|pair| pair.other(id)))
            .filter(|id| !ids.contains(id));
        let replacement = partner
            .or(after)
            .or(before)
            .cloned()
            .unwrap_or_else(|| fallback.id.clone());
        let before = super::grid::Metadata::read(data);
        data.tabs.retain(|tab| !closing(tab));
        super::grid::normalize(data);
        if replacement == fallback.id {
            data.tabs.push(fallback.clone());
        }
        data.active_tab_ids
            .insert(space.clone(), replacement.clone());
        if &data.active_space_id == space {
            data.active_tab_id = replacement.clone();
        }
        if archive && !tabs.is_empty() {
            data.archive = archive_tabs(&data.archive, &tabs, now);
        }
        Some(Self {
            tabs,
            order,
            selected,
            replacement,
            fallback,
            archived: archive,
            links: before.diff(data),
        })
    }

    pub(super) fn count(&self) -> u32 {
        self.tabs.len() as u32
    }

    pub(super) fn invalidated_by(&self, action: &Action) -> bool {
        match action {
            Action::DeleteSpace { id, .. } => *id == self.fallback.space_id,
            Action::ClearArchive { space_id } => {
                self.archived
                    && space_id
                        .as_ref()
                        .is_none_or(|s| *s == self.fallback.space_id)
            }
            Action::RemoveArchived { id } | Action::RestoreTab { id, .. } => {
                self.archived && self.tabs.iter().any(|tab| tab.id == *id)
            }
            _ => false,
        }
    }

    pub(super) fn restore(&self, data: &mut BrowserData) -> bool {
        let space = &self.fallback.space_id;
        if self.tabs.is_empty() || !data.spaces.iter().any(|s| &s.id == space) {
            return false;
        }
        let restored: HashSet<_> = self.tabs.iter().map(|tab| &tab.id).collect();
        if data.tabs.iter().any(|tab| restored.contains(&tab.id)) {
            return false;
        }
        // Never discard a new page the user opened in the generated blank tab.
        data.tabs.retain(|tab| tab != &self.fallback);
        // Group runs of missing cards by their nearest surviving neighbor. Rebuild
        // once, preserving any tabs opened or moved since the close.
        let positions: HashMap<_, _> = data
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| &t.space_id == space)
            .map(|(i, t)| (&t.id, i))
            .collect();
        let mut inserts = HashMap::<usize, Vec<BrowserTab>>::new();
        let mut previous = None;
        let mut run = Vec::new();
        let mut pending = self.tabs.iter().peekable();
        for id in &self.order {
            if let Some(tab) = pending.next_if(|tab| &tab.id == id) {
                let mut tab = tab.clone();
                tab.folder_id = tab.folder_id.filter(|folder| {
                    data.folders
                        .iter()
                        .any(|f| &f.space_id == space && &f.id == folder)
                });
                run.push(tab);
            } else if let Some(&pos) = positions.get(id) {
                if !run.is_empty() {
                    inserts
                        .entry(previous.unwrap_or(pos))
                        .or_default()
                        .append(&mut run);
                }
                previous = Some(pos + 1);
            }
        }
        if !run.is_empty() {
            let at = previous
                .or_else(|| positions.values().min().copied())
                .unwrap_or(data.tabs.len());
            inserts.entry(at).or_default().append(&mut run);
        }
        let end = data.tabs.len();
        let mut tabs = Vec::with_capacity(end + self.tabs.len());
        for (index, tab) in data.tabs.drain(..).enumerate() {
            if let Some(batch) = inserts.remove(&index) {
                tabs.extend(batch);
            }
            tabs.push(tab);
        }
        if let Some(batch) = inserts.remove(&end) {
            tabs.extend(batch);
        }
        data.tabs = tabs;
        self.links.restore(data);
        if self.archived {
            data.archive
                .retain(|entry| !restored.contains(&entry.tab.id));
        }
        // Respect a new selection or a Space switch made while Undo was visible.
        let still_on_replacement = data.active_tab_ids.get(space) == Some(&self.replacement);
        let used_fallback = data.tabs.iter().any(|t| t.id == self.fallback.id);
        if still_on_replacement && !used_fallback {
            let target = self
                .selected
                .as_ref()
                .or_else(|| (self.replacement == self.fallback.id).then(|| &self.tabs[0].id));
            if let Some(id) = target {
                data.active_tab_ids.insert(space.clone(), id.clone());
                if &data.active_space_id == space {
                    data.active_tab_id = id.clone();
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::handle::BrowserStore;
    use crate::store::model::{PERSONAL_SPACE_ID, create_tab};
    use std::sync::Arc;

    fn tab(id: &str) -> BrowserTab {
        create_tab(
            id,
            1,
            &format!("https://{id}.example/"),
            false,
            PERSONAL_SPACE_ID,
        )
    }

    fn blank() -> BrowserTab {
        create_tab("fallback", 2, "", false, PERSONAL_SPACE_ID)
    }

    fn setup() -> (tempfile::TempDir, Arc<BrowserStore>) {
        let dir = tempfile::tempdir().unwrap();
        let store = BrowserStore::open(dir.path().to_string_lossy().into(), "first".into(), 0);
        for id in ["left", "middle", "right"] {
            store.dispatch(Action::NewTab {
                tab: tab(id),
                background: false,
            });
        }
        (dir, store)
    }

    #[test]
    fn background_close_preserves_selection_and_the_session_key() {
        let (_dir, store) = setup();
        let original = store.tabs();
        let close = store
            .close_tabs(vec!["middle".into()], blank(), false, 2)
            .unwrap();
        assert_eq!(store.active_tab_id(), "right");
        assert!(store.archive(PERSONAL_SPACE_ID.into()).is_empty());
        assert_eq!(store.undo_close(close.clone()), 1);
        assert_eq!(store.undo_close(close), 0);
        assert_eq!(store.tabs(), original);
        assert_eq!(store.active_tab_id(), "right");
    }

    #[test]
    fn a_private_or_blank_close_leaves_the_visible_undo_working() {
        let (_dir, store) = setup();
        let mut private = tab("private");
        private.private = true;
        store.dispatch(Action::NewTab {
            tab: private,
            background: true,
        });
        let close = store
            .close_tabs(vec!["middle".into()], blank(), false, 2)
            .unwrap();
        for id in ["private", "first"] {
            assert!(
                store
                    .close_tabs(vec![id.into()], blank(), true, 3)
                    .is_none()
            );
        }
        assert_eq!(store.undo_close(close), 1);
        assert_eq!(store.tabs(), [tab("left"), tab("middle"), tab("right")]);
        assert!(store.archive(PERSONAL_SPACE_ID.into()).is_empty());
    }

    #[test]
    fn active_middle_and_last_card_recover_their_exact_slots() {
        for id in ["middle", "right"] {
            let (_dir, store) = setup();
            store.dispatch(Action::ActivateTab {
                id: id.into(),
                now: 2,
            });
            let original = store.tabs();
            let close = store.close_tabs(vec![id.into()], blank(), true, 3).unwrap();
            assert_eq!(
                store.active_tab_id(),
                if id == "right" { "middle" } else { "right" }
            );
            assert_eq!(store.undo_close(close), 1);
            assert_eq!(store.tabs(), original);
            assert_eq!(store.active_tab_id(), id);
            assert!(store.archive(PERSONAL_SPACE_ID.into()).is_empty());
        }
    }

    #[test]
    fn batch_keeps_duplicates_and_skips_private_and_blank_tabs_in_one_revision() {
        let (_dir, store) = setup();
        let mut duplicate = tab("duplicate");
        duplicate.url = tab("left").url;
        duplicate.snapshot = Some("saved-image".into());
        store.dispatch(Action::NewTab {
            tab: duplicate,
            background: false,
        });
        let expected = store.tabs()[1..].to_vec();
        let mut private = tab("private");
        private.private = true;
        store.dispatch(Action::NewTab {
            tab: private,
            background: true,
        });
        let revision = store.revision();
        let ids = store.tabs().into_iter().rev().map(|tab| tab.id).collect();
        let close = store.close_tabs(ids, blank(), true, 3).unwrap();
        assert_eq!(store.revision(), revision + 1);
        assert_eq!(store.tabs(), [blank()]);
        assert_eq!(store.archive(PERSONAL_SPACE_ID.into()).len(), 3);
        assert_eq!(store.undo_close(close), 4);
        assert_eq!(store.revision(), revision + 2);
        assert_eq!(store.tabs(), expected);
        assert_eq!(store.active_tab_id(), "duplicate");
    }

    #[test]
    fn undo_keeps_other_spaces_and_new_foreground_work_intact() {
        let (_dir, store) = setup();
        let original = store.tabs();
        let close = store
            .close_tabs(vec!["left".into(), "right".into()], blank(), true, 3)
            .unwrap();
        let other = store.new_space("other".into(), "Other".into());
        store.dispatch(Action::CreateSpace {
            space: other,
            blank_tab: create_tab("other-tab", 4, "", false, "other"),
        });
        assert_eq!(store.undo_close(close), 2);
        assert_eq!(store.active_space_id(), "other");
        assert_eq!(store.active_tab_id(), "other-tab");
        assert_eq!(store.space_tabs(PERSONAL_SPACE_ID.into()), original);
        store.dispatch(Action::SelectSpace {
            id: PERSONAL_SPACE_ID.into(),
            blank_tab: None,
        });
        assert_eq!(store.active_tab_id(), "right");
        let close = store
            .close_tabs(vec!["right".into()], blank(), false, 5)
            .unwrap();
        store.dispatch(Action::NewTab {
            tab: tab("later"),
            background: false,
        });
        assert_eq!(store.undo_close(close), 1);
        assert_eq!(store.active_tab_id(), "later");
        assert_eq!(&store.tabs()[..4], original);
    }

    #[test]
    fn a_page_loaded_into_the_fallback_survives_undo() {
        let (_dir, store) = setup();
        let ids = store.tabs().into_iter().map(|tab| tab.id).collect();
        let close = store.close_tabs(ids, blank(), true, 3).unwrap();
        store.dispatch(Action::UpdateTab {
            id: "fallback".into(),
            update: crate::store::TabUpdate {
                url: Some("https://new.example/".into()),
                ..Default::default()
            },
        });
        assert_eq!(store.undo_close(close), 3);
        assert_eq!(store.active_tab_id(), "fallback");
        assert_eq!(store.tabs().last().unwrap().url, "https://new.example/");
    }

    #[test]
    fn clearing_data_and_replacing_the_toast_invalidate_old_handles() {
        let (_dir, store) = setup();
        let old = store
            .close_tabs(vec!["middle".into()], blank(), false, 2)
            .unwrap();
        let latest = store
            .close_tabs(vec!["right".into()], blank(), true, 3)
            .unwrap();
        assert_eq!(store.undo_close(old), 0);
        store.reset("fresh".into(), 4);
        assert_eq!(store.undo_close(latest), 0);
        assert_eq!(store.tabs().len(), 1);
    }
}
