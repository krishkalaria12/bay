//! Local two-page layouts. The pages retain their own identity, history and grid position.
use super::{BrowserData, TabPair};
use std::collections::{HashMap, HashSet};

const MIN_RATIO: f64 = 0.3;

/// Points or dp. Zero means one page with a paired card, including on landscape phones.
/// Constrain only the rendered ratio so folding the window never edits a saved layout.
#[uniffi::export]
pub fn tab_pair_ratio(width: f64, tablet: bool, ratio: f64) -> f64 {
    if !tablet || !width.is_finite() || width < 640.0 {
        return 0.0;
    }
    let min = MIN_RATIO.max(280.0 / width);
    if ratio.is_finite() {
        ratio.clamp(min, 1.0 - min)
    } else {
        0.5
    }
}

impl TabPair {
    pub(super) fn other(&self, id: &str) -> Option<&String> {
        if id == self.left_id {
            Some(&self.right_id)
        } else if id == self.right_id {
            Some(&self.left_id)
        } else {
            None
        }
    }
}

pub(super) fn focus(data: &mut BrowserData) {
    for pair in &mut data.tab_pairs {
        if pair.other(&data.active_tab_id).is_some() {
            pair.focused_right = pair.right_id == data.active_tab_id;
        }
    }
}

pub(super) fn create(data: &mut BrowserData, left: &str, right: &str) -> Option<()> {
    let eligible = |id: &str| {
        !id.is_empty()
            && data.tabs.iter().any(|tab| {
                tab.id == id
                    && !tab.private
                    && !tab.url.is_empty()
                    && tab.space_id == data.active_space_id
            })
            && !data.tab_pairs.iter().any(|pair| pair.other(id).is_some())
    };
    if left == right || !eligible(left) || !eligible(right) {
        return None;
    }
    data.tab_pairs.push(TabPair {
        space_id: data.active_space_id.clone(),
        left_id: left.into(),
        right_id: right.into(),
        focused_right: data.active_tab_id == right,
        ratio: 0.5,
    });
    Some(())
}

/// Address the exact pair. A late drag end must never resize a new pair containing one old pane.
pub(super) fn change(
    data: &mut BrowserData,
    left: &str,
    right: &str,
    ratio: Option<f64>,
) -> Option<()> {
    let index = data.tab_pairs.iter().position(|pair| {
        pair.space_id == data.active_space_id && pair.left_id == left && pair.right_id == right
    })?;
    if let Some(ratio) = ratio {
        let pair = &mut data.tab_pairs[index];
        if !ratio.is_finite() || pair.ratio == ratio {
            return None;
        }
        pair.ratio = ratio.clamp(MIN_RATIO, 1.0 - MIN_RATIO);
    } else {
        data.tab_pairs.remove(index);
    }
    Some(())
}

pub(super) fn normalize(data: &mut BrowserData) {
    if data.tab_pairs.is_empty() {
        return;
    }
    let tabs: HashMap<_, _> = data
        .tabs
        .iter()
        .filter(|t| !t.private && !t.url.is_empty() && !t.id.is_empty())
        .map(|t| (t.id.as_str(), t.space_id.as_str()))
        .collect();
    let mut taken = HashSet::<String>::new();
    data.tab_pairs.retain(|pair| {
        let ids = [&pair.left_id, &pair.right_id];
        if pair.left_id == pair.right_id
            || !(MIN_RATIO..=1.0 - MIN_RATIO).contains(&pair.ratio)
            || ids.iter().any(|id| {
                tabs.get(id.as_str()).copied() != Some(pair.space_id.as_str())
                    || taken.contains(*id)
            })
        {
            return false;
        }
        taken.extend(ids.into_iter().cloned());
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Action;
    use crate::store::handle::{BrowserStore, STATE_FILE};
    use crate::store::model::{PERSONAL_SPACE_ID as HOME, create_tab};
    use std::sync::Arc;

    fn open(dir: &tempfile::TempDir) -> Arc<BrowserStore> {
        BrowserStore::open(dir.path().to_string_lossy().into(), "blank".into(), 0)
    }

    fn pair(left: &str, right: &str) -> Action {
        Action::PairTabs {
            left_id: left.into(),
            right_id: right.into(),
        }
    }

    fn change(ratio: Option<f64>) -> Action {
        Action::ChangeTabPair {
            left_id: "a".into(),
            right_id: "b".into(),
            ratio,
        }
    }

    fn setup() -> (tempfile::TempDir, Arc<BrowserStore>) {
        let dir = tempfile::tempdir().unwrap();
        let store = open(&dir);
        for id in ["a", "middle", "b", "last", "private"] {
            store.dispatch(Action::NewTab {
                tab: create_tab(id, 1, "https://example.org/", id == "private", HOME),
                background: id != "b",
            });
        }
        (dir, store)
    }

    #[test]
    fn fold_rotate_and_resize_preserve_the_saved_ratio() {
        assert_eq!(tab_pair_ratio(920.0, false, 0.65), 0.0);
        assert_eq!(tab_pair_ratio(639.0, true, 0.65), 0.0);
        assert_eq!(tab_pair_ratio(640.0, true, 0.65), 0.5625);
        assert_eq!(tab_pair_ratio(800.0, true, 0.3), 0.35);
        assert_eq!(tab_pair_ratio(1200.0, true, 0.65), 0.65);
        assert_eq!(tab_pair_ratio(1200.0, true, 1.0), 0.7);
        assert_eq!(tab_pair_ratio(1200.0, true, f64::NAN), 0.5);
    }

    #[test]
    fn right_commands_and_layout_survive_relaunch() {
        let (dir, store) = setup();
        assert!(store.dispatch(pair("a", "b")));
        assert!(store.dispatch(change(Some(0.62))));
        assert!(!store.dispatch(change(Some(f64::NAN))));
        store.dispatch(Action::UpdateTab {
            id: store.active_tab_id(),
            update: crate::store::TabUpdate {
                title: Some("right".into()),
                ..Default::default()
            },
        });
        store.flush().unwrap();
        let reopened = open(&dir);
        assert_eq!(reopened.active_tab_id(), "b");
        let tabs = reopened.tabs();
        assert_eq!(tabs.iter().find(|t| t.id == "b").unwrap().title, "right");
        assert_ne!(tabs.iter().find(|t| t.id == "a").unwrap().title, "right");
        let pairs = reopened.tab_pairs(HOME.into());
        assert_eq!(pairs.len(), 1);
        assert!(pairs[0].focused_right);
        assert_eq!(pairs[0].ratio, 0.62);
        reopened.dispatch(Action::ActivateTab {
            id: "a".into(),
            now: 3,
        });
        assert!(!reopened.tab_pairs(HOME.into())[0].focused_right);
        assert!(reopened.dispatch(change(None)));
        assert!(reopened.dispatch(pair("a", "last")));
        assert!(!reopened.dispatch(change(Some(0.48))));
    }

    #[test]
    fn close_either_side_preserves_partner_and_undo_restores_focus() {
        for id in ["a", "b"] {
            let (_dir, store) = setup();
            store.dispatch(pair("a", "b"));
            store.dispatch(change(Some(0.36)));
            let before = store.tab_pairs(HOME.into());
            let close = store
                .close_tabs(
                    vec![id.into()],
                    create_tab("fallback", 2, "", false, HOME),
                    true,
                    2,
                )
                .unwrap();
            assert_eq!(store.active_tab_id(), if id == "a" { "b" } else { "a" });
            assert!(store.tab_pairs(HOME.into()).is_empty());
            assert_eq!(store.undo_close(close), 1);
            assert_eq!(store.active_tab_id(), "b");
            assert_eq!(store.tab_pairs(HOME.into()), before);
        }
    }

    #[test]
    fn undo_never_steals_a_new_partner_or_selection() {
        let (_dir, store) = setup();
        store.dispatch(pair("a", "b"));
        let close = store
            .close_tabs(
                vec!["b".into()],
                create_tab("fallback", 2, "", false, HOME),
                false,
                2,
            )
            .unwrap();
        assert!(store.dispatch(pair("a", "middle")));
        store.dispatch(Action::ActivateTab {
            id: "last".into(),
            now: 3,
        });
        assert_eq!(store.undo_close(close), 1);
        assert_eq!(store.active_tab_id(), "last");
        let pairs = store.tab_pairs(HOME.into());
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].right_id, "middle");
    }

    #[test]
    fn moving_one_or_both_and_undo_respect_space_boundaries() {
        let (_dir, store) = setup();
        store.dispatch(Action::CreateSpace {
            space: store.new_space("work".into(), "Work".into()),
            blank_tab: create_tab("w", 2, "https://work.test/", false, "work"),
        });
        store.dispatch(Action::SelectSpace {
            id: HOME.into(),
            blank_tab: None,
        });
        assert!(!store.dispatch(pair("a", "w")));
        assert!(store.dispatch(pair("a", "b")));
        let saved = store.tab_pairs(HOME.into());
        for ids in [vec!["a".into()], vec!["a".into(), "b".into()]] {
            let both = ids.len() == 2;
            let edit = store
                .edit_tabs(Action::MoveTabs {
                    ids,
                    space_id: "work".into(),
                })
                .unwrap();
            assert!(store.tab_pairs(HOME.into()).is_empty());
            assert_eq!(store.tab_pairs("work".into()).len(), usize::from(both));
            assert!(store.undo_tab_edit(edit));
            assert_eq!(store.tab_pairs(HOME.into()), saved);
            assert!(store.tab_pairs("work".into()).is_empty());
        }
    }

    #[test]
    fn active_partner_is_not_archived_as_stale_and_a_blank_page_detaches() {
        let (_dir, store) = setup();
        assert!(store.dispatch(pair("a", "b")));
        assert!(store.dispatch(Action::ArchiveStale {
            now: 10 * 86_400_000
        }));
        assert_eq!(store.tab_pairs(HOME.into()).len(), 1);
        assert!(store.dispatch(Action::UpdateTab {
            id: "a".into(),
            update: crate::store::TabUpdate {
                url: Some(String::new()),
                ..Default::default()
            }
        }));
        assert!(store.tab_pairs(HOME.into()).is_empty());
    }

    #[test]
    fn legacy_and_corrupt_rows_are_local_failures() {
        let (dir, store) = setup();
        for id in ["a", "private", "missing", "blank"] {
            assert!(!store.dispatch(pair("a", id)));
        }
        store.flush().unwrap();
        let path = dir.path().join(STATE_FILE);
        let mut doc: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(doc.get("tabPairs").is_none());
        assert!(open(&dir).tab_pairs(HOME.into()).is_empty());
        doc["tabPairs"] = serde_json::json!([
            {},
            {"spaceId":"elsewhere","leftId":"a","rightId":"b","focusedRight":false,"ratio":0.5},
            {"spaceId":HOME,"leftId":"a","rightId":"b","focusedRight":false,"ratio":-1},
            {"spaceId":HOME,"leftId":"a","rightId":"b","focusedRight":false,"ratio":0.4},
            {"spaceId":HOME,"leftId":"b","rightId":"last","focusedRight":false,"ratio":0.5}
        ]);
        std::fs::write(path, doc.to_string()).unwrap();
        let reopened = open(&dir);
        let pairs = reopened.tab_pairs(HOME.into());
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].ratio, 0.4);
        assert!(pairs[0].focused_right);
        assert_eq!(reopened.tabs().len(), 5);
    }
}
