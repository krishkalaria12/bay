//! Private is a place of its own, not a space. Its tabs live apart from the spaces' `tabs`, so no list, group, pair,
//! pin, search, sync, export or saved document can hold one, and it isn't saved: it ends with the process.

use super::handle::BrowserStore;
use super::model::update_tab;
use super::{Action, BrowserData, BrowserTab};

/// The `space_id` of every private tab. No space has it.
pub const PRIVATE_SPACE_ID: &str = "private";

/// Private's tabs in the order they opened, the one last shown, and whether Private is on screen instead of a space.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PrivateSide {
    pub(crate) tabs: Vec<BrowserTab>,
    pub(crate) active: Option<String>,
    pub(crate) showing: bool,
}

impl PrivateSide {
    pub(super) fn holds(&self, id: &str) -> bool {
        self.tabs.iter().any(|tab| tab.id == id)
    }

    fn open(&mut self, tab: &BrowserTab, background: bool) {
        self.tabs.push(BrowserTab {
            space_id: PRIVATE_SPACE_ID.into(),
            folder_id: None,
            snapshot: None,
            ..tab.clone()
        });
        if !background || self.active.is_none() {
            self.active = Some(tab.id.clone());
        }
        self.showing |= !background;
    }

    /// Closes the tabs among `ids` that are private and says how many were. The neighbor takes the screen, the next
    /// one first; with none left, the space underneath does.
    pub(super) fn close(&mut self, ids: &[String]) -> u32 {
        let closing = |tab: &BrowserTab| ids.contains(&tab.id);
        let count = self.tabs.iter().filter(|tab| closing(tab)).count();
        if count == 0 {
            return 0;
        }
        let place = self
            .tabs
            .iter()
            .position(|tab| Some(&tab.id) == self.active.as_ref())
            .unwrap_or_default();
        let (before, after) = self.tabs.split_at(place);
        self.active = after
            .iter()
            .chain(before.iter().rev())
            .find(|tab| !closing(tab))
            .map(|tab| tab.id.clone());
        self.tabs.retain(|tab| !closing(tab));
        self.showing &= !self.tabs.is_empty();
        count as u32
    }
}

impl BrowserData {
    /// The tab on screen: Private's when it is showing and has one, else the current space's.
    pub(crate) fn shown_tab_id(&self) -> &str {
        self.private
            .active
            .as_deref()
            .filter(|_| self.private.showing)
            .unwrap_or(&self.active_tab_id)
    }

    pub(super) fn shown_tab(&self) -> Option<&BrowserTab> {
        let id = self.shown_tab_id();
        self.all_tabs().find(|tab| tab.id == id)
    }

    /// Both sides' tabs, for finding one by its id. Nothing shows this list.
    pub(super) fn all_tabs(&self) -> impl Iterator<Item = &BrowserTab> {
        self.tabs.iter().chain(&self.private.tabs)
    }
}

/// Whether an action is about a private tab, so the spaces have no part in it.
pub(super) fn concerns(data: &BrowserData, action: &Action) -> bool {
    match action {
        Action::NewTab { tab, .. } => tab.private,
        Action::ActivateTab { id, .. }
        | Action::UpdateTab { id, .. }
        | Action::CloseTab { id, .. } => data.private.holds(id),
        _ => false,
    }
}

/// Applies an action that concerns only Private, without copying the spaces.
pub(super) fn apply_in_place(data: &mut BrowserData, action: &Action) -> bool {
    match action {
        Action::NewTab { tab, background } => {
            if data.all_tabs().any(|other| other.id == tab.id) {
                return false;
            }
            data.private.open(tab, *background);
            true
        }
        Action::ActivateTab { id, now } => {
            let side = &mut data.private;
            let Some(tab) = side.tabs.iter_mut().find(|tab| tab.id == *id) else {
                return false;
            };
            tab.last_visit = *now;
            side.active = Some(id.clone());
            side.showing = true;
            true
        }
        Action::UpdateTab { id, update } => data
            .private
            .tabs
            .iter_mut()
            .find(|tab| tab.id == *id)
            .is_some_and(|tab| update_tab(tab, update)),
        // Private tabs leave nothing behind, so the fallback has no use here.
        Action::CloseTab { id, .. } => data.private.close(std::slice::from_ref(id)) > 0,
        _ => false,
    }
}

/// Whether an action puts one of a space's tabs on screen, which leaves Private.
pub(super) fn leaves(action: &Action) -> bool {
    match action {
        Action::NewTab { background, .. } => !background,
        Action::ActivateTab { .. }
        | Action::SelectSpace { .. }
        | Action::CreateSpace { .. }
        | Action::RestoreTab { .. } => true,
        _ => false,
    }
}

#[uniffi::export]
impl BrowserStore {
    /// Whether Private is on screen, rather than the current space.
    pub fn showing_private(&self) -> bool {
        self.read(|data| data.private.showing)
    }

    /// Goes to Private: the private tab last shown, or its empty tab view when there is none.
    pub fn show_private(&self) -> bool {
        self.edit(|data| !std::mem::replace(&mut data.private.showing, true))
    }

    /// Goes back to the space and tab underneath. The private tabs stay open.
    pub fn leave_private(&self) -> bool {
        self.edit(|data| std::mem::take(&mut data.private.showing))
    }

    /// The private tabs, in the order they opened.
    pub fn private_tabs(&self) -> Vec<BrowserTab> {
        self.read(|data| data.private.tabs.clone())
    }

    pub fn private_tab_count(&self) -> u32 {
        self.read(|data| data.private.tabs.len() as u32)
    }

    /// Closes private tabs and says how many. There is no undo: Bay keeps nothing to bring back.
    pub fn close_private_tabs(&self, ids: Vec<String>) -> u32 {
        let mut closed = 0;
        self.edit(|data| {
            closed = data.private.close(&ids);
            closed > 0
        });
        closed
    }

    /// Closes every private tab and goes back to the space underneath.
    pub fn close_all_private_tabs(&self) -> u32 {
        let mut closed = 0;
        self.edit(|data| {
            closed = data.private.tabs.len() as u32;
            let was = std::mem::take(&mut data.private);
            was != PrivateSide::default()
        });
        closed
    }

    /// The tabs of the side showing: Private's, or the current space's. Neighbors, counts and the tab view read this,
    /// so none of them crosses.
    pub fn side_tabs(&self) -> Vec<BrowserTab> {
        self.read(|data| {
            if data.private.showing {
                return data.private.tabs.clone();
            }
            data.tabs
                .iter()
                .filter(|tab| tab.space_id == data.active_space_id)
                .cloned()
                .collect()
        })
    }

    /// Opens `tab` on its own side and closes the empty tab the search began in, in one change: what the glasses in the
    /// search field do to a new tab. A space keeps its only tab.
    pub fn open_across(&self, tab: BrowserTab, leaving: String) -> bool {
        self.edit(|data| {
            let action = Action::NewTab {
                tab,
                background: false,
            };
            let Some(next) = super::reduce(data, &action) else {
                return false;
            };
            *data = next.without_empty(&leaving);
            true
        })
    }
}

impl BrowserData {
    /// Closes a tab with no page, unless its space has no other.
    fn without_empty(self, id: &str) -> Self {
        let Some(empty) = self
            .all_tabs()
            .find(|tab| tab.id == id && tab.url.is_empty())
        else {
            return self;
        };
        let spare = empty.private
            || self
                .tabs
                .iter()
                .any(|tab| tab.space_id == empty.space_id && tab.id != id);
        let close = Action::CloseTab {
            id: id.into(),
            now: empty.last_visit,
            fallback: empty.clone(),
        };
        spare
            .then(|| super::reduce(&self, &close))
            .flatten()
            .unwrap_or(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::mobile_commands::AddressScope;
    use crate::store::model::{PERSONAL_SPACE_ID as HOME, create_tab, persisted_browser_data};
    use crate::store::{PinKind, SpaceColor, TabUpdate};
    use std::collections::HashSet;
    use std::sync::Arc;

    fn open() -> (tempfile::TempDir, Arc<BrowserStore>) {
        let dir = tempfile::tempdir().unwrap();
        let store = BrowserStore::open(dir.path().to_string_lossy().into(), "first".into(), 0);
        (dir, store)
    }

    fn add(store: &BrowserStore, id: &str, private: bool, background: bool) -> bool {
        let url = format!(
            "https://{}.example/{id}",
            if private { "secret" } else { "plain" }
        );
        store.dispatch(Action::NewTab {
            tab: create_tab(id, 1, &url, private, &store.active_space_id()),
            background,
        })
    }

    fn close(store: &BrowserStore, id: &str) -> bool {
        store.dispatch(Action::CloseTab {
            id: id.into(),
            now: 9,
            fallback: create_tab("fallback", 9, "", false, HOME),
        })
    }

    fn ids(tabs: &[BrowserTab]) -> Vec<&str> {
        tabs.iter().map(|tab| tab.id.as_str()).collect()
    }

    #[test]
    fn private_opens_apart_and_its_last_tab_gives_the_space_back() {
        let (_dir, store) = open();
        add(&store, "a", false, false);
        add(&store, "b", false, false);
        store.jump_tab(false, 2);
        assert!(add(&store, "p", true, false));
        assert!(!add(&store, "p", false, false) && !add(&store, "a", true, false));
        assert!(add(&store, "q", true, false));
        assert!(store.showing_private());
        assert_eq!(store.active_tab_id(), "q");
        assert_eq!(ids(&store.side_tabs()), ["p", "q"]);
        assert_eq!(ids(&store.space_tabs(HOME.into())), ["first", "a", "b"]);
        assert!(
            store
                .private_tabs()
                .iter()
                .all(|tab| tab.space_id == PRIVATE_SPACE_ID)
        );

        // The number survives a look at the space, and Private reopens where it was.
        assert!(store.jump_tab(false, 3));
        assert!(store.leave_private() && !store.leave_private());
        assert_eq!(
            (store.active_tab_id().as_str(), store.private_tab_count()),
            ("a", 2)
        );
        assert!(store.can_jump_tab(true));
        assert!(store.show_private() && !store.show_private());
        assert_eq!(store.active_tab_id(), "p");
        assert!(!store.can_jump_tab(false));

        assert!(close(&store, "p"));
        assert_eq!(store.active_tab_id(), "q");
        assert!(
            store
                .close_tabs(
                    vec!["q".into()],
                    create_tab("fallback", 9, "", false, HOME),
                    true,
                    9
                )
                .is_none()
        );
        assert!(!store.showing_private());
        assert_eq!(store.active_tab_id(), "a");
        assert!(store.archive(HOME.into()).is_empty());
        assert_eq!(store.space_tabs(HOME.into()).len(), 3);
    }

    #[test]
    fn an_empty_private_shows_no_tab_and_closing_all_leaves_it() {
        let (_dir, store) = open();
        add(&store, "a", false, false);
        assert!(store.show_private());
        assert!(store.side_tabs().is_empty());
        assert!(!store.can_jump_tab(false));
        // A private link opened behind it doesn't take the screen from a space, but is there to come back to.
        store.leave_private();
        add(&store, "behind", true, true);
        assert!(!store.showing_private());
        assert_eq!(store.active_tab_id(), "a");
        store.show_private();
        assert_eq!(store.active_tab_id(), "behind");
        for id in ["p", "q"] {
            add(&store, id, true, true);
        }
        assert_eq!(store.active_tab_id(), "behind");
        assert_eq!(
            store.close_private_tabs(vec!["behind".into(), "a".into()]),
            1
        );
        assert_eq!(store.active_tab_id(), "p");
        assert_eq!(store.close_all_private_tabs(), 2);
        assert!(!store.showing_private());
        assert_eq!(store.close_all_private_tabs(), 0);
        assert_eq!(ids(&store.tabs()), ["first", "a"]);
    }

    #[test]
    fn a_normal_tab_opened_from_private_goes_to_the_space_underneath() {
        let (_dir, store) = open();
        add(&store, "p", true, false);
        store.dispatch(Action::NewTab {
            tab: create_tab("out", 2, "https://a.example/", false, PRIVATE_SPACE_ID),
            background: false,
        });
        assert!(!store.showing_private());
        assert_eq!(store.active_tab_id(), "out");
        assert_eq!(ids(&store.side_tabs()), ["first", "out"]);
    }

    #[test]
    fn reselecting_the_underlying_tab_leaves_private_even_at_the_same_time() {
        let (_dir, store) = open();
        add(&store, "p", true, false);
        let select = Action::ActivateTab {
            id: "first".into(),
            now: 0,
        };
        assert!(store.dispatch(select.clone()));
        assert!(!store.showing_private());
        assert_eq!(store.active_tab_id(), "first");
        assert!(!store.dispatch(select));
    }

    #[test]
    fn whatever_shows_a_spaces_tab_leaves_private_and_nothing_behind_it_does() {
        let (_dir, store) = open();
        add(&store, "a", false, false);
        add(&store, "p", true, false);
        close(&store, "a");
        add(&store, "behind", false, true);
        assert!(store.showing_private());
        let steps = [
            Action::SelectSpace {
                id: HOME.into(),
                blank_tab: None,
            },
            Action::ActivateTab {
                id: "first".into(),
                now: 2,
            },
            Action::RestoreTab {
                id: "a".into(),
                restored_id: "again".into(),
                now: 3,
            },
            Action::CreateSpace {
                space: store.new_space("work".into(), "Work".into()),
                blank_tab: create_tab("start", 4, "", false, "work"),
            },
        ];
        for action in steps {
            store.show_private();
            assert_eq!(store.active_tab_id(), "p");
            assert!(store.dispatch(action.clone()));
            assert!(!store.showing_private(), "{action:?}");
            assert_eq!(store.private_tab_count(), 1);
        }
    }

    #[test]
    fn a_search_switched_to_the_other_side_leaves_no_empty_tab_behind() {
        let (_dir, store) = open();
        add(&store, "a", false, false);
        store.dispatch(Action::NewTab {
            tab: create_tab("empty", 2, "", false, HOME),
            background: false,
        });
        let revision = store.revision();
        let tab = |id: &str, private| create_tab(id, 3, "https://x.example/", private, HOME);
        assert!(store.open_across(tab("p", true), "empty".into()));
        assert_eq!(store.revision(), revision + 1);
        assert_eq!(ids(&store.side_tabs()), ["p"]);
        assert_eq!(ids(&store.space_tabs(HOME.into())), ["first", "a"]);

        store.dispatch(Action::NewTab {
            tab: create_tab("blank", 4, "", true, HOME),
            background: false,
        });
        assert!(store.open_across(tab("b", false), "blank".into()));
        assert!(!store.showing_private());
        assert_eq!(ids(&store.private_tabs()), ["p"]);
        // A tab with a page stays, and so does a space's only tab.
        assert!(store.open_across(tab("q", true), "b".into()));
        store.close_tabs(
            vec!["first".into(), "a".into(), "b".into()],
            create_tab("only", 5, "", false, HOME),
            false,
            5,
        );
        assert!(store.open_across(tab("r", true), "only".into()));
        assert_eq!(ids(&store.space_tabs(HOME.into())), ["only"]);
    }

    /// Small steps of a generator, so a failure repeats.
    struct Steps(u64);

    impl Steps {
        fn at(&mut self, length: usize) -> usize {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut n = self.0;
            n = (n ^ (n >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            n = (n ^ (n >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            ((n ^ (n >> 31)) % length as u64) as usize
        }

        fn tab(&mut self, store: &BrowserStore) -> String {
            let tabs = store.tabs();
            tabs[self.at(tabs.len())].id.clone()
        }

        fn space(&mut self, store: &BrowserStore) -> String {
            let spaces = store.spaces();
            spaces[self.at(spaces.len())].id.clone()
        }
    }

    /// One random thing someone could do, on either side or across them.
    fn step(store: &BrowserStore, steps: &mut Steps, n: usize) {
        let now = n as i64;
        let (one, two) = (steps.tab(store), steps.tab(store));
        let space = steps.space(store);
        let blank = |space: &str| create_tab(&format!("blank-{n}"), now, "", false, space);
        let action = match steps.at(26) {
            0..=2 => {
                add(store, &format!("n{n}"), false, steps.at(3) == 0);
                return;
            }
            3..=5 => {
                add(store, &format!("p{n}"), true, steps.at(3) == 0);
                return;
            }
            6 => {
                store.show_private();
                return;
            }
            7 => {
                store.leave_private();
                return;
            }
            8 => {
                store.close_private_tabs(vec![one, two]);
                return;
            }
            9 if steps.at(4) == 0 => {
                store.close_all_private_tabs();
                return;
            }
            10 => {
                store.close_tabs(vec![one, two], blank(&space), true, now);
                return;
            }
            11 => {
                let close = store.close_tabs(vec![one, two], blank(&space), false, now);
                add(store, &format!("n{n}"), false, true);
                close.map(|close| store.undo_close(close));
                return;
            }
            12 => {
                let close = store.archive_space(space, format!("start-{n}"), now);
                close.map(|close| store.undo_close(close));
                return;
            }
            13 => {
                let before = store.showing_private();
                store.jump_tab(steps.at(2) == 0, now);
                return assert_eq!(store.showing_private(), before);
            }
            14 => {
                let private = steps.at(2) == 0;
                let tab = create_tab(&format!("x{n}"), now, "", private, &space);
                store.open_across(tab, one);
                return;
            }
            15 => Action::SelectSpace {
                id: space.clone(),
                blank_tab: Some(blank(&space)),
            },
            16 if store.spaces().len() < 4 => Action::CreateSpace {
                space: store.new_space(format!("s{n}"), "Space".into()),
                blank_tab: blank(&format!("s{n}")),
            },
            17 => Action::DeleteSpace {
                blank_tab: blank(&space),
                id: space,
            },
            18 => Action::MoveTab {
                id: one,
                space_id: space,
                folder_id: None,
            },
            19 => {
                let edit = store.edit_tabs(Action::MoveTabs {
                    ids: vec![one],
                    space_id: space,
                });
                if steps.at(2) == 0 {
                    edit.map(|edit| store.undo_tab_edit(edit));
                }
                return;
            }
            20 => Action::GroupTabs {
                ids: vec![one, two],
                group_id: format!("g{n}"),
                title: "Group".into(),
                color: SpaceColor::Violet,
                collapsed: false,
            },
            21 => Action::PairTabs {
                left_id: one,
                right_id: two,
            },
            22 => Action::PinSite {
                tab_id: one,
                pin_id: format!("pin-{n}"),
                kind: PinKind::Essential,
                folder_id: None,
            },
            23 => match store.archive(space).first() {
                Some(entry) => Action::RestoreTab {
                    id: entry.tab.id.clone(),
                    restored_id: format!("back-{n}"),
                    now,
                },
                None => return,
            },
            24 => Action::CloseTab {
                fallback: blank(HOME),
                id: one,
                now,
            },
            _ => Action::ActivateTab { id: one, now },
        };
        store.dispatch(action);
    }

    fn check(store: &BrowserStore) {
        let data = store.snapshot();
        let side = &data.private;
        assert!(data.tabs.iter().all(|tab| !tab.private));
        assert!(
            side.tabs
                .iter()
                .all(|tab| tab.private && tab.space_id == PRIVATE_SPACE_ID)
        );
        let all: HashSet<_> = data.all_tabs().map(|tab| &tab.id).collect();
        assert_eq!(all.len(), data.all_tabs().count());

        // Each side has a tab on screen of its own, and the space's is in the space showing.
        assert_eq!(side.active.is_none(), side.tabs.is_empty());
        assert!(side.active.as_ref().is_none_or(|id| side.holds(id)));
        assert!(data.spaces.iter().any(|s| s.id == data.active_space_id));
        assert!(
            data.tabs
                .iter()
                .any(|tab| tab.id == data.active_tab_id && tab.space_id == data.active_space_id)
        );
        assert_eq!(
            data.active_tab_ids.get(&data.active_space_id),
            Some(&data.active_tab_id)
        );
        assert_eq!(
            side.holds(&store.active_tab_id()),
            store.showing_private() && store.private_tab_count() > 0
        );
        assert!(
            store
                .side_tabs()
                .iter()
                .all(|tab| tab.private == store.showing_private())
        );

        // Nothing the spaces keep, save or sync names a private page.
        let kept = serde_json::to_string(&data).unwrap();
        assert!(!kept.contains("secret") && !kept.contains(PRIVATE_SPACE_ID));
        assert_eq!(persisted_browser_data(&data).tabs, data.tabs);
        for private in [false, true] {
            let pages = store
                .suggestions("example".into(), vec![], None, 0., private)
                .items;
            let tabs = store.local_suggestions(AddressScope::Tabs, "", private);
            let wrong = if private { "plain" } else { "secret" };
            assert!(!format!("{pages:?}{tabs:?}").contains(wrong));
        }
    }

    #[test]
    fn no_run_of_actions_mixes_the_two_sides() {
        for seed in 0..60 {
            let (_dir, store) = open();
            let mut steps = Steps(seed);
            for n in 0..80 {
                step(&store, &mut steps, n);
                check(&store);
            }
        }
    }

    #[test]
    fn a_private_page_can_change_without_touching_the_spaces() {
        let (_dir, store) = open();
        add(&store, "p", true, false);
        let update = |title: &str| {
            store.dispatch(Action::UpdateTab {
                id: "p".into(),
                update: TabUpdate {
                    title: Some(title.into()),
                    ..Default::default()
                },
            })
        };
        assert!(update("Quiet") && !update("Quiet"));
        assert_eq!(store.private_tabs()[0].title, "Quiet");
    }
}
