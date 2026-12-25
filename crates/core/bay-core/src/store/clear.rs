//! Clearing browsing data by kind and time. The store clears what it keeps itself and tells the app, as plain data,
//! what its engine has left to clear.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::bookmarks::{BOOKMARKS_ROOT, empty_bookmarks};
use super::close::TabClose;
use super::handle::BrowserStore;
use super::model::{create_tab, forget_unseen_icons};
use super::{BookmarkNode, Bookmarks, BrowserData, DownloadState};
use crate::js::site_host;

const HOUR: i64 = 60 * 60 * 1000;

/// How far back clearing reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "lowercase")]
pub enum ClearRange {
    #[default]
    Hour,
    Day,
    Week,
    Month,
    All,
}

impl ClearRange {
    pub const EVERY: [Self; 5] = [Self::Hour, Self::Day, Self::Week, Self::Month, Self::All];

    /// The start of the range in milliseconds; none for all time.
    pub fn since(self, now: i64) -> Option<i64> {
        let hours = match self {
            Self::Hour => 1,
            Self::Day => 24,
            Self::Week => 24 * 7,
            Self::Month => 24 * 30,
            Self::All => return None,
        };
        Some(now - hours * HOUR)
    }
}

/// What can be cleared, in the order the page lists it: what only leaves a trace first, what you would miss last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "lowercase")]
pub enum ClearKind {
    History,
    /// The list, not the files.
    Downloads,
    Archive,
    Cache,
    /// Cookies and everything else sites keep.
    Cookies,
    Tabs,
    /// Essentials, pinned tabs, their folders and live folders.
    Pins,
    Bookmarks,
}

impl ClearKind {
    pub const EVERY: [Self; 8] = [
        Self::History,
        Self::Downloads,
        Self::Archive,
        Self::Cache,
        Self::Cookies,
        Self::Tabs,
        Self::Pins,
        Self::Bookmarks,
    ];

    /// Whether it starts switched off, and is asked about again before it goes.
    pub fn is_missed(self) -> bool {
        matches!(
            self,
            Self::Cookies | Self::Tabs | Self::Pins | Self::Bookmarks
        )
    }
}

/// What the page is set to clear.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
pub struct ClearChoice {
    pub range: ClearRange,
    pub kinds: Vec<ClearKind>,
}

impl Default for ClearChoice {
    fn default() -> Self {
        Self {
            range: ClearRange::default(),
            kinds: ClearKind::EVERY
                .into_iter()
                .filter(|kind| !kind.is_missed())
                .collect(),
        }
    }
}

impl ClearChoice {
    pub fn has(&self, kind: ClearKind) -> bool {
        self.kinds.contains(&kind)
    }

    /// The choice with one kind switched on or off, kept in the page's order.
    fn with(&self, kind: ClearKind, on: bool) -> Self {
        Self {
            range: self.range,
            kinds: ClearKind::EVERY
                .into_iter()
                .filter(|other| if *other == kind { on } else { self.has(*other) })
                .collect(),
        }
    }
}

/// What the page starts with, or `choice` changed by what was tapped: a range, or a kind switched.
#[uniffi::export]
pub fn clear_choice(
    choice: Option<ClearChoice>,
    range: Option<ClearRange>,
    kind: Option<ClearKind>,
    on: bool,
) -> ClearChoice {
    let mut choice = choice.unwrap_or_default();
    if let Some(range) = range {
        choice.range = range;
    }
    match kind {
        Some(kind) => choice.with(kind, on),
        None => choice,
    }
}

/// What the app's engine clears after the store has done its part.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineClear {
    /// Cookies and all other site data.
    pub cookies: bool,
    /// Cached files.
    pub cache: bool,
    /// Reading positions, which carry no time and go only with the whole history.
    pub reading: bool,
    /// Clear what changed since this time (milliseconds); none for everything.
    pub since: Option<i64>,
    /// Every space: each has cookies and a cache of its own.
    pub profiles: Vec<String>,
}

/// The tree without what was added since then. A folder made in the range goes too once nothing is left in it.
fn clear_bookmarks(tree: &Bookmarks, since: Option<i64>) -> Bookmarks {
    /// Whether anything of the node is left, noting what isn't.
    fn stays<'a>(
        tree: &'a Bookmarks,
        id: &'a str,
        since: i64,
        gone: &mut HashSet<&'a str>,
    ) -> bool {
        let stays = match tree.get(id) {
            Some(BookmarkNode::Url { added_at, .. }) => *added_at < since,
            Some(BookmarkNode::Folder {
                children,
                parent_id,
                added_at,
                ..
            }) => {
                let left = children
                    .iter()
                    .filter(|child| stays(tree, child, since, gone))
                    .count();
                left > 0 || *added_at < since || parent_id.is_none()
            }
            None => false,
        };
        if !stays {
            gone.insert(id);
        }
        stays
    }

    let Some(since) = since else {
        return empty_bookmarks();
    };
    let mut gone = HashSet::new();
    stays(tree, BOOKMARKS_ROOT, since, &mut gone);
    let mut next = tree.clone();
    next.retain(|id, _| !gone.contains(id.as_str()));
    for node in next.values_mut() {
        if let BookmarkNode::Folder { children, .. } = node {
            children.retain(|child| !gone.contains(child.as_str()));
        }
    }
    next
}

/// Closes the pages used since then on both sides, the one on screen with them. Nothing goes to the archive.
fn close_tabs(data: &mut BrowserData, since: i64, new_tab_id: &str, now: i64) {
    let shown = data.shown_tab_id().to_owned();
    let ids: Vec<String> = data
        .all_tabs()
        .filter(|tab| !tab.url.is_empty() && (tab.last_visit >= since || tab.id == shown))
        .map(|tab| tab.id.clone())
        .collect();
    data.private.close(&ids);
    let spaces: Vec<String> = data.spaces.iter().map(|space| space.id.clone()).collect();
    for (index, space) in spaces.iter().enumerate() {
        let id = match index {
            0 => new_tab_id.to_owned(),
            _ => format!("{new_tab_id}-{index}"),
        };
        TabClose::apply(
            data,
            &ids,
            create_tab(&id, now, "", false, space),
            false,
            now,
        );
    }
}

fn clear(data: &mut BrowserData, choice: &ClearChoice, new_tab_id: &str, now: i64) {
    let since = choice.range.since(now);
    let start = since.unwrap_or(i64::MIN);
    if choice.has(ClearKind::Tabs) {
        close_tabs(data, start, new_tab_id, now);
    }
    if choice.has(ClearKind::Pins) {
        data.pinned_sites.clear();
        data.folders.clear();
        for tab in &mut data.tabs {
            tab.folder_id = None;
        }
        super::grid::normalize(data);
    }
    if choice.has(ClearKind::Bookmarks) {
        for tree in data.bookmarks.values_mut() {
            *tree = clear_bookmarks(tree, since);
        }
    }
    if choice.has(ClearKind::Archive) {
        data.archive.retain(|tab| tab.closed_at < start);
    }
    if choice.has(ClearKind::Downloads) {
        // Downloads still running stay listed.
        data.downloads
            .retain(|item| item.state == DownloadState::Downloading || item.started_at < start);
    }
    if choice.has(ClearKind::History) {
        data.history.retain(|entry| entry.last_visit < start);
        forget_unseen_icons(data);
    }
}

#[uniffi::export]
impl BrowserStore {
    /// Clears the chosen kinds in every space, back to the start of the range, and returns what the engine clears now.
    /// There is no undo, and an Undo still on screen is gone. Take the closed tabs' views down before the engine
    /// starts, or a page still open writes fresh data. `new_tab_id` names the start tab of a space left without one.
    pub fn clear_browsing_data(
        &self,
        choice: ClearChoice,
        new_tab_id: String,
        now: i64,
    ) -> EngineClear {
        let everything = choice.range == ClearRange::All;
        let history = choice.has(ClearKind::History);
        self.edit_for_good(|data| {
            let before = data.clone();
            clear(data, &choice, &new_tab_id, now);
            *data != before
        });
        if history && everything {
            self.sites.clear(None);
        } else if history {
            let visited: HashSet<(String, String)> = self.read(|data| {
                data.history
                    .iter()
                    .map(|entry| (entry.space_id.clone(), site_host(&entry.url)))
                    .collect()
            });
            self.sites
                .keep_visited(|space, host| visited.contains(&(space.to_owned(), host.to_owned())));
        }
        if choice.has(ClearKind::Pins) {
            self.feeds.reset();
        }
        EngineClear {
            cookies: choice.has(ClearKind::Cookies),
            cache: choice.has(ClearKind::Cache),
            reading: history && everything,
            since: choice.range.since(now),
            profiles: self.read(|data| data.spaces.iter().map(|space| space.id.clone()).collect()),
        }
    }
}

#[cfg(test)]
impl BrowserStore {
    /// Every kind, over all time.
    pub(crate) fn clear_everything(&self, new_tab_id: &str, now: i64) {
        let everything = ClearChoice {
            range: ClearRange::All,
            kinds: ClearKind::EVERY.to_vec(),
        };
        self.clear_browsing_data(everything, new_tab_id.into(), now);
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::{DownloadEvent, DownloadEventState, PERSONAL_SPACE_ID as HOME};
    use super::super::{Action, BrowserTab, HistoryEntry, PinKind};
    use super::*;
    use std::sync::Arc;

    const NOW: i64 = 100 * 24 * HOUR;
    const OLD: i64 = NOW - 2 * HOUR;

    fn tab(id: &str, visited: i64, space: &str) -> BrowserTab {
        create_tab(id, visited, &format!("https://{id}.example/"), false, space)
    }

    /// One old and one new thing of every kind, in two spaces.
    fn filled() -> (tempfile::TempDir, Arc<BrowserStore>) {
        let dir = tempfile::tempdir().unwrap();
        let store = BrowserStore::open(dir.path().to_string_lossy().into(), "first".into(), 0);
        store.dispatch(Action::CreateSpace {
            space: store.new_space("work".into(), "Work".into()),
            blank_tab: create_tab("work-start", OLD, "", false, "work"),
        });
        for (name, at) in [("old", OLD), ("new", NOW)] {
            for space in [HOME, "work"] {
                let id = format!("{name}-{space}");
                store.dispatch(Action::NewTab {
                    tab: tab(&id, at, space),
                    background: true,
                });
                store.dispatch(Action::ImportHistory {
                    entries: vec![HistoryEntry {
                        space_id: space.into(),
                        url: format!("https://{id}.example/"),
                        title: id.clone(),
                        favicon: None,
                        visits: 1,
                        last_visit: at,
                    }],
                });
                store.dispatch(Action::Favicon {
                    host: format!("{id}.example"),
                    uri: Some("file:///icon".into()),
                });
                store.dispatch(Action::ToggleBookmark {
                    space_id: space.into(),
                    bookmark: BookmarkNode::Url {
                        id: format!("bookmark-{id}"),
                        parent_id: BOOKMARKS_ROOT.into(),
                        title: id.clone(),
                        url: format!("https://{id}.example/"),
                        added_at: at,
                    },
                });
            }
            let closing = tab(&format!("closed-{name}"), at, HOME);
            store.dispatch(Action::ImportArchive {
                tabs: vec![closing],
                now: at,
            });
            store.dispatch(Action::Download {
                update: DownloadEvent {
                    id: name.into(),
                    url: "https://files.example/a".into(),
                    filename: "a".into(),
                    state: DownloadEventState::Finished,
                    received: 1,
                    total: 1,
                    path: None,
                    error: None,
                    waiting: None,
                    private: false,
                    profile: None,
                },
                now: at,
            });
        }
        store.dispatch(Action::PinSite {
            tab_id: "old-personal".into(),
            pin_id: "pin".into(),
            kind: PinKind::Row,
            folder_id: None,
        });
        (dir, store)
    }

    fn only(range: ClearRange, kinds: &[ClearKind]) -> ClearChoice {
        ClearChoice {
            range,
            kinds: kinds.to_vec(),
        }
    }

    /// History, downloads, archive, open pages, pins, bookmarks.
    fn left(store: &BrowserStore) -> [usize; 6] {
        let data = store.snapshot();
        [
            data.history.len(),
            data.downloads.len(),
            data.archive.len(),
            data.tabs.iter().filter(|tab| !tab.url.is_empty()).count(),
            data.pinned_sites.len(),
            data.bookmarks.values().map(|tree| tree.len() - 1).sum(),
        ]
    }

    #[test]
    fn each_kind_goes_alone_and_only_back_to_the_start_of_the_range() {
        let (_dir, store) = filled();
        assert_eq!(left(&store), [4, 2, 2, 4, 1, 4]);
        let kinds = [
            (ClearKind::History, 0, 2),
            (ClearKind::Downloads, 1, 1),
            (ClearKind::Archive, 2, 1),
            (ClearKind::Tabs, 3, 2),
            // A pin has no time of its own, so all of them go.
            (ClearKind::Pins, 4, 0),
            (ClearKind::Bookmarks, 5, 2),
        ];
        for (kind, at, remains) in kinds {
            for (range, remains) in [(ClearRange::Hour, remains), (ClearRange::All, 0)] {
                let (_dir, store) = filled();
                let mut expected = left(&store);
                expected[at] = remains;
                store.clear_browsing_data(only(range, &[kind]), "fresh".into(), NOW);
                assert_eq!(left(&store), expected, "{kind:?} {range:?}");
            }
        }
    }

    #[test]
    fn an_old_entry_stays_with_its_icon_and_the_ranges_reach_as_far_as_they_say() {
        let (_dir, store) = filled();
        store.clear_browsing_data(
            only(ClearRange::Hour, &[ClearKind::History, ClearKind::Tabs]),
            "fresh".into(),
            NOW,
        );
        let icons = store.favicons();
        assert!(icons.contains_key("old-work.example"));
        assert!(!icons.contains_key("new-work.example"));
        let days: Vec<_> = ClearRange::EVERY
            .iter()
            .map(|range| range.since(NOW).map(|since| (NOW - since) / HOUR))
            .collect();
        assert_eq!(days, [Some(1), Some(24), Some(168), Some(720), None]);
    }

    #[test]
    fn closing_the_tabs_leaves_a_start_tab_and_no_way_back() {
        let (_dir, store) = filled();
        store.dispatch(Action::NewTab {
            tab: BrowserTab {
                private: true,
                ..tab("secret", NOW, HOME)
            },
            background: false,
        });
        let close = store
            .close_tabs(
                vec!["old-work".into()],
                create_tab("blank", NOW, "", false, "work"),
                true,
                NOW,
            )
            .unwrap();
        store.clear_browsing_data(
            only(ClearRange::All, &[ClearKind::Tabs]),
            "fresh".into(),
            NOW,
        );
        assert_eq!(store.undo_close(close), 0);
        assert!(!store.showing_private() && store.private_tab_count() == 0);
        let tabs = store.tabs();
        assert!(tabs.iter().all(|tab| tab.url.is_empty()));
        assert!(tabs.iter().any(|tab| tab.id == store.active_tab_id()));
        // The pages went nowhere else.
        assert_eq!(left(&store)[2], 3);
    }

    #[test]
    fn a_page_read_for_hours_still_counts_as_used() {
        let (_dir, store) = filled();
        store.dispatch(Action::ActivateTab {
            id: "old-work".into(),
            now: OLD,
        });
        store.clear_browsing_data(only(ClearRange::Hour, &[ClearKind::Tabs]), "f".into(), NOW);
        assert!(!store.tabs().iter().any(|tab| tab.id == "old-work"));
        assert!(store.tabs().iter().any(|tab| tab.id == "old-personal"));
    }

    #[test]
    fn a_folder_goes_with_its_bookmarks_only_when_it_is_new_and_empty() {
        let (_dir, store) = filled();
        let folder = |id: &str, at| BookmarkNode::Folder {
            id: id.into(),
            parent_id: Some(BOOKMARKS_ROOT.into()),
            title: id.into(),
            children: Vec::new(),
            added_at: at,
        };
        let link = |id: &str, parent: &str, at| BookmarkNode::Url {
            id: id.into(),
            parent_id: parent.into(),
            title: id.into(),
            url: format!("https://{id}.example/"),
            added_at: at,
        };
        // Folders first: a bookmark joins one already in the tree.
        for nodes in [
            vec![
                folder("kept", OLD),
                folder("empty", NOW),
                folder("mixed", NOW),
            ],
            vec![
                link("a", "kept", NOW),
                link("b", "empty", NOW),
                link("c", "mixed", OLD),
            ],
        ] {
            store.dispatch(Action::AddBookmarks {
                space_id: HOME.into(),
                nodes,
            });
        }
        store.clear_browsing_data(
            only(ClearRange::Day, &[ClearKind::Bookmarks]),
            "f".into(),
            NOW + 23 * HOUR,
        );
        let tree = store.bookmarks(HOME.into());
        assert!(tree.contains_key("kept") && tree.contains_key("mixed") && tree.contains_key("c"));
        assert!(!["a", "b", "empty"].iter().any(|id| tree.contains_key(*id)));
    }

    #[test]
    fn the_engine_hears_what_is_its_own() {
        let (_dir, store) = filled();
        let start = clear_choice(None, None, None, false);
        assert!(!start.kinds.iter().any(|kind| kind.is_missed()));
        let engine = store.clear_browsing_data(start.clone(), "f".into(), NOW);
        assert_eq!(
            engine,
            EngineClear {
                cookies: false,
                cache: true,
                reading: false,
                since: Some(NOW - HOUR),
                profiles: vec![HOME.into(), "work".into()],
            }
        );
        let next = clear_choice(
            Some(start),
            Some(ClearRange::All),
            Some(ClearKind::Cookies),
            true,
        );
        let next = clear_choice(Some(next), None, Some(ClearKind::Cache), false);
        let revision = store.revision();
        store.clear_browsing_data(next.clone(), "f".into(), NOW);
        let engine = store.clear_browsing_data(next, "f".into(), NOW);
        assert!(engine.cookies && !engine.cache && engine.reading && engine.since.is_none());
        // Clearing again changes nothing.
        assert_eq!(store.revision(), revision + 1);
    }
}
