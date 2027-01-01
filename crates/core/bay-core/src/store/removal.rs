//! Taking rows off the Library's lists, and putting them back where they were while the message about it shows. Undo
//! merges into what the lists hold by then: it never overwrites a newer change, and never lists a thing twice.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use super::bookmarks::{BOOKMARK_LIMIT, BOOKMARKS_ROOT, children_mut, folder_children};
use super::handle::BrowserStore;
use super::model::{ARCHIVE_LIMIT, DOWNLOAD_LIMIT, cap_history};
use super::revisions::Parts;
use super::types::*;

/// The Library's lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum ListedKind {
    /// A row's id is its bookmark's or folder's. A folder goes with everything in it.
    Bookmarks,
    /// A row's id is its page's address.
    History,
    /// A row's id is its download's. The list is every space's, and the files stay.
    Downloads,
    /// A row's id is its tab's.
    Archive,
}

/// What `BrowserStore::remove_listed` took. `BrowserStore::undo_removal` puts it back, once.
#[derive(uniffi::Object)]
pub struct ListedRemoval {
    count: u32,
    /// The store's count of changes that can't be taken back: once it moves on, so is this.
    pub(super) era: u64,
    taken: Mutex<Option<Taken>>,
}

impl ListedRemoval {
    pub(super) fn include_synced(&self, entries: &[super::model::SyncedVisit], removed: &[String]) {
        let mut taken = self
            .taken
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(Taken::History(_, gone, _, overlap)) = taken.as_mut() {
            for url in removed {
                overlap.remove(url);
            }
            for entry in gone {
                if let Some(remote) = entries
                    .iter()
                    .find(|remote| remote.url == entry.url && remote.last_visit >= entry.last_visit)
                {
                    overlap.insert(
                        entry.url.clone(),
                        remote.visits.clamp(0, entry.visits.max(0)),
                    );
                }
            }
        }
    }
}

#[uniffi::export]
impl ListedRemoval {
    /// How many rows it took. A folder counts once.
    pub fn count(&self) -> u32 {
        self.count
    }
}

#[uniffi::export]
impl BrowserStore {
    /// Takes rows off one of the Library's lists in one change. None when the list has none of them.
    pub fn remove_listed(
        &self,
        kind: ListedKind,
        space_id: String,
        ids: Vec<String>,
    ) -> Option<Arc<ListedRemoval>> {
        let mut removal = None;
        self.edit_in_era(Parts::ALL, |data, era, pending| {
            let Some(taken) = Taken::take(data, kind, &space_id, &ids) else {
                return false;
            };
            if kind != ListedKind::Downloads {
                self.clear_icon_checks();
            }
            let handle = Arc::new(ListedRemoval {
                count: taken.count() as u32,
                era,
                taken: Mutex::new(Some(taken)),
            });
            if kind == ListedKind::History && space_id == super::model::PERSONAL_SPACE_ID {
                pending.retain(|entry| entry.strong_count() > 0);
                pending.push(Arc::downgrade(&handle));
            }
            removal = Some(handle);
            true
        });
        removal
    }

    /// Puts the rows back in one change, each in its old place. False when nothing came back: it was undone before, its
    /// space is gone, or the list was cleared since.
    pub fn undo_removal(&self, removal: Arc<ListedRemoval>) -> bool {
        self.edit_in_era(Parts::ALL, |data, era, _| {
            era == removal.era
                && removal
                    .taken
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .take()
                    .is_some_and(|taken| taken.put_back(data))
        })
    }
}

/// Puts `gone` back in a list by the order it was in, `gone` being in that order too: each after the nearest entry that
/// stood before it and is still there, else before the first that stood after it, else last.
fn rejoin<T>(
    list: &mut Vec<T>,
    gone: Vec<T>,
    order: &HashMap<String, usize>,
    id: impl Fn(&T) -> &str,
) {
    let place = |entry: &T| order.get(id(entry)).copied();
    let still: BTreeMap<usize, usize> = list
        .iter()
        .enumerate()
        .filter_map(|(at, entry)| Some((place(entry)?, at)))
        .collect();
    let end = list.len();
    let mut slots: Vec<Vec<T>> = (0..=end).map(|_| Vec::new()).collect();
    for entry in gone {
        let own = place(&entry).unwrap_or(usize::MAX);
        let slot = match still.range(..own).next_back() {
            Some((_, at)) => at + 1,
            None => still.first_key_value().map_or(end, |(_, at)| *at),
        };
        slots[slot].push(entry);
    }
    let mut stays = std::mem::take(list).into_iter();
    for slot in slots {
        list.extend(slot);
        list.extend(stays.next());
    }
}

fn places<'a>(ids: impl Iterator<Item = &'a str>) -> HashMap<String, usize> {
    ids.enumerate()
        .map(|(at, id)| (id.to_owned(), at))
        .collect()
}

/// Splits a list into what goes and what stays, with the order it was in.
fn split<T>(
    list: &mut Vec<T>,
    id: impl Fn(&T) -> &str,
    goes: impl Fn(&T) -> bool,
) -> (Vec<T>, HashMap<String, usize>) {
    let order = places(list.iter().map(id));
    let (gone, stays) = std::mem::take(list).into_iter().partition(goes);
    *list = stays;
    (gone, order)
}

pub(crate) enum Taken {
    History(
        String,
        Vec<HistoryEntry>,
        HashMap<String, usize>,
        HashMap<String, i64>,
    ),
    Downloads(Vec<DownloadItem>, HashMap<String, usize>),
    Archive(String, Vec<ArchivedTab>, HashMap<String, usize>),
    Bookmarks(String, Branches),
}

impl Taken {
    pub(crate) fn take(
        data: &mut BrowserData,
        kind: ListedKind,
        space_id: &str,
        ids: &[String],
    ) -> Option<Self> {
        let ids: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let space = space_id.to_owned();
        let taken = match kind {
            ListedKind::History => {
                // Pages of other spaces stay out of the order: two spaces can hold the same address.
                let order = places(
                    data.history
                        .iter()
                        .filter(|entry| entry.space_id == space_id)
                        .map(|entry| entry.url.as_str()),
                );
                let history = std::mem::take(&mut data.history);
                let (gone, stays) = history
                    .into_iter()
                    .partition(|h| h.space_id == space_id && ids.contains(h.url.as_str()));
                data.history = stays;
                Self::History(space, gone, order, HashMap::new())
            }
            ListedKind::Downloads => {
                let (gone, order) = split(
                    &mut data.downloads,
                    |item| &item.id,
                    |item| ids.contains(item.id.as_str()),
                );
                Self::Downloads(gone, order)
            }
            ListedKind::Archive => {
                let (gone, order) = split(
                    &mut data.archive,
                    |entry| &entry.tab.id,
                    |entry| entry.tab.space_id == space_id && ids.contains(entry.tab.id.as_str()),
                );
                Self::Archive(space, gone, order)
            }
            ListedKind::Bookmarks => Self::Bookmarks(
                space,
                Branches::cut(data.bookmarks.get_mut(space_id)?, &ids),
            ),
        };
        (taken.count() > 0).then_some(taken)
    }

    fn count(&self) -> usize {
        match self {
            Self::History(_, gone, _, _) => gone.len(),
            Self::Downloads(gone, _) => gone.len(),
            Self::Archive(_, gone, _) => gone.len(),
            Self::Bookmarks(_, branches) => branches.cuts.iter().map(|cut| cut.ids.len()).sum(),
        }
    }

    /// Whether anything came back.
    pub(crate) fn put_back(self, data: &mut BrowserData) -> bool {
        let has_space = |data: &BrowserData, id: &str| data.spaces.iter().any(|s| s.id == id);
        match self {
            Self::History(space, gone, order, overlap) => {
                has_space(data, &space) && put_back_history(data, &space, gone, &order, &overlap)
            }
            Self::Downloads(gone, order) => put_back_downloads(data, gone, &order),
            Self::Archive(space, gone, order) => {
                has_space(data, &space) && put_back_archive(data, gone, &order)
            }
            Self::Bookmarks(space, branches) => {
                has_space(data, &space)
                    && data
                        .bookmarks
                        .get_mut(&space)
                        .is_some_and(|tree| branches.graft(tree))
            }
        }
    }
}

fn put_back_history(
    data: &mut BrowserData,
    space: &str,
    gone: Vec<HistoryEntry>,
    order: &HashMap<String, usize>,
    overlap: &HashMap<String, i64>,
) -> bool {
    let before = data.history.clone();
    let (mut own, others): (Vec<_>, Vec<_>) = std::mem::take(&mut data.history)
        .into_iter()
        .partition(|entry| entry.space_id == space);
    let mut back = Vec::new();
    for mut entry in gone {
        // Add all local visits since removal. Peer totals were accounted for when applied.
        if let Some(at) = own.iter().position(|again| again.url == entry.url) {
            let again = own.remove(at);
            let counted = overlap.get(&entry.url).copied().unwrap_or_default();
            entry.visits = entry
                .visits
                .saturating_sub(counted)
                .saturating_add(again.visits);
            entry.last_visit = entry.last_visit.max(again.last_visit);
            entry.favicon = again.favicon.or(entry.favicon);
            if !again.title.is_empty() {
                entry.title = again.title;
            }
        }
        back.push(entry);
    }
    rejoin(&mut own, back, order, |entry| &entry.url);
    own.extend(others);
    data.history = cap_history(own);
    data.history != before
}

fn put_back_downloads(
    data: &mut BrowserData,
    gone: Vec<DownloadItem>,
    order: &HashMap<String, usize>,
) -> bool {
    let before = data.downloads.clone();
    let mut back = Vec::new();
    for mut item in gone {
        // The engine told of it again since: that is what it is now, and it goes back to its old place.
        if let Some(at) = data.downloads.iter().position(|other| other.id == item.id) {
            let now = data.downloads.remove(at);
            item = DownloadItem {
                started_at: item.started_at,
                profile: now.profile.or(item.profile),
                path: now.path.or(item.path),
                ..now
            };
        } else if item.state == DownloadState::Downloading {
            // No news of it since, so it stopped when it was taken off.
            item.state = DownloadState::Cancelled;
            item.waiting = None;
        }
        back.push(item);
    }
    rejoin(&mut data.downloads, back, order, |item| &item.id);
    data.downloads.truncate(DOWNLOAD_LIMIT);
    data.downloads != before
}

fn put_back_archive(
    data: &mut BrowserData,
    gone: Vec<ArchivedTab>,
    order: &HashMap<String, usize>,
) -> bool {
    let archived: HashSet<&str> = data
        .archive
        .iter()
        .flat_map(|entry| [entry.tab.url.as_str(), entry.tab.id.as_str()])
        .chain(data.tabs.iter().map(|tab| tab.id.as_str()))
        .collect();
    // One entry an address: the page archived again since is the newer one. A tab that is open isn't archived.
    let back: Vec<ArchivedTab> = gone
        .into_iter()
        .filter(|entry| {
            !archived.contains(entry.tab.url.as_str()) && !archived.contains(entry.tab.id.as_str())
        })
        .collect();
    let any = !back.is_empty();
    rejoin(&mut data.archive, back, order, |entry| &entry.tab.id);
    data.archive.truncate(ARCHIVE_LIMIT);
    any
}

/// Bookmarks and folders cut from a tree, each with what was in it.
pub(crate) struct Branches {
    cuts: Vec<Cut>,
    nodes: Bookmarks,
    /// Pages the tree still held another bookmark of.
    twice: HashSet<String>,
}

/// What one folder lost.
struct Cut {
    ids: Vec<String>,
    /// The folder and the ones it was in, itself first.
    folders: Vec<String>,
    /// The folder's children as they were.
    order: HashMap<String, usize>,
}

fn pages(tree: &Bookmarks) -> HashSet<String> {
    tree.values()
        .filter_map(|node| match node {
            BookmarkNode::Url { url, .. } => Some(url.clone()),
            BookmarkNode::Folder { .. } => None,
        })
        .collect()
}

impl Branches {
    fn cut(tree: &mut Bookmarks, ids: &HashSet<&str>) -> Self {
        let mut cuts = Vec::new();
        Self::find(tree, BOOKMARKS_ROOT, &[], ids, &mut cuts);
        let mut nodes = Bookmarks::new();
        for cut in &cuts {
            let mut inside = cut.ids.clone();
            while let Some(id) = inside.pop() {
                let Some(node) = tree.remove(&id) else {
                    continue;
                };
                if let BookmarkNode::Folder { children, .. } = &node {
                    inside.extend(children.iter().cloned());
                }
                nodes.insert(id, node);
            }
            if let Some(children) = children_mut(tree, &cut.folders[0]) {
                children.retain(|child| !ids.contains(child.as_str()));
            }
        }
        let twice = &pages(&nodes) & &pages(tree);
        Self { cuts, nodes, twice }
    }

    /// The outermost of the ids, folder by folder.
    fn find(
        tree: &Bookmarks,
        folder: &str,
        above: &[String],
        ids: &HashSet<&str>,
        cuts: &mut Vec<Cut>,
    ) {
        let Some(children) = folder_children(tree, folder) else {
            return;
        };
        let folders: Vec<String> = std::iter::once(folder.to_owned())
            .chain(above.iter().cloned())
            .collect();
        let (gone, stays): (Vec<&String>, Vec<&String>) = children
            .iter()
            .filter(|child| tree.contains_key(*child))
            .partition(|child| ids.contains(child.as_str()));
        for child in stays {
            Self::find(tree, child, &folders, ids, cuts);
        }
        if !gone.is_empty() {
            cuts.push(Cut {
                ids: gone.into_iter().cloned().collect(),
                folders,
                order: places(children.iter().map(String::as_str)),
            });
        }
    }

    /// Puts it all back. A folder gone since gives its place to the nearest one above it that is left.
    fn graft(self, tree: &mut Bookmarks) -> bool {
        let before = tree.len();
        // Saved again since, somewhere of their own.
        let again = &pages(tree) - &self.twice;
        for cut in &self.cuts {
            let folder = cut
                .folders
                .iter()
                .find(|folder| folder_children(tree, folder).is_some())
                .map_or(BOOKMARKS_ROOT, String::as_str)
                .to_owned();
            // Its places mean nothing in another folder: there it goes last.
            let order = if folder == cut.folders[0] {
                &cut.order
            } else {
                &HashMap::new()
            };
            self.put(tree, &cut.ids, &folder, order, &again);
        }
        tree.len() != before
    }

    fn put(
        &self,
        tree: &mut Bookmarks,
        ids: &[String],
        folder: &str,
        order: &HashMap<String, usize>,
        again: &HashSet<String>,
    ) {
        let mut back = Vec::new();
        for id in ids {
            // Another device may have brought it back first: it stays as it is, and what was in it joins it.
            if tree.contains_key(id) || tree.len() >= BOOKMARK_LIMIT {
                continue;
            }
            let mut node = match self.nodes.get(id) {
                Some(BookmarkNode::Url { url, .. }) if again.contains(url) => continue,
                Some(node) => node.clone(),
                None => continue,
            };
            match &mut node {
                BookmarkNode::Url { parent_id, .. } => *parent_id = folder.into(),
                BookmarkNode::Folder {
                    parent_id,
                    children,
                    ..
                } => {
                    *parent_id = Some(folder.into());
                    children.clear();
                }
            }
            tree.insert(id.clone(), node);
            back.push(id.clone());
        }
        if let Some(children) = children_mut(tree, folder) {
            rejoin(children, back, order, String::as_str);
        }
        for id in ids {
            if let Some(inside) = folder_children(&self.nodes, id)
                && folder_children(tree, id).is_some()
            {
                let order = places(inside.iter().map(String::as_str));
                self.put(tree, inside, id, &order, again);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Action;
    use crate::store::model::{DownloadEvent, DownloadEventState, create_tab};
    use crate::store::start_store as open;

    const SPACE: &str = "personal";

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    fn visit(store: &BrowserStore, site: &str, now: i64) {
        assert!(store.dispatch(Action::Visit {
            space_id: SPACE.into(),
            url: site.into(),
            title: format!("Title of {site}"),
            favicon: None,
            now,
        }));
    }

    fn history(store: &BrowserStore) -> Vec<HistoryEntry> {
        store.history(SPACE.into(), String::new(), 0, 1000)
    }

    fn other_change(store: &BrowserStore) {
        assert!(store.dispatch(Action::SetSpaceColor {
            id: SPACE.into(),
            color: SpaceColor::Red,
        }));
    }

    #[test]
    fn history_comes_back_with_its_visits_in_one_change_and_once() {
        let (_dir, store) = open();
        for (at, site) in [
            "https://a.example/",
            "https://b.example/",
            "https://c.example/",
        ]
        .into_iter()
        .enumerate()
        {
            visit(&store, site, at as i64 + 10);
            visit(&store, site, at as i64 + 20);
        }
        let before = history(&store);
        let revision = store.revision();
        let ids = names(&[
            "https://b.example/",
            "https://a.example/",
            "https://no.example/",
        ]);
        let removal = store
            .remove_listed(ListedKind::History, SPACE.into(), ids.clone())
            .unwrap();
        assert_eq!(removal.count(), 2);
        assert_eq!(store.revision(), revision + 1);
        assert_eq!(history(&store).len(), 1);
        assert!(
            store
                .remove_listed(ListedKind::History, SPACE.into(), ids)
                .is_none()
        );
        assert_eq!(store.revision(), revision + 1);

        other_change(&store);
        assert!(store.undo_removal(removal.clone()));
        assert_eq!(store.revision(), revision + 3);
        assert_eq!(history(&store), before);
        assert_eq!(store.spaces()[0].color, SpaceColor::Red);
        assert!(!store.undo_removal(removal));
    }

    #[test]
    fn undo_does_not_count_synced_visits_twice() {
        let (_dir, store) = open();
        let url = "https://a.example/";
        visit(&store, url, 1);
        let gone = store
            .remove_listed(ListedKind::History, SPACE.into(), names(&[url]))
            .unwrap();
        store.dispatch(Action::SyncHistory {
            entries: vec![crate::store::model::SyncedVisit {
                url: url.into(),
                title: "Peer".into(),
                favicon: None,
                visits: 3,
                last_visit: 3,
            }],
            removed: vec![],
        });
        visit(&store, url, 4);
        store.undo_removal(gone);
        assert_eq!(history(&store)[0].visits, 4);
    }

    #[test]
    fn undo_includes_all_later_local_visits() {
        let (_dir, store) = open();
        let url = "https://a.example/";
        visit(&store, url, 1);
        let gone = store
            .remove_listed(ListedKind::History, SPACE.into(), names(&[url]))
            .unwrap();
        visit(&store, url, 2);
        visit(&store, url, 3);
        assert!(store.undo_removal(gone));
        assert_eq!(history(&store)[0].visits, 3);
    }

    #[test]
    fn a_page_visited_again_adds_its_visits_to_the_old_ones() {
        let (_dir, store) = open();
        for now in 1..=3 {
            visit(&store, "https://a.example/", now);
        }
        visit(&store, "https://b.example/", 4);
        let take = || {
            store.remove_listed(
                ListedKind::History,
                SPACE.into(),
                names(&["https://a.example/"]),
            )
        };
        let removal = take().unwrap();
        visit(&store, "https://a.example/", 9);
        assert!(store.undo_removal(removal));
        let pages = history(&store);
        assert_eq!(pages.len(), 2);
        assert_eq!((pages[0].visits, pages[0].last_visit), (4, 9));

        // Clearing the list is for good.
        let removal = take().unwrap();
        store.dispatch(Action::ClearHistory { space_id: None });
        assert!(!store.undo_removal(removal));
        assert!(history(&store).is_empty());
    }

    fn archive(store: &BrowserStore) -> Vec<(String, i64)> {
        store
            .archive(SPACE.into())
            .into_iter()
            .map(|entry| (entry.tab.id, entry.closed_at))
            .collect()
    }

    fn open_and_archive(store: &BrowserStore, ids: std::ops::Range<usize>, now: i64) {
        let tabs: Vec<String> = ids.map(|at| format!("t{at}")).collect();
        for id in &tabs {
            let url = format!("https://{id}.example/");
            store.dispatch(Action::NewTab {
                tab: create_tab(id, now, &url, false, SPACE),
                background: true,
            });
        }
        let start = create_tab(&format!("start{now}"), now, "", false, SPACE);
        assert!(store.close_tabs(tabs, start, true, now).is_some());
    }

    #[test]
    fn two_hundred_archived_tabs_go_and_come_back_in_one_change_each() {
        let (_dir, store) = open();
        open_and_archive(&store, 0..100, 10);
        open_and_archive(&store, 100..210, 20);
        let before = archive(&store);
        let ids: Vec<String> = before[5..205].iter().map(|(id, _)| id.clone()).collect();
        let revision = store.revision();
        let removal = store
            .remove_listed(ListedKind::Archive, SPACE.into(), ids)
            .unwrap();
        assert_eq!((removal.count(), store.revision()), (200, revision + 1));
        assert_eq!(archive(&store).len(), 10);

        // Another tab archived meanwhile stays on top.
        open_and_archive(&store, 900..901, 30);
        let revision = store.revision();
        assert!(store.undo_removal(removal));
        assert_eq!(store.revision(), revision + 1);
        let after = archive(&store);
        assert_eq!(after[0], ("t900".into(), 30));
        assert_eq!(after[1..], before);
    }

    #[test]
    fn a_page_archived_again_is_not_there_twice() {
        let (_dir, store) = open();
        open_and_archive(&store, 0..3, 10);
        let removal = store
            .remove_listed(ListedKind::Archive, SPACE.into(), names(&["t0", "t1"]))
            .unwrap();
        store.dispatch(Action::NewTab {
            tab: create_tab("new", 20, "https://t1.example/", false, SPACE),
            background: true,
        });
        let start = create_tab("again", 20, "", false, SPACE);
        store.close_tabs(names(&["new"]), start, true, 20);
        assert!(store.undo_removal(removal));
        let ids: Vec<String> = archive(&store).into_iter().map(|(id, _)| id).collect();
        assert_eq!(ids, ["new", "t0", "t2"]);
    }

    fn download(store: &BrowserStore, id: &str, state: DownloadEventState, now: i64) {
        store.dispatch(Action::Download {
            update: DownloadEvent {
                id: id.into(),
                url: format!("https://files.example/{id}"),
                filename: format!("{id}.zip"),
                state,
                received: 5,
                total: 10,
                path: (state == DownloadEventState::Finished).then(|| format!("/files/{id}.zip")),
                error: None,
                waiting: None,
                private: false,
                profile: None,
            },
            now,
        });
    }

    #[test]
    fn downloads_come_back_to_their_places_and_a_stopped_one_stays_stopped() {
        let (_dir, store) = open();
        for (at, id) in ["a", "b", "c", "d"].into_iter().enumerate() {
            download(&store, id, DownloadEventState::Finished, at as i64);
        }
        download(&store, "coming", DownloadEventState::Progress, 8);
        download(&store, "late", DownloadEventState::Progress, 9);
        let before = store.downloads();
        let removal = store
            .remove_listed(
                ListedKind::Downloads,
                SPACE.into(),
                names(&["a", "c", "coming", "late"]),
            )
            .unwrap();
        let left: Vec<String> = store.downloads().into_iter().map(|item| item.id).collect();
        assert_eq!(left, ["d", "b"]);

        download(&store, "new", DownloadEventState::Progress, 20);
        download(&store, "late", DownloadEventState::Finished, 21);
        assert!(store.undo_removal(removal));
        let after = store.downloads();
        let ids: Vec<&str> = after.iter().map(|item| item.id.as_str()).collect();
        assert_eq!(ids, ["new", "late", "coming", "d", "c", "b", "a"]);
        assert_eq!(
            (after[1].state, after[1].started_at),
            (DownloadState::Finished, 9)
        );
        assert_eq!(after[2].state, DownloadState::Cancelled);
        assert_eq!(after[3..], before[2..]);
    }

    /// A list of folders and pages: `inbox [one two]`, `trips [paris [hotel] rome]`, `news`.
    fn bookmarked() -> (tempfile::TempDir, Arc<BrowserStore>) {
        let (dir, store) = open();
        let root = BOOKMARKS_ROOT;
        let add = |nodes: Vec<BookmarkNode>| {
            assert!(store.dispatch(Action::AddBookmarks {
                space_id: SPACE.into(),
                nodes,
            }));
        };
        let folder = |id: &str, parent: &str| BookmarkNode::Folder {
            id: id.into(),
            parent_id: Some(parent.into()),
            title: id.into(),
            children: Vec::new(),
            added_at: 1,
        };
        add(vec![folder("inbox", root)]);
        add(vec![folder("trips", root)]);
        add(vec![page("news", root)]);
        add(vec![folder("paris", "trips")]);
        add(vec![page("rome", "trips")]);
        add(vec![page("hotel", "paris")]);
        add(vec![page("one", "inbox")]);
        add(vec![page("two", "inbox")]);
        (dir, store)
    }

    fn page(id: &str, parent: &str) -> BookmarkNode {
        BookmarkNode::Url {
            id: id.into(),
            parent_id: parent.into(),
            title: id.into(),
            url: format!("https://{id}.example/"),
            added_at: 2,
        }
    }

    fn take(store: &BrowserStore, ids: &[&str]) -> Arc<ListedRemoval> {
        store
            .remove_listed(ListedKind::Bookmarks, SPACE.into(), names(ids))
            .unwrap()
    }

    fn children(store: &BrowserStore, folder: &str) -> Vec<String> {
        folder_children(&store.bookmarks(SPACE.into()), folder)
            .unwrap()
            .clone()
    }

    #[test]
    fn a_folder_comes_back_with_everything_in_it_where_it_was() {
        let (_dir, store) = bookmarked();
        let before = store.bookmarks(SPACE.into());
        let revision = store.revision();
        // A row inside a folder that goes too is part of that folder.
        let removal = take(&store, &["trips", "hotel", "one"]);
        assert_eq!((removal.count(), store.revision()), (2, revision + 1));
        assert_eq!(children(&store, BOOKMARKS_ROOT), ["inbox", "news"]);
        assert_eq!(store.bookmarks(SPACE.into()).len(), 4);
        other_change(&store);
        assert!(store.undo_removal(removal));
        assert_eq!(store.bookmarks(SPACE.into()), before);
    }

    #[test]
    fn bookmarks_join_what_the_tree_became() {
        let (_dir, store) = bookmarked();
        let inside = take(&store, &["hotel", "rome"]);
        let outer = take(&store, &["trips"]);
        // The folder it was in is gone, so it goes to the nearest one that is left: the top.
        assert!(store.undo_removal(inside));
        assert_eq!(
            children(&store, BOOKMARKS_ROOT),
            ["inbox", "news", "hotel", "rome"]
        );
        assert!(store.undo_removal(outer));
        assert_eq!(
            children(&store, BOOKMARKS_ROOT),
            ["inbox", "trips", "news", "hotel", "rome"]
        );

        // Saved again elsewhere: it stays there, once.
        let removal = take(&store, &["one", "two"]);
        store.dispatch(Action::SaveBookmark {
            space_id: SPACE.into(),
            bookmark: BookmarkNode::Url {
                id: "again".into(),
                parent_id: "paris".into(),
                title: "One".into(),
                url: "https://one.example/".into(),
                added_at: 9,
            },
        });
        assert!(store.undo_removal(removal));
        assert_eq!(children(&store, "inbox"), ["two"]);
        assert_eq!(children(&store, "paris"), ["again"]);
    }

    #[test]
    fn a_page_saved_twice_comes_back_twice() {
        let (_dir, store) = bookmarked();
        let copy = BookmarkNode::Url {
            id: "copy".into(),
            parent_id: "inbox".into(),
            title: "News".into(),
            url: "https://news.example/".into(),
            added_at: 3,
        };
        store.dispatch(Action::AddBookmarks {
            space_id: SPACE.into(),
            nodes: vec![copy],
        });
        let before = store.bookmarks(SPACE.into());
        for ids in [&["news", "copy"][..], &["copy"]] {
            let removal = take(&store, ids);
            assert!(store.undo_removal(removal));
            assert_eq!(store.bookmarks(SPACE.into()), before);
        }
    }

    #[test]
    fn nothing_comes_back_to_a_deleted_space_or_after_clearing() {
        let (_dir, store) = open();
        store.dispatch(Action::CreateSpace {
            space: BrowserSpace {
                id: "work".into(),
                name: "Work".into(),
                color: SpaceColor::Blue,
                icon: None,
            },
            blank_tab: create_tab("w", 1, "", false, "work"),
        });
        store.dispatch(Action::Visit {
            space_id: "work".into(),
            url: "https://a.example/".into(),
            title: "A".into(),
            favicon: None,
            now: 1,
        });
        let removal = store
            .remove_listed(
                ListedKind::History,
                "work".into(),
                names(&["https://a.example/"]),
            )
            .unwrap();
        store.dispatch(Action::DeleteSpace {
            id: "work".into(),
            blank_tab: create_tab("b", 2, "", false, SPACE),
        });
        assert!(!store.undo_removal(removal));

        visit(&store, "https://b.example/", 3);
        let removal = store
            .remove_listed(
                ListedKind::History,
                SPACE.into(),
                names(&["https://b.example/"]),
            )
            .unwrap();
        store.clear_browsing_data(Default::default(), "n".into(), 4);
        assert!(!store.undo_removal(removal));
        assert!(history(&store).is_empty());
    }
}

#[cfg(test)]
#[test]
fn cleared_history_cannot_be_undone_by_a_concurrent_removal() {
    use super::Action;
    use std::sync::Barrier;
    let dir = tempfile::tempdir().unwrap();
    let store = BrowserStore::open(dir.path().to_string_lossy().into(), "tab".into(), 1);
    let start = Barrier::new(2);
    let end = Barrier::new(2);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            for _ in 0..10000 {
                start.wait();
                store.edit_for_good(|data| {
                    data.history.clear();
                    true
                });
                end.wait();
            }
        });
        let mut restored = false;
        for now in 1..=10000 {
            store.dispatch(Action::Visit {
                space_id: "personal".into(),
                url: "https://a.example/".into(),
                title: "A".into(),
                favicon: None,
                now,
            });
            start.wait();
            let gone = store.remove_listed(
                ListedKind::History,
                "personal".into(),
                vec!["https://a.example/".into()],
            );
            end.wait();
            if let Some(gone) = gone {
                restored |= store.undo_removal(gone);
            }
        }
        assert!(!restored);
    });
}
