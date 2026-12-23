//! What the sidebar lists (components/sidebar/sidebarEntries.ts): the Essentials, the Pinned section's rows and
//! folders, the pinned groups, and the list. A row is an entry: `t:<tab>`, `s:<split>`, `g:<group>` or `f:<folder>`.

use std::collections::{HashMap, HashSet};

use super::Browser;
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
}

impl Browser {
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
        let splits = self.split_index();
        let mut seen = HashSet::new();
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
                let folder = tab
                    .folder_id
                    .as_ref()
                    .and_then(|f| self.pinned_folders.get(f));
                let root = folder
                    .filter(|f| {
                        tab.folder_id.as_deref() == Some(&f.id) && tab.space_id == f.space_id
                    })
                    .and_then(|f| self.folder_root_ref(&f.id));
                let entry =
                    root.map_or_else(|| self.split_entry(id, &splits), |root| format!("f:{root}"));
                if seen.insert(entry.clone()) {
                    entries.pinned.push(entry);
                }
                continue;
            }
            if tab.live_item.is_some() {
                continue;
            }
            let group = group_of.get(id.as_str()).copied();
            let entry = group.map_or_else(|| self.split_entry(id, &splits), |g| format!("g:{g}"));
            if !seen.insert(entry.clone()) {
                continue;
            }
            match group {
                Some(g) if self.groups[g].pinned => entries.pinned_groups.push(g.to_owned()),
                _ => entries.list.push(entry),
            }
        }
        // Empty folders keep the place they were left at; old ones without one go after the rows.
        let space = space_id
            .map(str::to_owned)
            .or_else(|| self.windows.get(window_id).map(|w| w.space_id.clone()));
        let empty: Vec<String> = self
            .child_folder_ids(None, space.as_deref())
            .into_iter()
            .filter(|id| !seen.contains(&format!("f:{id}")))
            .collect();
        self.insert_empty_folders(&mut entries.pinned, &empty);
        entries
    }

    /// The tabs ⌘1…⌘9 select: the tiles, then each row's tab (a split's shown or most recent pane).
    pub fn numbered_tabs(&self, window_id: &str) -> Vec<String> {
        let entries = self.sidebar_entries(window_id, None);
        let active = self.active_tab_id(window_id, None);
        let mut out = entries.tiles.clone();
        for entry in entries.rows() {
            self.row_tab(&entry, active.as_deref(), &mut out);
        }
        out
    }

    fn row_tab(&self, entry: &str, active: Option<&str>, out: &mut Vec<String>) {
        match Entry::parse(entry) {
            Some(Entry::Group(id)) => {
                for child in self.group_entries(id) {
                    self.row_tab(&child, active, out);
                }
            }
            Some(Entry::Folder(id)) => {
                for child in self.folder_entries(id) {
                    self.row_tab(&child, active, out);
                }
            }
            Some(Entry::Split(id)) => {
                let panes = self
                    .splits
                    .get(id)
                    .map(|v| self.split_row_tabs(v))
                    .unwrap_or_default();
                if let Some(active) = active.filter(|a| panes.iter().any(|p| p == a)) {
                    out.push(active.to_owned());
                    return;
                }
                let last = panes.into_iter().reduce(|a, b| {
                    if self.tabs[&b].last_active_at.0 > self.tabs[&a].last_active_at.0 {
                        b
                    } else {
                        a
                    }
                });
                out.extend(last);
            }
            Some(Entry::Tab(id)) => out.push(id.to_owned()),
            None => {}
        }
    }

    /// A group's rows: its tabs, a split of them as one row.
    pub fn group_entries(&self, group_id: &str) -> Vec<String> {
        let Some(g) = self.groups.get(group_id) else {
            return Vec::new();
        };
        let splits = self.split_index();
        let mut seen = HashSet::new();
        g.tab_ids
            .iter()
            .map(|id| self.split_entry(id, &splits))
            .filter(|e| seen.insert(e.clone()))
            .collect()
    }

    /// A folder's immediate rows and child folders in sidebar order.
    pub fn folder_entries(&self, folder_id: &str) -> Vec<String> {
        let Some(folder) = self.pinned_folders.get(folder_id) else {
            return Vec::new();
        };
        let children = self.child_folder_ids(Some(folder_id), Some(&folder.space_id));
        let splits = self.split_index();
        let mut seen = HashSet::new();
        let mut out = Vec::new();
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
            let entry =
                immediate_child.map_or_else(|| self.split_entry(id, &splits), |c| format!("f:{c}"));
            if seen.insert(entry.clone()) {
                out.push(entry);
            }
        }
        let empty: Vec<String> = children
            .into_iter()
            .filter(|id| !seen.contains(&format!("f:{id}")))
            .collect();
        self.insert_empty_folders(&mut out, &empty);
        out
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

    fn split_entry(&self, tab_id: &str, splits: &HashMap<&str, Vec<&SplitView>>) -> String {
        if !splits.is_empty() {
            for v in splits.get(tab_id).into_iter().flatten() {
                let panes = self.split_row_tabs(v);
                if panes.len() >= 2 && panes.iter().any(|p| p == tab_id) {
                    return format!("s:{}", v.id);
                }
            }
        }
        format!("t:{tab_id}")
    }

    /// Puts each empty folder before the row it was left in front of (its `before_id`), else at the end.
    fn insert_empty_folders(&self, entries: &mut Vec<String>, empty_ids: &[String]) {
        let mut pending: Vec<String> = empty_ids.to_vec();
        let mut keys: HashSet<String> = entries.iter().cloned().collect();
        keys.extend(empty_ids.iter().map(|id| format!("f:{id}")));
        let anchor_of = |id: &str| -> Option<String> {
            let before = self.pinned_folders.get(id)?.before_id.as_deref()?;
            if keys.contains(&format!("t:{before}")) {
                return Some(format!("t:{before}"));
            }
            let mut folder = self.pinned_folders.get(before).or_else(|| {
                self.tabs
                    .get(before)
                    .and_then(|t| t.folder_id.as_ref())
                    .and_then(|f| self.pinned_folders.get(f))
            });
            let mut visited = HashSet::from([id.to_owned()]);
            while let Some(f) = folder.filter(|f| visited.insert(f.id.clone())) {
                if keys.contains(&format!("f:{}", f.id)) {
                    return Some(format!("f:{}", f.id));
                }
                folder = f
                    .parent_id
                    .as_ref()
                    .and_then(|p| self.pinned_folders.get(p));
            }
            None
        };
        while !pending.is_empty() {
            let mut placed = false;
            let mut i = 0;
            while i < pending.len() {
                let id = pending[i].clone();
                let anchor = anchor_of(&id);
                // Wait for an empty folder it's anchored to, which isn't placed yet.
                if anchor
                    .as_ref()
                    .and_then(|a| a.strip_prefix("f:"))
                    .is_some_and(|a| pending.iter().any(|p| p == a))
                {
                    i += 1;
                    continue;
                }
                let at = anchor
                    .and_then(|a| entries.iter().position(|e| *e == a))
                    .unwrap_or(entries.len());
                entries.insert(at, format!("f:{id}"));
                pending.remove(i);
                placed = true;
            }
            // Broken or cyclic anchors never hide a folder.
            if !placed {
                entries.extend(pending.drain(..).map(|id| format!("f:{id}")));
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
