//! What the sidebar lists (components/sidebar/sidebarEntries.ts): the Essentials, the Pinned section's rows and
//! folders, the pinned groups, and the list. A row is an entry: `t:<tab>`, `s:<split>`, `g:<group>` or `f:<folder>`.

use std::collections::{HashMap, HashSet};

use super::Browser;
use super::folders::MAX_FOLDER_DEPTH;
use crate::model::SplitView;

/// The window's sidebar, top to bottom.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SidebarEntries {
    /// The Essentials' tabs (tiles).
    pub tiles: Vec<String>,
    /// The Pinned section: `t:`, `s:` and `f:` entries.
    pub pinned: Vec<String>,
    /// Pinned groups' ids.
    pub pinned_groups: Vec<String>,
    /// Today's tabs: `t:`, `s:` and `g:` entries.
    pub list: Vec<String>,
}

impl SidebarEntries {
    /// The rows under the tiles, top to bottom: the Pinned section, the pinned groups, then the list.
    pub fn rows(&self) -> impl Iterator<Item = String> + '_ {
        self.pinned
            .iter()
            .cloned()
            .chain(self.pinned_groups.iter().map(|g| format!("g:{g}")))
            .chain(self.list.iter().cloned())
    }
}

/// A sidebar entry's kind and id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Entry<'a> {
    Tab(&'a str),
    Split(&'a str),
    Group(&'a str),
    Folder(&'a str),
}

impl<'a> Entry<'a> {
    pub fn parse(entry: &'a str) -> Option<Self> {
        let (kind, id) = entry.split_once(':')?;
        match kind {
            "t" => Some(Self::Tab(id)),
            "s" => Some(Self::Split(id)),
            "g" => Some(Self::Group(id)),
            "f" => Some(Self::Folder(id)),
            _ => None,
        }
    }

    /// Formats the entry back into its sidebar key (`t:<id>`, `s:<id>`, `g:<id>`, `f:<id>`).
    pub fn to_key(self) -> String {
        match self {
            Self::Tab(id) => format!("t:{id}"),
            Self::Split(id) => format!("s:{id}"),
            Self::Group(id) => format!("g:{id}"),
            Self::Folder(id) => format!("f:{id}"),
        }
    }
}

/// Single-pass O(N + F + S) index of pinned folders, child folders, descendant tabs, and split
/// rows for one space, reusable by `sidebar_layout` and `numbered_tabs`.
pub struct FolderLayoutIndex<'a> {
    browser: &'a Browser,
    space_id: &'a str,
    split_row_of_tab: HashMap<&'a str, &'a str>,
    entries: HashMap<&'a str, Vec<Entry<'a>>>,
    recursive_tabs: HashMap<&'a str, Vec<&'a str>>,
}

impl<'a> FolderLayoutIndex<'a> {
    /// Whether `folder_id` belongs to this index's space (and is therefore answered in O(1)).
    pub fn is_indexed_folder(&self, folder_id: &str) -> bool {
        self.browser
            .pinned_folders
            .get(folder_id)
            .is_some_and(|f| f.space_id == self.space_id)
    }

    /// Immediate rows and child folders of `folder_id` in sidebar order (empty if absent or empty).
    pub fn folder_entries(&self, folder_id: &str) -> &[Entry<'a>] {
        self.entries.get(folder_id).map_or(&[], Vec::as_slice)
    }

    /// All descendant pinned row tab ids of `folder_id` in list order.
    pub fn folder_tab_ids(&self, folder_id: &str) -> &[&'a str] {
        self.recursive_tabs
            .get(folder_id)
            .map_or(&[], Vec::as_slice)
    }

    /// Whether `folder_id` has no immediate child folders or descendant pinned rows.
    pub fn folder_is_empty(&self, folder_id: &str) -> bool {
        self.entries.get(folder_id).is_none_or(Vec::is_empty)
    }

    /// A group's immediate rows (tabs, or splits collapsed to one entry), using the precomputed split index.
    pub fn group_entries(&self, group_id: &str) -> Vec<Entry<'a>> {
        let Some(g) = self.browser.groups.get(group_id) else {
            return Vec::new();
        };
        let mut seen = HashSet::with_capacity(g.tab_ids.len());
        g.tab_ids
            .iter()
            .map(|id| split_entry_ref(id.as_str(), &self.split_row_of_tab))
            .filter(|e| seen.insert(*e))
            .collect()
    }
}

/// Depth cap matching `folder_entries` (`seen_ancestors: [&str; 10]`, yielding up to 11 folders in chain).
const FOLDER_CHAIN_MAX: usize = 11;
/// Depth cap matching `folder_tab_ids` and `folder_root_ref` (`MAX_FOLDER_DEPTH + 4` = 9 hops, 10 folders).
const FOLDER_TAB_CHAIN_MAX: usize = MAX_FOLDER_DEPTH + 5;

fn split_entry_ref<'a>(tab_id: &'a str, splits: &HashMap<&'a str, &'a str>) -> Entry<'a> {
    splits
        .get(tab_id)
        .copied()
        .map_or(Entry::Tab(tab_id), Entry::Split)
}

impl Browser {
    /// Collects the ancestor chain starting at `own_id` (stopping on cycles or `FOLDER_CHAIN_MAX`).
    fn folder_ancestor_chain(&self, own_id: &str) -> ([&str; FOLDER_CHAIN_MAX], usize) {
        let mut chain = [""; FOLDER_CHAIN_MAX];
        let mut len = 0usize;
        let mut at = self.pinned_folders.get(own_id);
        while let Some(x) = at {
            let xid = x.id.as_str();
            if chain[..len].contains(&xid) {
                break;
            }
            chain[len] = xid;
            len += 1;
            if len == FOLDER_CHAIN_MAX {
                break;
            }
            at = x
                .parent_id
                .as_ref()
                .and_then(|p| self.pinned_folders.get(p));
        }
        (chain, len)
    }

    /// Indexes one pinned-row tab into per-folder `entries`, `seen_folder_children`, and optional `recursive_tabs`.
    #[allow(clippy::too_many_arguments)]
    fn index_folder_tab<'a>(
        &'a self,
        tab_id: &'a str,
        own_id: &str,
        space_ref: &str,
        splits: &HashMap<&'a str, &'a str>,
        collect_recursive_tabs: bool,
        seen_folder_tabs: &mut HashSet<&'a str>,
        seen_folder_splits: &mut HashSet<(&'a str, &'a str)>,
        seen_folder_children: &mut HashSet<(&'a str, &'a str)>,
        entries: &mut HashMap<&'a str, Vec<Entry<'a>>>,
        recursive_tabs: &mut HashMap<&'a str, Vec<&'a str>>,
    ) -> ([&'a str; FOLDER_CHAIN_MAX], usize) {
        let (chain, len) = self.folder_ancestor_chain(own_id);
        if len == 0 {
            return (chain, 0);
        }
        let own = chain[0];
        if self.pinned_folders[own].space_id == space_ref {
            if collect_recursive_tabs {
                recursive_tabs.entry(own).or_default().push(tab_id);
            }
            let entry = split_entry_ref(tab_id, splits);
            let fresh = match entry {
                Entry::Split(sid) => seen_folder_splits.insert((own, sid)),
                Entry::Tab(tid) => seen_folder_tabs.insert(tid),
                _ => true,
            };
            if fresh {
                entries.entry(own).or_default().push(entry);
            }
        }
        for d in 1..len {
            let anc = chain[d];
            if self.pinned_folders[anc].space_id != space_ref {
                continue;
            }
            if collect_recursive_tabs && d < FOLDER_TAB_CHAIN_MAX {
                recursive_tabs.entry(anc).or_default().push(tab_id);
            }
            let child = chain[d - 1];
            if seen_folder_children.insert((anc, child)) {
                entries.entry(anc).or_default().push(Entry::Folder(child));
            }
        }
        (chain, len)
    }

    fn finalize_folder_index<'a>(
        &'a self,
        space_ref: &'a str,
        split_row_of_tab: HashMap<&'a str, &'a str>,
        child_folders: HashMap<&'a str, Vec<&'a str>>,
        seen_folder_children: &HashSet<(&'a str, &'a str)>,
        mut entries: HashMap<&'a str, Vec<Entry<'a>>>,
        recursive_tabs: HashMap<&'a str, Vec<&'a str>>,
    ) -> FolderLayoutIndex<'a> {
        let mut empty_buf: Vec<&'a str> = Vec::new();
        for (parent_id, children) in child_folders {
            empty_buf.clear();
            for child in children {
                if !seen_folder_children.contains(&(parent_id, child)) {
                    empty_buf.push(child);
                }
            }
            if !empty_buf.is_empty() {
                let list = entries.entry(parent_id).or_default();
                self.insert_empty_entries(list, &empty_buf);
            }
        }
        FolderLayoutIndex {
            browser: self,
            space_id: space_ref,
            split_row_of_tab,
            entries,
            recursive_tabs,
        }
    }

    /// Builds a standalone `FolderLayoutIndex` for `space_id` in a single O(N + F + S) pass.
    pub fn folder_layout_index<'a>(&'a self, space_id: &'a str) -> FolderLayoutIndex<'a> {
        let split_row_of_tab = self.split_row_index();
        let mut has_folders_in_space = false;
        let mut child_folders: HashMap<&'a str, Vec<&'a str>> = HashMap::new();
        for f in self.pinned_folders.values() {
            if f.space_id == space_id {
                has_folders_in_space = true;
                if let Some(parent) = f.parent_id.as_deref() {
                    child_folders.entry(parent).or_default().push(f.id.as_str());
                }
            }
        }
        if !has_folders_in_space {
            return FolderLayoutIndex {
                browser: self,
                space_id,
                split_row_of_tab,
                entries: HashMap::new(),
                recursive_tabs: HashMap::new(),
            };
        }
        let mut seen_folder_tabs: HashSet<&'a str> = HashSet::new();
        let mut seen_folder_splits: HashSet<(&'a str, &'a str)> = HashSet::new();
        let mut seen_folder_children: HashSet<(&'a str, &'a str)> = HashSet::new();
        let mut entries: HashMap<&'a str, Vec<Entry<'a>>> = HashMap::new();
        let mut recursive_tabs: HashMap<&'a str, Vec<&'a str>> = HashMap::new();
        for id in self.list_ids(space_id) {
            let Some(tab) = self
                .tabs
                .get(id)
                .filter(|t| t.is_row() && t.space_id == space_id)
            else {
                continue;
            };
            let Some(own) = tab.folder_id.as_deref() else {
                continue;
            };
            self.index_folder_tab(
                id.as_str(),
                own,
                space_id,
                &split_row_of_tab,
                true,
                &mut seen_folder_tabs,
                &mut seen_folder_splits,
                &mut seen_folder_children,
                &mut entries,
                &mut recursive_tabs,
            );
        }
        self.finalize_folder_index(
            space_id,
            split_row_of_tab,
            child_folders,
            &seen_folder_children,
            entries,
            recursive_tabs,
        )
    }

    /// Builds both `SidebarEntries` and `FolderLayoutIndex` for a window/space in a single O(N + F + S) pass.
    pub fn sidebar_layout_index<'a>(
        &'a self,
        window_id: &str,
        space_id: Option<&'a str>,
    ) -> (SidebarEntries, FolderLayoutIndex<'a>) {
        self.build_sidebar_and_index(window_id, space_id, true)
    }

    fn build_sidebar_and_index<'a>(
        &'a self,
        window_id: &str,
        space_id: Option<&'a str>,
        collect_recursive_tabs: bool,
    ) -> (SidebarEntries, FolderLayoutIndex<'a>) {
        let tiles = self.favorite_tab_ids(window_id, space_id);
        let mut sidebar = SidebarEntries {
            tiles,
            ..Default::default()
        };
        let group_of: HashMap<&'a str, &'a str> = self
            .groups
            .values()
            .flat_map(|g| g.tab_ids.iter().map(move |id| (id.as_str(), g.id.as_str())))
            .collect();
        let split_row_of_tab = self.split_row_index();
        let w = self.windows.get(window_id);
        let space_ref: &'a str = w.map_or("", |w| {
            if w.is_small() {
                w.space_id.as_str()
            } else {
                space_id.unwrap_or(w.space_id.as_str())
            }
        });
        let empty_root_space: Option<&'a str> = space_id.or_else(|| w.map(|w| w.space_id.as_str()));
        let is_small = w.is_some_and(|w| w.is_small());
        let list_key: &'a str = match w {
            Some(w) if w.is_small() => w.id.as_str(),
            Some(_) => space_ref,
            None => "",
        };

        // Single pass over pinned_folders: collect root folders (for empty root placement)
        // and child folders per parent (for FolderLayoutIndex).
        let mut root_folders: Vec<&'a str> = Vec::new();
        let mut child_folders: HashMap<&'a str, Vec<&'a str>> = HashMap::new();
        let mut has_folders_in_space = false;
        for f in self.pinned_folders.values() {
            if f.parent_id.is_none() && empty_root_space.is_none_or(|s| f.space_id == s) {
                root_folders.push(f.id.as_str());
            }
            if !space_ref.is_empty() && f.space_id == space_ref {
                has_folders_in_space = true;
                if let Some(parent) = f.parent_id.as_deref() {
                    child_folders.entry(parent).or_default().push(f.id.as_str());
                }
            }
        }

        let mut seen_roots: HashSet<&'a str> = HashSet::new();
        let mut seen_groups: HashSet<&'a str> = HashSet::new();
        let mut seen_splits: HashSet<&'a str> = HashSet::new();
        let mut seen_tabs: HashSet<&'a str> = HashSet::new();
        let mut pinned_entries: Vec<Entry<'a>> = Vec::new();

        let mut seen_folder_tabs: HashSet<&'a str> = HashSet::new();
        let mut seen_folder_splits: HashSet<(&'a str, &'a str)> = HashSet::new();
        let mut seen_folder_children: HashSet<(&'a str, &'a str)> = HashSet::new();
        let mut folder_entries: HashMap<&'a str, Vec<Entry<'a>>> = HashMap::new();
        let mut recursive_tabs: HashMap<&'a str, Vec<&'a str>> = HashMap::new();

        let combined_folder_pass = has_folders_in_space && !is_small && list_key == space_ref;

        for id in self.list_ids(list_key) {
            let Some(tab) = self.tabs.get(id).filter(|t| t.space_id == space_ref) else {
                continue;
            };
            let indexed_chain = if combined_folder_pass
                && tab.is_row()
                && let Some(own) = tab.folder_id.as_deref()
            {
                Some(self.index_folder_tab(
                    id.as_str(),
                    own,
                    space_ref,
                    &split_row_of_tab,
                    collect_recursive_tabs,
                    &mut seen_folder_tabs,
                    &mut seen_folder_splits,
                    &mut seen_folder_children,
                    &mut folder_entries,
                    &mut recursive_tabs,
                ))
            } else {
                None
            };
            if tab.pinned {
                continue;
            }
            if tab.is_row() {
                let root = tab
                    .folder_id
                    .as_deref()
                    .and_then(|own| self.pinned_folders.get(own))
                    .filter(|f| tab.space_id == f.space_id)
                    .and_then(|f| {
                        if let Some((chain, len)) = indexed_chain {
                            (len > 0).then(|| chain[(len - 1).min(FOLDER_TAB_CHAIN_MAX - 1)])
                        } else {
                            self.folder_root_ref(&f.id)
                        }
                    });
                match root {
                    Some(root) => {
                        if seen_roots.insert(root) {
                            pinned_entries.push(Entry::Folder(root));
                        }
                    }
                    None => {
                        let entry = split_entry_ref(id.as_str(), &split_row_of_tab);
                        let fresh = match entry {
                            Entry::Split(sid) => seen_splits.insert(sid),
                            Entry::Tab(tid) => seen_tabs.insert(tid),
                            _ => true,
                        };
                        if fresh {
                            pinned_entries.push(entry);
                        }
                    }
                }
                continue;
            }
            if tab.live_item.is_some() {
                continue;
            }
            if let Some(g) = group_of.get(id.as_str()).copied() {
                if seen_groups.insert(g) {
                    if self.groups[g].pinned {
                        sidebar.pinned_groups.push(g.to_owned());
                    } else {
                        sidebar.list.push(format!("g:{g}"));
                    }
                }
                continue;
            }
            let entry = split_entry_ref(id.as_str(), &split_row_of_tab);
            let fresh = match entry {
                Entry::Split(sid) => seen_splits.insert(sid),
                Entry::Tab(tid) => seen_tabs.insert(tid),
                _ => true,
            };
            if fresh {
                sidebar.list.push(entry.to_key());
            }
        }

        // Empty root folders keep the place they were left at; old ones without one go after the rows.
        if !root_folders.is_empty() {
            let empty_roots: Vec<&'a str> = root_folders
                .into_iter()
                .filter(|id| !seen_roots.contains(id))
                .collect();
            self.insert_empty_entries(&mut pinned_entries, &empty_roots);
        }
        sidebar.pinned = pinned_entries.into_iter().map(Entry::to_key).collect();

        // For small windows (Little Bay), list_key != space_ref, so index space_ref's folder tabs separately.
        if has_folders_in_space && !combined_folder_pass {
            for id in self.list_ids(space_ref) {
                let Some(tab) = self
                    .tabs
                    .get(id)
                    .filter(|t| t.is_row() && t.space_id == space_ref)
                else {
                    continue;
                };
                let Some(own) = tab.folder_id.as_deref() else {
                    continue;
                };
                self.index_folder_tab(
                    id.as_str(),
                    own,
                    space_ref,
                    &split_row_of_tab,
                    collect_recursive_tabs,
                    &mut seen_folder_tabs,
                    &mut seen_folder_splits,
                    &mut seen_folder_children,
                    &mut folder_entries,
                    &mut recursive_tabs,
                );
            }
        }

        let index = self.finalize_folder_index(
            space_ref,
            split_row_of_tab,
            child_folders,
            &seen_folder_children,
            folder_entries,
            recursive_tabs,
        );
        (sidebar, index)
    }

    /// The window's sidebar for its space, or for `space_id`'s (a swipe's neighbour).
    pub fn sidebar_entries(&self, window_id: &str, space_id: Option<&str>) -> SidebarEntries {
        // Favourites are shared by the spaces with this space's profile: theirs show here too.
        let tiles = self.favorite_tab_ids(window_id, space_id);
        let mut entries = SidebarEntries {
            tiles,
            ..Default::default()
        };
        let group_of: HashMap<&str, &str> = self
            .groups
            .values()
            .flat_map(|g| g.tab_ids.iter().map(move |id| (id.as_str(), g.id.as_str())))
            .collect();
        let splits = self.split_row_index();
        let mut seen_roots: HashSet<&str> = HashSet::new();
        let mut seen_groups: HashSet<&str> = HashSet::new();
        let mut seen_splits: HashSet<&str> = HashSet::new();
        let mut seen_tabs: HashSet<&str> = HashSet::new();
        let mut pinned_entries: Vec<Entry<'_>> = Vec::new();
        let w = self.windows.get(window_id);
        let space_ref = w.map_or("", |w| {
            if w.is_small() {
                w.space_id.as_str()
            } else {
                space_id.unwrap_or(&w.space_id)
            }
        });
        let list_key = match w {
            Some(w) if w.is_small() => w.id.as_str(),
            Some(_) => space_ref,
            None => "",
        };
        for id in self.list_ids(list_key) {
            let Some(tab) = self.tabs.get(id).filter(|t| t.space_id == space_ref) else {
                continue;
            };
            if tab.pinned {
                continue;
            }
            if tab.is_row() {
                let root = tab
                    .folder_id
                    .as_ref()
                    .and_then(|f| self.pinned_folders.get(f))
                    .filter(|f| {
                        tab.folder_id.as_deref() == Some(&f.id) && tab.space_id == f.space_id
                    })
                    .and_then(|f| self.folder_root_ref(&f.id));
                match root {
                    Some(root) => {
                        if seen_roots.insert(root) {
                            pinned_entries.push(Entry::Folder(root));
                        }
                    }
                    None => {
                        let entry = split_entry_ref(id.as_str(), &splits);
                        let fresh = match entry {
                            Entry::Split(sid) => seen_splits.insert(sid),
                            Entry::Tab(tid) => seen_tabs.insert(tid),
                            _ => true,
                        };
                        if fresh {
                            pinned_entries.push(entry);
                        }
                    }
                }
                continue;
            }
            if tab.live_item.is_some() {
                continue;
            }
            if let Some(g) = group_of.get(id.as_str()).copied() {
                if seen_groups.insert(g) {
                    if self.groups[g].pinned {
                        entries.pinned_groups.push(g.to_owned());
                    } else {
                        entries.list.push(format!("g:{g}"));
                    }
                }
                continue;
            }
            let entry = split_entry_ref(id.as_str(), &splits);
            let fresh = match entry {
                Entry::Split(sid) => seen_splits.insert(sid),
                Entry::Tab(tid) => seen_tabs.insert(tid),
                _ => true,
            };
            if fresh {
                entries.list.push(entry.to_key());
            }
        }
        // Empty folders keep the place they were left at; old ones without one go after the rows.
        let space = space_id.or_else(|| w.map(|w| w.space_id.as_str()));
        let empty: Vec<&str> = self
            .pinned_folders
            .values()
            .filter(|f| {
                f.parent_id.is_none()
                    && space.is_none_or(|s| f.space_id == s)
                    && !seen_roots.contains(f.id.as_str())
            })
            .map(|f| f.id.as_str())
            .collect();
        self.insert_empty_entries(&mut pinned_entries, &empty);
        entries.pinned = pinned_entries.into_iter().map(Entry::to_key).collect();
        entries
    }

    /// The tabs ⌘1…⌘9 select: the tiles, then each row's tab (a split's shown or most recent pane).
    pub fn numbered_tabs(&self, window_id: &str) -> Vec<String> {
        let (entries, index) = self.build_sidebar_and_index(window_id, None, false);
        let active = self.active_tab_id_ref(window_id, None);
        let mut out = entries.tiles;
        for entry in &entries.pinned {
            if let Some(parsed) = Entry::parse(entry) {
                self.row_tab_indexed(parsed, active, &index, &mut out);
            }
        }
        for group in &entries.pinned_groups {
            self.row_tab_indexed(Entry::Group(group), active, &index, &mut out);
        }
        for entry in &entries.list {
            if let Some(parsed) = Entry::parse(entry) {
                self.row_tab_indexed(parsed, active, &index, &mut out);
            }
        }
        out
    }

    fn row_tab_indexed(
        &self,
        entry: Entry<'_>,
        active: Option<&str>,
        index: &FolderLayoutIndex<'_>,
        out: &mut Vec<String>,
    ) {
        match entry {
            Entry::Group(id) => {
                for child in index.group_entries(id) {
                    self.row_tab_indexed(child, active, index, out);
                }
            }
            Entry::Folder(id) => {
                if index.is_indexed_folder(id) {
                    for &child in index.folder_entries(id) {
                        self.row_tab_indexed(child, active, index, out);
                    }
                } else {
                    for child in self.folder_entries(id) {
                        if let Some(parsed) = Entry::parse(&child) {
                            self.row_tab_indexed(parsed, active, index, out);
                        }
                    }
                }
            }
            Entry::Split(id) => {
                let Some(v) = self.splits.get(id) else {
                    return;
                };
                let pinned = self.is_pinned_split(v);
                let mut best: Option<&str> = None;
                let mut best_at = f64::NEG_INFINITY;
                for pane in &v.tab_ids {
                    if !pinned && !self.tabs.get(pane).is_some_and(|t| !t.pinned_page()) {
                        continue;
                    }
                    if active == Some(pane.as_str()) {
                        out.push(pane.clone());
                        return;
                    }
                    let at = self.tabs[pane].last_active_at.0;
                    if best.is_none() || at > best_at {
                        best = Some(pane.as_str());
                        best_at = at;
                    }
                }
                if let Some(last) = best {
                    out.push(last.to_owned());
                }
            }
            Entry::Tab(id) => out.push(id.to_owned()),
        }
    }

    /// A group's rows: its tabs, a split of them as one row.
    pub fn group_entries(&self, group_id: &str) -> Vec<String> {
        let Some(g) = self.groups.get(group_id) else {
            return Vec::new();
        };
        let splits = self.split_row_index();
        let mut seen = HashSet::with_capacity(g.tab_ids.len());
        g.tab_ids
            .iter()
            .map(|id| split_entry_ref(id.as_str(), &splits))
            .filter(|e| seen.insert(*e))
            .map(Entry::to_key)
            .collect()
    }

    /// Whether `folder_id` has no immediate child folders and no descendant pinned rows.
    /// Equivalent to `self.folder_entries(folder_id).is_empty()`, without allocating.
    pub fn folder_is_empty(&self, folder_id: &str) -> bool {
        let Some(folder) = self.pinned_folders.get(folder_id) else {
            return true;
        };
        if self
            .pinned_folders
            .values()
            .any(|f| f.parent_id.as_deref() == Some(folder_id) && f.space_id == folder.space_id)
        {
            return false;
        }
        for id in self.list_ids(&self.space_list_key(&folder.space_id)) {
            let Some(t) = self
                .tabs
                .get(id)
                .filter(|t| t.is_row() && t.space_id == folder.space_id)
            else {
                continue;
            };
            let Some(own) = &t.folder_id else {
                continue;
            };
            let mut seen_ancestors: [&str; 10] = [""; 10];
            let mut seen_len = 0usize;
            let mut at = self.pinned_folders.get(own);
            while let Some(x) = at {
                if seen_ancestors[..seen_len].contains(&x.id.as_str()) {
                    break;
                }
                if x.id == folder_id {
                    return false;
                }
                if seen_len < seen_ancestors.len() {
                    seen_ancestors[seen_len] = x.id.as_str();
                    seen_len += 1;
                } else {
                    break;
                }
                at = x
                    .parent_id
                    .as_ref()
                    .and_then(|p| self.pinned_folders.get(p));
            }
        }
        true
    }

    /// A folder's immediate rows and child folders in sidebar order.
    pub fn folder_entries(&self, folder_id: &str) -> Vec<String> {
        let Some(folder) = self.pinned_folders.get(folder_id) else {
            return Vec::new();
        };
        let splits = self.split_row_index();
        let mut seen: HashSet<Entry<'_>> = HashSet::new();
        let mut out: Vec<Entry<'_>> = Vec::new();
        // Single pass over the space's tab list: walk up each pinned row's ancestor chain
        // (max depth 5, stack-allocated cycle guard) to check membership and find any immediate
        // child folder under `folder_id` without scanning the list once per child folder.
        for id in self.list_ids(&self.space_list_key(&folder.space_id)) {
            let Some(t) = self
                .tabs
                .get(id)
                .filter(|t| t.is_row() && t.space_id == folder.space_id)
            else {
                continue;
            };
            let Some(own) = &t.folder_id else {
                continue;
            };
            let mut immediate_child: Option<&str> = None;
            let mut belongs = false;
            let mut seen_ancestors: [&str; 10] = [""; 10];
            let mut seen_len = 0usize;
            let mut at = self.pinned_folders.get(own);
            while let Some(x) = at {
                if seen_ancestors[..seen_len].contains(&x.id.as_str()) {
                    break;
                }
                if x.id == folder_id {
                    belongs = true;
                    break;
                }
                immediate_child = Some(x.id.as_str());
                if seen_len < seen_ancestors.len() {
                    seen_ancestors[seen_len] = x.id.as_str();
                    seen_len += 1;
                } else {
                    break;
                }
                at = x
                    .parent_id
                    .as_ref()
                    .and_then(|p| self.pinned_folders.get(p));
            }
            if !belongs {
                continue;
            }
            let entry = immediate_child
                .map_or_else(|| split_entry_ref(id.as_str(), &splits), Entry::Folder);
            if seen.insert(entry) {
                out.push(entry);
            }
        }
        let empty: Vec<&str> = self
            .pinned_folders
            .values()
            .filter(|f| {
                f.parent_id.as_deref() == Some(folder_id)
                    && f.space_id == folder.space_id
                    && !seen.contains(&Entry::Folder(f.id.as_str()))
            })
            .map(|f| f.id.as_str())
            .collect();
        self.insert_empty_entries(&mut out, &empty);
        out.into_iter().map(Entry::to_key).collect()
    }

    /// A split's panes the sidebar shows as its row: a pinned split's all, else those that aren't pinned pages.
    pub fn split_row_tabs(&self, split: &SplitView) -> Vec<String> {
        if self.is_pinned_split(split) {
            return split.tab_ids.clone();
        }
        split
            .tab_ids
            .iter()
            .filter(|id| self.tabs.get(*id).is_some_and(|t| !t.pinned_page()))
            .cloned()
            .collect()
    }

    /// The splits each tab is a pane of.
    fn split_index(&self) -> HashMap<&str, Vec<&SplitView>> {
        if self.splits.is_empty() {
            return HashMap::new();
        }
        let mut index: HashMap<&str, Vec<&SplitView>> =
            HashMap::with_capacity(self.splits.len() * 2);
        for v in self.splits.values() {
            for id in &v.tab_ids {
                index.entry(id.as_str()).or_default().push(v);
            }
        }
        index
    }

    /// Tab id -> first split id whose sidebar row shows that tab (>= 2 visible panes).
    fn split_row_index(&self) -> HashMap<&str, &str> {
        if self.splits.is_empty() {
            return HashMap::new();
        }
        let mut index: HashMap<&str, &str> = HashMap::with_capacity(self.splits.len() * 2);
        for v in self.splits.values() {
            if self.is_pinned_split(v) {
                if v.tab_ids.len() >= 2 {
                    for id in &v.tab_ids {
                        index.entry(id.as_str()).or_insert(v.id.as_str());
                    }
                }
            } else {
                let count = v
                    .tab_ids
                    .iter()
                    .filter(|id| self.tabs.get(*id).is_some_and(|t| !t.pinned_page()))
                    .count();
                if count >= 2 {
                    for id in &v.tab_ids {
                        if self.tabs.get(id).is_some_and(|t| !t.pinned_page()) {
                            index.entry(id.as_str()).or_insert(v.id.as_str());
                        }
                    }
                }
            }
        }
        index
    }

    /// Puts each empty folder before the row it was left in front of (its `before_id`), else at the end.
    fn insert_empty_entries<'a>(&'a self, entries: &mut Vec<Entry<'a>>, empty_ids: &[&'a str]) {
        if empty_ids.is_empty() {
            return;
        }
        let mut pending: Vec<&'a str> = empty_ids.to_vec();
        let mut pending_set: HashSet<&'a str> = empty_ids.iter().copied().collect();
        let mut keys: HashSet<Entry<'a>> = HashSet::with_capacity(entries.len() + empty_ids.len());
        keys.extend(entries.iter().copied());
        keys.extend(empty_ids.iter().map(|id| Entry::Folder(id)));
        let anchor_of = |id: &'a str| -> Option<Entry<'a>> {
            let before = self.pinned_folders.get(id)?.before_id.as_deref()?;
            if keys.contains(&Entry::Tab(before)) {
                return Some(Entry::Tab(before));
            }
            let mut folder = self.pinned_folders.get(before).or_else(|| {
                self.tabs
                    .get(before)
                    .and_then(|t| t.folder_id.as_ref())
                    .and_then(|f| self.pinned_folders.get(f))
            });
            let mut visited_stack: [&str; 12] = [""; 12];
            let mut visited_len = 1usize;
            visited_stack[0] = id;
            let mut visited_heap: Option<HashSet<&str>> = None;
            while let Some(f) = folder {
                let fid = f.id.as_str();
                let fresh = if let Some(heap) = &mut visited_heap {
                    heap.insert(fid)
                } else if visited_stack[..visited_len].contains(&fid) {
                    false
                } else if visited_len < visited_stack.len() {
                    visited_stack[visited_len] = fid;
                    visited_len += 1;
                    true
                } else {
                    let mut heap: HashSet<&str> = visited_stack.into_iter().collect();
                    let inserted = heap.insert(fid);
                    visited_heap = Some(heap);
                    inserted
                };
                if !fresh {
                    break;
                }
                if keys.contains(&Entry::Folder(fid)) {
                    return Some(Entry::Folder(fid));
                }
                folder = f
                    .parent_id
                    .as_ref()
                    .and_then(|p| self.pinned_folders.get(p));
            }
            None
        };
        let mut next_pending: Vec<&'a str> = Vec::with_capacity(pending.len());
        while !pending.is_empty() {
            let mut placed = false;
            next_pending.clear();
            for id in pending.drain(..) {
                let anchor = anchor_of(id);
                // Wait for an empty folder it's anchored to, which isn't placed yet.
                if let Some(Entry::Folder(a)) = anchor
                    && pending_set.contains(a)
                {
                    next_pending.push(id);
                    continue;
                }
                let at = anchor
                    .and_then(|a| entries.iter().position(|e| *e == a))
                    .unwrap_or(entries.len());
                entries.insert(at, Entry::Folder(id));
                pending_set.remove(id);
                placed = true;
            }
            std::mem::swap(&mut pending, &mut next_pending);
            // Broken or cyclic anchors never hide a folder.
            if !placed {
                entries.extend(pending.drain(..).map(Entry::Folder));
            }
        }
    }
}

/// An item of the top tab strip (components/tabStrip/tabStripGroups.ts stripEntries).
#[derive(Clone, Debug, PartialEq)]
pub enum StripEntry {
    /// An Essential, in the strip's pinned dock.
    Pinned(String),
    /// A group's chip, before its first member.
    Group {
        id: String,
        collapsed: bool,
    },
    Split {
        id: String,
        tab_ids: Vec<String>,
        group: Option<String>,
    },
    Tab {
        id: String,
        group: Option<String>,
    },
}

impl Browser {
    /// The strip's items, left to right, for the window's space (or `space_id`'s).
    pub fn strip_entries(&self, window_id: &str, space_id: Option<&str>) -> Vec<StripEntry> {
        let group_of: HashMap<&str, &crate::model::TabGroup> = self
            .groups
            .values()
            .flat_map(|g| g.tab_ids.iter().map(move |id| (id.as_str(), g)))
            .collect();
        let splits = self.split_index();
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for id in self.visible_tab_ids(window_id, space_id) {
            let Some(t) = self.tabs.get(&id) else {
                continue;
            };
            if t.pinned {
                out.push(StripEntry::Pinned(id));
                continue;
            }
            let group = group_of.get(id.as_str()).copied();
            if let Some(g) = group
                && seen.insert(g.id.clone())
            {
                out.push(StripEntry::Group {
                    id: g.id.clone(),
                    collapsed: g.collapsed,
                });
            }
            if let Some(split) = splits.get(id.as_str()).and_then(|s| s.first()) {
                if seen.insert(split.id.clone()) {
                    out.push(StripEntry::Split {
                        id: split.id.clone(),
                        tab_ids: split.tab_ids.clone(),
                        group: group.map(|g| g.id.clone()),
                    });
                }
                continue;
            }
            out.push(StripEntry::Tab {
                id,
                group: group.map(|g| g.id.clone()),
            });
        }
        out
    }
}
