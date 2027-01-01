//! Which parts of the store a change moved. The phone apps read back only those after each change, and the search
//! field keeps its index while nothing in it changed: a download's progress says nothing about the tabs.

use std::ops::{BitOr, BitOrAssign};

use super::{Action, TabUpdate};

/// The store's revision (`BrowserStore::revision`) at the last change to each of its parts. A part whose number stays
/// the same reads the same; a number that moved only says that it may not.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, uniffi::Record)]
pub struct StoreRevisions {
    /// Every change, also those to what has no number of its own (link routes, when Bay was left).
    pub store: u64,
    pub spaces: u64,
    /// Every space's tabs and the private ones, which of them is showing, and the space or Private on screen.
    pub tabs: u64,
    /// The pinned sites, their folders and tabs, the tab groups and pairs.
    pub pins: u64,
    pub preferences: u64,
    pub downloads: u64,
    pub favicons: u64,
    pub bookmarks: u64,
    pub history: u64,
    pub archive: u64,
}

/// A set of the parts `StoreRevisions` numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Parts(u16);

impl Parts {
    pub(crate) const NONE: Self = Self(0);
    pub(crate) const SPACES: Self = Self(1);
    pub(crate) const TABS: Self = Self(1 << 1);
    pub(crate) const PINS: Self = Self(1 << 2);
    pub(crate) const PREFERENCES: Self = Self(1 << 3);
    pub(crate) const DOWNLOADS: Self = Self(1 << 4);
    pub(crate) const FAVICONS: Self = Self(1 << 5);
    pub(crate) const BOOKMARKS: Self = Self(1 << 6);
    pub(crate) const HISTORY: Self = Self(1 << 7);
    pub(crate) const ARCHIVE: Self = Self(1 << 8);
    /// For a change that isn't an action, or reaches everywhere.
    pub(crate) const ALL: Self = Self((1 << 9) - 1);

    /// Whether all of `other` is in here.
    pub(super) fn holds(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

impl BitOr for Parts {
    type Output = Self;
    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl BitOrAssign for Parts {
    fn bitor_assign(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

impl StoreRevisions {
    /// Counts a change to `parts`.
    pub(super) fn advance(&mut self, parts: Parts) {
        self.store += 1;
        for (part, number) in [
            (Parts::SPACES, &mut self.spaces),
            (Parts::TABS, &mut self.tabs),
            (Parts::PINS, &mut self.pins),
            (Parts::PREFERENCES, &mut self.preferences),
            (Parts::DOWNLOADS, &mut self.downloads),
            (Parts::FAVICONS, &mut self.favicons),
            (Parts::BOOKMARKS, &mut self.bookmarks),
            (Parts::HISTORY, &mut self.history),
            (Parts::ARCHIVE, &mut self.archive),
        ] {
            if parts.holds(part) {
                *number = self.store;
            }
        }
    }

    /// Whether what the search field looks through, and how it ranks and names it, is the same at both.
    pub(crate) fn same_search(&self, other: &Self) -> bool {
        let parts = |of: &Self| {
            (
                of.spaces,
                of.tabs,
                of.pins,
                of.preferences,
                of.bookmarks,
                of.history,
                of.archive,
            )
        };
        parts(self) == parts(other)
    }
}

/// The parts an action can change. Every action is named, so a new one doesn't compile until it says which; the store's
/// tests compare the state before and after each action with this.
pub(super) fn parts_of(action: &Action) -> Parts {
    match action {
        Action::ActivateTab { .. }
        | Action::NewTab { .. }
        | Action::ImportTabs { .. }
        | Action::SelectSpace { .. } => Parts::TABS,
        Action::UpdateTab { update, .. } => match update {
            // A tab whose page went leaves its pair.
            TabUpdate { url: Some(url), .. } if url.is_empty() => Parts::TABS | Parts::PINS,
            _ => Parts::TABS,
        },
        Action::RestoreTab { .. } => Parts::TABS | Parts::ARCHIVE,
        // A tab that closes or moves leaves its group, pair and pin.
        Action::CloseTab { .. } | Action::ArchiveStale { .. } => {
            Parts::TABS | Parts::PINS | Parts::ARCHIVE
        }
        Action::ReorderTab { .. }
        | Action::MoveTab { .. }
        | Action::MoveTabs { .. }
        | Action::GroupTabs { .. }
        | Action::UngroupTabs { .. }
        | Action::DeleteFolder { .. }
        | Action::SyncSpacePins { .. } => Parts::TABS | Parts::PINS,
        Action::PairTabs { .. }
        | Action::ChangeTabPair { .. }
        | Action::PinTabs { .. }
        | Action::BindPin { .. }
        | Action::PinSite { .. }
        | Action::MovePin { .. }
        | Action::RemovePin { .. }
        | Action::AddPin { .. }
        | Action::ImportPins { .. }
        | Action::NewFolder { .. }
        | Action::RenameFolder { .. }
        | Action::MoveFolder { .. } => Parts::PINS,
        Action::CreateSpace { .. } => Parts::SPACES | Parts::TABS,
        Action::RenameSpace { .. }
        | Action::SetSpaceIcon { .. }
        | Action::SetSpaceColor { .. }
        | Action::ReorderSpace { .. }
        | Action::SyncSpaces { .. } => Parts::SPACES,
        Action::DeleteSpace { .. } => Parts::ALL,
        Action::AddBookmarks { .. }
        | Action::ReplaceBookmarks { .. }
        | Action::RemoveBookmark { .. }
        | Action::ToggleBookmark { .. }
        | Action::SaveBookmark { .. }
        | Action::EditBookmark { .. }
        | Action::MoveBookmark { .. }
        | Action::RenameBookmark { .. } => Parts::BOOKMARKS,
        Action::Visit { .. } | Action::ImportHistory { .. } | Action::SyncHistory { .. } => {
            Parts::HISTORY
        }
        // A bookmark saved before its page had a title takes it too.
        Action::PageTitle { .. } => Parts::HISTORY | Parts::BOOKMARKS,
        Action::ClearHistory { .. } => Parts::HISTORY | Parts::FAVICONS,
        Action::ImportArchive { .. } => Parts::ARCHIVE,
        Action::Favicon { .. } => Parts::FAVICONS,
        Action::Download { .. } => Parts::DOWNLOADS,
        Action::Wallpaper { .. }
        | Action::WallpaperColor { .. }
        | Action::WallpaperGrain { .. }
        | Action::SearchEngine { .. }
        | Action::ArchiveDays { .. }
        | Action::BlockContent { .. }
        | Action::PauseBlocking { .. }
        | Action::TipSeen { .. }
        | Action::WelcomeAgain
        | Action::LockPrivateTabs { .. }
        | Action::Preferences { .. }
        | Action::ReaderSettingsChange { .. }
        | Action::HiddenElements { .. }
        | Action::SiteSettings { .. } => Parts::PREFERENCES,
        Action::Left { .. } => Parts::NONE,
    }
}

/// The parts that differ between two states.
#[cfg(test)]
pub(super) fn parts_between(before: &super::BrowserData, after: &super::BrowserData) -> Parts {
    let tabs = |data: &super::BrowserData| {
        (
            data.tabs.clone(),
            data.private.clone(),
            data.active_tab_id.clone(),
            data.active_tab_ids.clone(),
            data.active_space_id.clone(),
        )
    };
    let pins = |data: &super::BrowserData| {
        (
            data.pinned_sites.clone(),
            data.folders.clone(),
            data.pin_tabs.clone(),
            data.tab_groups.clone(),
            data.tab_pairs.clone(),
        )
    };
    let mut parts = Parts::NONE;
    for (part, moved) in [
        (Parts::SPACES, before.spaces != after.spaces),
        (Parts::TABS, tabs(before) != tabs(after)),
        (Parts::PINS, pins(before) != pins(after)),
        (Parts::PREFERENCES, before.preferences != after.preferences),
        (Parts::DOWNLOADS, before.downloads != after.downloads),
        (Parts::FAVICONS, before.favicons != after.favicons),
        (Parts::BOOKMARKS, before.bookmarks != after.bookmarks),
        (Parts::HISTORY, before.history != after.history),
        (Parts::ARCHIVE, before.archive != after.archive),
    ] {
        if moved {
            parts |= part;
        }
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::super::model::{DownloadEvent, DownloadEventState, apply_in_place};
    use super::super::{BrowserData, test_store};
    use super::*;

    /// Every action the former phone store's tests recorded, on the states they recorded.
    #[test]
    fn every_recorded_action_names_the_parts_it_changes() {
        let mut checked = std::collections::BTreeSet::new();
        for line in include_str!("../../fixtures/store.jsonl").lines() {
            let line: serde_json::Value = serde_json::from_str(line).unwrap();
            if line["fn"] != "reduceBrowserData" {
                continue;
            }
            let (Ok(mut data), Ok(action)) = (
                serde_json::from_value::<BrowserData>(line["args"][0].clone()),
                serde_json::from_value::<Action>(line["args"][1].clone()),
            ) else {
                continue;
            };
            let before = data.clone();
            if apply_in_place(&mut data, &action) {
                let (moved, named) = (parts_between(&before, &data), parts_of(&action));
                assert!(
                    named.holds(moved),
                    "{action:?} changed {moved:?}, not {named:?}"
                );
                checked.insert(line["args"][1]["type"].to_string());
            }
        }
        assert!(checked.len() > 40, "only {checked:?}");
    }

    #[test]
    fn a_change_moves_only_its_own_parts() {
        let (_dir, store) = test_store();
        let before = store.revisions();
        let update = DownloadEvent {
            id: "file".into(),
            url: "https://files.example/a.zip".into(),
            filename: "a.zip".into(),
            state: DownloadEventState::Started,
            received: 0,
            total: 10,
            path: None,
            error: None,
            waiting: None,
            private: false,
            profile: None,
        };
        assert!(store.dispatch(Action::Download {
            update: update.clone(),
            now: 1
        }));
        let after = store.revisions();
        assert_eq!(
            after,
            StoreRevisions {
                store: before.store + 1,
                downloads: before.store + 1,
                ..before
            }
        );
        assert!(after.same_search(&before));
        // Nothing changed, so nothing counts.
        assert!(!store.dispatch(Action::Download { update, now: 1 }));
        assert_eq!(store.revisions(), after);

        assert!(store.show_private());
        let private = store.revisions();
        assert_eq!((private.tabs, private.pins), (private.store, after.pins));
        store.dispatch(Action::Visit {
            space_id: super::super::model::PERSONAL_SPACE_ID.into(),
            url: "https://example.org/".into(),
            title: String::new(),
            favicon: None,
            now: 2,
        });
        store.clear_everything("blank", 2);
        let cleared = store.revisions();
        assert!(
            [
                cleared.spaces,
                cleared.tabs,
                cleared.pins,
                cleared.preferences,
                cleared.downloads,
                cleared.favicons,
                cleared.bookmarks,
                cleared.history,
                cleared.archive,
            ]
            .iter()
            .all(|part| *part == cleared.store)
        );
    }

    /// The pair's focus follows the tab on screen, so switching tabs moves the pins too, but only when there is a pair.
    #[test]
    fn switching_to_a_pairs_other_page_counts_the_pair() {
        use super::super::model::{PERSONAL_SPACE_ID as HOME, create_tab};
        let (_dir, store) = test_store();
        for id in ["a", "b"] {
            store.dispatch(Action::NewTab {
                tab: create_tab(id, 1, "https://example.org/", false, HOME),
                background: false,
            });
        }
        let show = |id: &str, now| {
            assert!(store.dispatch(Action::ActivateTab { id: id.into(), now }));
            store.revisions()
        };
        let alone = show("a", 2);
        assert!(alone.pins < alone.store);
        assert!(store.dispatch(Action::PairTabs {
            left_id: "a".into(),
            right_id: "b".into()
        }));
        let paired = show("b", 3);
        assert_eq!(paired.pins, paired.store);
    }
}
