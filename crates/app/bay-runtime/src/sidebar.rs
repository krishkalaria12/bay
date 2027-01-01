//! The sidebar's rows and where things land in it. The store's entries (bay_state::store::SidebarEntries) become rows
//! of known heights, top to bottom: the Essentials' grid, the space's title, the Pinned section (folders open and
//! closed, their rows set in), the line under it, the pinned groups, then New Tab and today's tabs (groups' members set
//! in). A drag over the rows resolves to the store's placement from the rows' measured frames.

use std::collections::{HashMap, HashSet};

use bay_state::Browser;
use bay_state::store::{Entry, FolderLayoutIndex, GroupPlacement, TabPlacement};

/// Which pane a split row's actions address. Follow identity across reorders,
/// skipping pins that already have a row of their own in a mixed split.
pub fn split_target(
    b: &Browser,
    window: &str,
    split: &str,
    cursor: Option<&str>,
    step: isize,
) -> Option<String> {
    let tabs = b.split_row_tabs(b.splits.get(split)?);
    let at = |id: &str| tabs.iter().position(|tab| tab == id);
    let current = cursor
        .and_then(at)
        .or_else(|| b.active_tab_id_ref(window, None).and_then(at))
        .unwrap_or_default();
    let next = current.checked_add_signed(step);
    next.and_then(|i| tabs.get(i))
        .or_else(|| tabs.get(current))
        .cloned()
}

/// Delete addresses one specific pane. An inactive split must stay in the
/// background. The active one passes focus to a sibling before closing.
pub fn close_split_target(b: &mut Browser, window: &str, split: &str, tab: &str) -> Option<String> {
    let panes = b.splits.get(split)?;
    let index = panes.tab_ids.iter().position(|id| id == tab)?;
    let sibling = panes
        .tab_ids
        .get(index + 1)
        .or_else(|| panes.tab_ids.first())?
        .clone();
    if b.active_tab_id_ref(window, None)
        .is_some_and(|active| panes.tab_ids.iter().any(|id| id == active))
    {
        b.close_pane(window, tab);
    } else {
        b.remove_tab_from_split(tab);
        b.close_tab(tab);
    }
    Some(sibling)
}

/// A single tab entry in the strip or a tab menu can also be a pinned pane.
/// Closing its whole pinned row would unload all of its siblings.
pub fn close_tab_target(b: &mut Browser, window: &str, tab: &str) {
    if let Some(split) = b.split_of(tab).map(|split| split.id.clone()) {
        close_split_target(b, window, &split, tab);
    } else {
        b.close_tab(tab);
    }
}

/// A namesake needs its address to distinguish same-site documents.
pub fn tab_site(b: &Browser, tab: &bay_state::model::Tab) -> String {
    let host = bay_core::input::url::host_of(&tab.url);
    if host.is_empty() || crate::site::address::own_page(&tab.url).is_some() || has_namesake(b, tab)
    {
        bay_core::input::suggest::display_url(&tab.url)
    } else {
        host
    }
}

/// Whether another tab of the space has the tab's name, on another page.
fn has_namesake(b: &Browser, tab: &bay_state::model::Tab) -> bool {
    b.tabs.values().any(|other| {
        other.id != tab.id
            && other.custom_title.as_deref().unwrap_or(&other.title)
                == tab.custom_title.as_deref().unwrap_or(&tab.title)
            && other.space_id == tab.space_id
            && other.window_id == tab.window_id
            && other.url != tab.url
    })
}

/// Full identity for pane summaries, including the host even for unique titles.
pub fn pane_name(b: &Browser, tab: &bay_state::model::Tab) -> String {
    let title = crate::library::lists::tab_title(tab);
    let host = tab_site(b, tab);
    if host.is_empty() || title == host {
        title
    } else {
        format!("{title} — {host}")
    }
}

/// The sidebar's metrics (lib/constants.ts layout, sidebar/constants.ts).
pub const ROW_HEIGHT: f64 = 36.;
pub const ROW_GAP: f64 = 2.;
pub const PINNED_HEIGHT: f64 = 41.;
pub const TILE_GAP: f64 = 6.;
pub const MIN_TILE: f64 = 50.;
/// How far a group's or a folder's rows are set in.
pub const FOLDER_INDENT: f64 = 14.;
pub const DIVIDER_HEIGHT: f64 = 13.;
/// The room under the pinned groups and under the live folders, before what comes next.
pub const PINNED_GROUPS_GAP: f64 = 7.;
/// The gap above the first row: under the address field, or the header's band without it.
pub const TOP_GAP_FIELD: f64 = 6.;
pub const TOP_GAP_NO_FIELD: f64 = 54. - 46.;

/// Where a row's icon starts, from the row's edge, and its title, from the icon's box.
pub const LEAD: f32 = 9.;
pub const TITLE_GAP: f32 = 7.;
/// How far a control at a row's end stays from the row's edge. They're all one size with what's drawn in them centered,
/// so they line up.
pub const TRAIL: f32 = 6.;

/// Controls that compact density shrinks together (lib/sidebarDensity.ts).
#[derive(Clone, Copy, Debug)]
pub struct Metrics {
    pub row: f64,
    pub icon: f64,
    pub tile: f64,
    pub address: f64,
}

/// model.ts spaceHeaderHidden also prevents an inaccessible folded section.
pub fn header_hidden(b: &Browser) -> bool {
    b.settings
        .value("hideSingleSpaceHeader")
        .and_then(|v| v.as_bool())
        == Some(true)
        && b.space_order.len() <= 1
}

pub fn metrics(b: &Browser) -> Metrics {
    if b.settings.str("density") == Some("compact") {
        Metrics {
            row: 30.,
            icon: 14.,
            tile: 35.,
            address: 30.,
        }
    } else {
        Metrics {
            row: ROW_HEIGHT,
            icon: 16.,
            tile: PINNED_HEIGHT,
            address: 32.,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Pinned,
    PinnedGroups,
    List,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RowKind {
    /// The Essentials: `columns` tiles a row, each `tile_width` wide.
    Tiles {
        ids: Vec<String>,
        columns: usize,
        tile_width: f64,
    },
    SpaceTitle,
    Tab(String),
    Split {
        id: String,
        tabs: Vec<String>,
    },
    Group {
        id: String,
        collapsed: bool,
    },
    Folder {
        id: String,
        collapsed: bool,
        empty: bool,
    },
    EmptyFolder,
    /// The line under the Pinned section.
    /// The line over today's tabs. `parts`: the space has something pinned above it.
    Divider {
        parts: bool,
    },
    NewTab,
    /// A live folder's block (sidebar/LiveFolderBlock.tsx), after the pinned groups.
    Live(String),
    /// A Finder file or folder pinned in the space, or the line under one (sidebar/LocalFiles.tsx).
    File(crate::local_files::FileRow),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// Stable across renders: `t:<tab>`, `g:<group>`, `f:<folder>`, `s:<split>`, or the fixed rows' names.
    pub key: String,
    pub kind: RowKind,
    pub section: Option<Section>,
    /// The group or folder it's in.
    pub parent: Option<String>,
    /// How far it's set in.
    pub indent: f64,
    pub y: f64,
    pub height: f64,
    /// The tabs it stands for (a group's or folder's members, a split's panes).
    pub tab_ids: Vec<String>,
}

impl Row {
    pub fn mid(&self) -> f64 {
        self.y + self.height / 2.
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SidebarLayout {
    pub rows: Vec<Row>,
    pub height: f64,
}

impl SidebarLayout {
    pub fn row(&self, key: &str) -> Option<&Row> {
        self.rows.iter().find(|r| r.key == key)
    }

    /// Gives the row more room at its foot (the divider's, under Tidy and Clear): what's below it moves down.
    pub fn add_room_under(&mut self, key: &str, room: f64) {
        let Some(at) = self.rows.iter().position(|r| r.key == key) else {
            return;
        };
        self.rows[at].height += room;
        for row in &mut self.rows[at + 1..] {
            row.y += room;
        }
        self.height += room;
    }

    /// A tab's top in the list, including its wrapped row inside the Essentials grid.
    pub fn tab_top(&self, tab_id: &str) -> Option<f64> {
        let row = self.row_of_tab(tab_id)?;
        let offset = match &row.kind {
            RowKind::Tiles { ids, columns, .. } => {
                let index = ids.iter().position(|id| id == tab_id)?;
                let lines = ids.len().div_ceil((*columns).max(1)).max(1) as f64;
                let tile = (row.height - (lines - 1.) * TILE_GAP) / lines;
                (index / (*columns).max(1)) as f64 * (tile + TILE_GAP)
            }
            _ => 0.,
        };
        Some(row.y + offset)
    }

    /// The row holding the tab (its own, or the collapsed group or folder showing it).
    pub fn row_of_tab(&self, tab_id: &str) -> Option<&Row> {
        self.rows.iter().find(|r| match &r.kind {
            RowKind::Tab(id) => id == tab_id,
            RowKind::Split { tabs, .. } => tabs.iter().any(|t| t == tab_id),
            RowKind::Tiles { ids, .. } => ids.iter().any(|t| t == tab_id),
            _ => false,
        })
    }
}

/// How many tiles a row of the grid takes, and how wide each is (PinnedGrid.tsx).
pub fn tile_columns(count: usize, inner_width: f64) -> (usize, f64) {
    let fit = ((inner_width + TILE_GAP) / (MIN_TILE + TILE_GAP)).floor() as usize;
    let columns = fit.clamp(1, count.max(1));
    let width =
        (((inner_width - TILE_GAP * (columns as f64 - 1.)) / columns as f64) * 2.).floor() / 2.;
    (columns, width)
}

struct Builder<'a> {
    b: &'a Browser,
    index: &'a FolderLayoutIndex<'a>,
    unfolded: bool,
    active: Option<String>,
    rows: Vec<Row>,
    y: f64,
}

impl Builder<'_> {
    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        key: String,
        kind: RowKind,
        section: Option<Section>,
        parent: Option<&str>,
        indent: f64,
        height: f64,
        tab_ids: Vec<String>,
    ) {
        self.rows.push(Row {
            key,
            kind,
            section,
            parent: parent.map(str::to_owned),
            indent,
            y: self.y,
            height,
            tab_ids,
        });
        self.y += height + ROW_GAP;
    }

    /// A row of its own: in no section or parent, not set in, standing for no tabs.
    fn fixed(&mut self, key: String, kind: RowKind, height: f64) {
        self.push(key, kind, None, None, 0., height, Vec::new());
    }

    fn new_tab(&mut self) {
        let (kind, list) = (RowKind::NewTab, Some(Section::List));
        self.push(
            "new-tab".into(),
            kind,
            list,
            None,
            0.,
            ROW_HEIGHT,
            Vec::new(),
        );
    }

    fn entry(&mut self, entry: Entry<'_>, section: Section, parent: Option<&str>, indent: f64) {
        let b = self.b;
        match entry {
            Entry::Tab(id) if b.tabs.contains_key(id) => {
                self.push(
                    entry.to_key(),
                    RowKind::Tab(id.to_owned()),
                    Some(section),
                    parent,
                    indent,
                    ROW_HEIGHT,
                    vec![id.to_owned()],
                );
            }
            Entry::Split(id) => {
                let Some(split) = b.splits.get(id) else {
                    return;
                };
                let tabs = b.split_row_tabs(split);
                self.push(
                    entry.to_key(),
                    RowKind::Split {
                        id: id.to_owned(),
                        tabs: tabs.clone(),
                    },
                    Some(section),
                    parent,
                    indent,
                    ROW_HEIGHT,
                    tabs,
                );
            }
            Entry::Group(id) => {
                let Some(g) = b.groups.get(id) else {
                    return;
                };
                let collapsed = g.collapsed;
                self.push(
                    entry.to_key(),
                    RowKind::Group {
                        id: id.to_owned(),
                        collapsed,
                    },
                    Some(section),
                    parent,
                    indent,
                    ROW_HEIGHT,
                    g.tab_ids.clone(),
                );
                for child in self.index.group_entries(id) {
                    if self.unfolded || !collapsed || self.holds_active(child) {
                        self.entry(child, section, Some(id), indent + FOLDER_INDENT);
                    }
                }
            }
            Entry::Folder(id) => {
                let Some(f) = b.pinned_folders.get(id) else {
                    return;
                };
                let collapsed = f.collapsed;
                let indexed = self.index.is_indexed_folder(id);
                let (empty, tabs) = if indexed {
                    (
                        self.index.folder_is_empty(id),
                        self.index
                            .folder_tab_ids(id)
                            .iter()
                            .map(|t| (*t).to_owned())
                            .collect::<Vec<_>>(),
                    )
                } else {
                    (b.folder_is_empty(id), b.folder_tab_ids(id, true))
                };
                let active_in_closed = (!self.unfolded && collapsed)
                    .then_some(self.active.as_deref())
                    .flatten()
                    .filter(|a| tabs.iter().any(|t| t == a))
                    .map(str::to_owned);
                self.push(
                    entry.to_key(),
                    RowKind::Folder {
                        id: id.to_owned(),
                        collapsed,
                        empty,
                    },
                    Some(section),
                    parent,
                    indent,
                    ROW_HEIGHT,
                    tabs,
                );
                if self.unfolded || !collapsed {
                    if empty {
                        self.push(
                            format!("empty:{id}"),
                            RowKind::EmptyFolder,
                            Some(section),
                            Some(id),
                            indent + FOLDER_INDENT,
                            ROW_HEIGHT,
                            Vec::new(),
                        );
                    } else if indexed {
                        for &child in self.index.folder_entries(id) {
                            self.entry(child, section, Some(id), indent + FOLDER_INDENT);
                        }
                    } else {
                        for child in b.folder_entries(id) {
                            if let Some(parsed) = Entry::parse(&child) {
                                self.entry(parsed, section, Some(id), indent + FOLDER_INDENT);
                            }
                        }
                    }
                } else if let Some(active) = active_in_closed {
                    // A closed folder keeps the window's shown tab out, as a group does.
                    self.entry(
                        Entry::Tab(&active),
                        section,
                        Some(id),
                        indent + FOLDER_INDENT,
                    );
                }
            }
            _ => {}
        }
    }

    /// Whether the entry is (or holds) the window's shown tab.
    fn holds_active(&self, entry: Entry<'_>) -> bool {
        let Some(active) = &self.active else {
            return false;
        };
        match entry {
            Entry::Tab(id) => id == active,
            Entry::Split(id) => self
                .b
                .splits
                .get(id)
                .is_some_and(|s| s.tab_ids.contains(active)),
            _ => false,
        }
    }
}

/// The window's sidebar rows for its space (or `space_id`'s), `inner_width` wide (the sidebar less its insets).
pub fn sidebar_layout(
    b: &Browser,
    window_id: &str,
    space_id: Option<&str>,
    inner_width: f64,
    field_shown: bool,
) -> SidebarLayout {
    sidebar_layout_files(
        b,
        window_id,
        space_id,
        inner_width,
        field_shown,
        &[],
        &[],
        false,
    )
}

/// The rows with the space's live folders' blocks (`live`: each folder's id and its block's height) after the pinned
/// groups (Sidebar.tsx LiveFolders), and its Finder files (`files`: local_files::FileTree's) at the end of its Pinned
/// section, over the line. `unfolded`: the natural heights inside Fold, including members hidden at rest.
#[allow(clippy::too_many_arguments)]
pub fn sidebar_layout_files(
    b: &Browser,
    window_id: &str,
    space_id: Option<&str>,
    inner_width: f64,
    field_shown: bool,
    live: &[(String, f64)],
    files: &[crate::local_files::FileRow],
    unfolded: bool,
) -> SidebarLayout {
    let Some(w) = b.windows.get(window_id) else {
        return SidebarLayout::default();
    };
    let space = space_id.unwrap_or(&w.space_id).to_owned();
    let (entries, index) = b.sidebar_layout_index(window_id, space_id);
    let active = w.active_tab_ids.get(&space).cloned();
    let top_gap = if field_shown {
        TOP_GAP_FIELD
    } else {
        TOP_GAP_NO_FIELD
    };
    let mut s = Builder {
        b,
        index: &index,
        unfolded,
        active,
        rows: Vec::new(),
        y: 0.,
    };
    if entries.tiles.is_empty() {
        s.y = top_gap;
    } else {
        let (columns, tile_width) = tile_columns(entries.tiles.len(), inner_width);
        let lines = entries.tiles.len().div_ceil(columns) as f64;
        s.y = top_gap;
        let height = lines * PINNED_HEIGHT + (lines - 1.) * TILE_GAP;
        s.push(
            "tiles".into(),
            RowKind::Tiles {
                ids: entries.tiles.clone(),
                columns,
                tile_width,
            },
            None,
            None,
            0.,
            height,
            entries.tiles.clone(),
        );
        s.y += TILE_GAP - ROW_GAP;
    }
    let space_folded = !header_hidden(b)
        && b.spaces
            .get(&space)
            .and_then(|sp| sp.folded)
            .unwrap_or(false);
    let folded = !unfolded && space_folded;
    let titled = b.spaces.contains_key(&space) && !header_hidden(b);
    if titled {
        s.fixed("space-title".into(), RowKind::SpaceTitle, ROW_HEIGHT);
        s.y -= ROW_GAP;
    }
    // The pinned section folds away with the title (Sidebar.tsx FoldAway), and the gap over its first row with it.
    if !folded {
        s.y += ROW_GAP;
        for entry in &entries.pinned {
            if let Some(parsed) = Entry::parse(entry) {
                s.entry(parsed, Section::Pinned, None, 0.);
            }
        }
        for (i, file) in files.iter().enumerate() {
            s.fixed(file.key.clone(), RowKind::File(file.clone()), file.height());
            // A pin's own rows touch; the list's gap is between pins.
            if files
                .get(i + 1)
                .is_some_and(|next| next.pin_id == file.pin_id)
            {
                s.y -= ROW_GAP;
            }
        }
    }
    let parts = !(entries.pinned.is_empty() && files.is_empty());
    let pinned_shown = !folded && parts;
    // The line's own padding is all there is between it and the rows above and below it.
    if pinned_shown {
        s.y -= ROW_GAP;
    }
    let listed = !entries.list.is_empty() || (!folded && !entries.pinned_groups.is_empty());
    if pinned_shown || listed {
        let line = RowKind::Divider { parts };
        s.fixed("divider".into(), line, DIVIDER_HEIGHT);
        s.y -= ROW_GAP;
    }
    if !folded && !entries.pinned_groups.is_empty() {
        for group in &entries.pinned_groups {
            s.entry(Entry::Group(group), Section::PinnedGroups, None, 0.);
        }
        s.y += PINNED_GROUPS_GAP - ROW_GAP;
    }
    if !live.is_empty() {
        for (id, height) in live {
            s.fixed(format!("l:{id}"), RowKind::Live(id.clone()), *height);
        }
        s.y += PINNED_GROUPS_GAP - ROW_GAP;
    }
    let single_tab = entries.list.len() == 1 && entries.list[0].starts_with("t:");
    let at_top = single_tab || b.settings.new_tabs_at_top();
    if at_top {
        s.new_tab();
    }
    for entry in &entries.list {
        if let Some(parsed) = Entry::parse(entry) {
            s.entry(parsed, Section::List, None, 0.);
        }
    }
    if !at_top {
        s.new_tab();
    }
    let mut layout = SidebarLayout {
        rows: s.rows,
        height: s.y,
    };
    if b.settings.str("density") == Some("compact") {
        let mut removed = 0.;
        for row in &mut layout.rows {
            row.y -= removed;
            let shrink = match &row.kind {
                RowKind::Tiles { ids, columns, .. } => ids.len().div_ceil(*columns) as f64 * 6.,
                RowKind::Divider { .. } | RowKind::Live(_) => 0.,
                _ if row.height == ROW_HEIGHT => 6.,
                _ => 0.,
            };
            row.height -= shrink;
            removed += shrink;
        }
        layout.height -= removed;
    }
    layout
}

/// A single live folder's settled block layout for a window/space, scanning the space's tabs without cloning them.
pub fn live_block_layout(
    b: &Browser,
    state: &bay_live::LiveState,
    window_id: &str,
    space_id: Option<&str>,
    folder_id: &str,
    completed_open: bool,
    now_ms: i64,
) -> bay_live::rows::BlockLayout {
    let Some(w) = b.windows.get(window_id) else {
        return bay_live::rows::BlockLayout::default();
    };
    let space = space_id.unwrap_or(&w.space_id);
    let active = b.active_tab_id_ref(window_id, Some(space));
    let mut folder_tabs: Vec<(&str, &str)> = Vec::new();
    for (id, tab) in b.view_tab_records(window_id, Some(space)) {
        if let Some(live) = tab.live_item.as_ref()
            && live.folder_id == folder_id
        {
            folder_tabs.push((id, live.item_id.as_str()));
        }
    }
    let strays: Vec<String> = if folder_tabs.is_empty() {
        Vec::new()
    } else {
        let items: HashSet<&str> = state
            .items_of(folder_id)
            .iter()
            .map(|i| i.id.as_str())
            .collect();
        folder_tabs
            .into_iter()
            .filter(|(_, item_id)| !items.contains(*item_id))
            .map(|(tab_id, _)| tab_id.to_owned())
            .collect()
    };
    let active_live = active
        .and_then(|id| b.tabs.get(id))
        .and_then(|t| t.live_item.as_ref())
        .filter(|l| l.folder_id == folder_id);
    let active_stray = active.filter(|id| strays.iter().any(|s| s == id));
    bay_live::rows::block_layout(
        state,
        folder_id,
        &bay_live::rows::BlockView {
            strays: &strays,
            active_item: active_live.map(|l| l.item_id.as_str()),
            active_stray,
            completed_open,
            now: now_ms,
        },
    )
}

/// Settled block layouts for all live folders in a window's space (none in a private window),
/// bucketing live-item tabs by `folder_id` in a single O(N) pass over the space's tabs.
pub fn live_sidebar_block_layouts(
    b: &Browser,
    state: &bay_live::LiveState,
    window_id: &str,
    space_id: Option<&str>,
    completed_open: &HashSet<String>,
    now_ms: i64,
) -> Vec<(String, bay_live::rows::BlockLayout)> {
    let Some(w) = b.windows.get(window_id).filter(|w| !w.incognito) else {
        return Vec::new();
    };
    let space = space_id.unwrap_or(&w.space_id);
    let folders = state.space_folders(space);
    if folders.is_empty() {
        return Vec::new();
    }
    let active = b.active_tab_id_ref(window_id, Some(space));
    let active_live = active
        .and_then(|id| b.tabs.get(id))
        .and_then(|t| t.live_item.as_ref());
    let mut live_tabs_by_folder: HashMap<&str, Vec<(&str, &str)>> = HashMap::new();
    for (id, tab) in b.view_tab_records(window_id, Some(space)) {
        if let Some(live) = tab.live_item.as_ref() {
            live_tabs_by_folder
                .entry(live.folder_id.as_str())
                .or_default()
                .push((id, live.item_id.as_str()));
        }
    }
    folders
        .into_iter()
        .map(|folder| {
            let folder_id = folder.id.as_str();
            let strays: Vec<String> = match live_tabs_by_folder.get(folder_id) {
                Some(tabs) => {
                    let items: HashSet<&str> = state
                        .items_of(folder_id)
                        .iter()
                        .map(|i| i.id.as_str())
                        .collect();
                    tabs.iter()
                        .filter(|(_, item_id)| !items.contains(*item_id))
                        .map(|(tab_id, _)| (*tab_id).to_owned())
                        .collect()
                }
                None => Vec::new(),
            };
            let folder_active_live = active_live.filter(|l| l.folder_id == folder_id);
            let active_stray = active.filter(|id| strays.iter().any(|s| s == id));
            let layout = bay_live::rows::block_layout(
                state,
                folder_id,
                &bay_live::rows::BlockView {
                    strays: &strays,
                    active_item: folder_active_live.map(|l| l.item_id.as_str()),
                    active_stray,
                    completed_open: completed_open.contains(folder_id),
                    now: now_ms,
                },
            );
            (folder.id.clone(), layout)
        })
        .collect()
}

/// What a tab's row, tile or top tab shows with a picture, for a screen reader.
#[derive(Default)]
pub struct TabMarks<'a> {
    pub unread: Option<&'a crate::unread::Unread>,
    pub muted: bool,
    pub playing: bool,
    pub loading: bool,
    pub asleep: bool,
}

impl TabMarks<'_> {
    /// The tab's name, its address where another has the same name, then the marks.
    pub fn spoken(&self, name: String, address: Option<String>) -> String {
        let unread = self.unread.map(|unread| match unread {
            crate::unread::Unread::Count(count) => {
                format!("{} unread", crate::unread::unread_label(*count))
            }
            crate::unread::Unread::Dot => "unread".to_owned(),
        });
        let sound = if self.muted {
            Some("muted")
        } else {
            self.playing.then_some("playing audio")
        };
        let marks = [
            sound,
            self.loading.then_some("loading"),
            self.asleep.then_some("asleep"),
        ];
        std::iter::once(name)
            .chain(address)
            .chain(unread)
            .chain(marks.into_iter().flatten().map(str::to_owned))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

// MARK: Dragging

/// What's being dragged.
#[derive(Clone, Debug, PartialEq)]
pub enum DragSource {
    /// Tab rows, tiles or a split's row; `tile`: from the Essentials.
    Tabs {
        ids: Vec<String>,
        tile: bool,
        split: bool,
    },
    Group(String),
    Folder(String),
}

impl DragSource {
    pub fn tab_ids(&self, b: &Browser) -> Vec<String> {
        match self {
            DragSource::Tabs { ids, .. } => ids.clone(),
            DragSource::Group(id) => b
                .groups
                .get(id)
                .map(|g| g.tab_ids.clone())
                .unwrap_or_default(),
            DragSource::Folder(id) => b.folder_tab_ids(id, true),
        }
    }

    fn key(&self) -> String {
        match self {
            DragSource::Tabs {
                ids, split: false, ..
            } if ids.len() == 1 => format!("t:{}", ids[0]),
            DragSource::Tabs { .. } => String::new(),
            DragSource::Group(id) => format!("g:{id}"),
            DragSource::Folder(id) => format!("f:{id}"),
        }
    }
}

/// Where a drop goes, in the store's terms (dnd.tsx Drop).
#[derive(Clone, Debug, PartialEq)]
pub enum Drop {
    None,
    Tabs(TabPlacement),
    Group(GroupPlacement),
    Folder {
        id: String,
        parent: Option<String>,
        before: Option<String>,
    },
    /// Onto a tab held a moment: the two become a group.
    Merge(String),
}

/// A drop and where the list opens for it.
#[derive(Clone, Debug, PartialEq)]
pub struct DropTarget {
    pub drop: Drop,
    /// The row the gap opens before (`tail:<section>` or `tail:tiles` at the end).
    pub gap_before: Option<String>,
    /// The group or folder it drops into (its header lights up).
    pub into: Option<String>,
}

impl DropTarget {
    fn none() -> Self {
        Self {
            drop: Drop::None,
            gap_before: None,
            into: None,
        }
    }
}

/// Where a drag at (`x`, `y`), in the list's own coordinates, lands. `tiles_x`: the grid's left edge; `resting`: the
/// pointer has held still on the row under it (a tab dropped onto another groups the two).
pub fn drop_at(
    layout: &SidebarLayout,
    b: &Browser,
    source: &DragSource,
    x: f64,
    y: f64,
    inner_width: f64,
    resting: bool,
) -> DropTarget {
    let dragged = source.tab_ids(b);
    let source_key = source.key();
    let first_tab = |row: Option<&Row>| {
        row.and_then(|r| r.tab_ids.iter().find(|id| !dragged.contains(id)).cloned())
    };
    let inside_source = |row: &Row| -> bool {
        let DragSource::Folder(id) = source else {
            return false;
        };
        let mut at = row.parent.clone();
        while let Some(parent) = at {
            if parent == *id {
                return true;
            }
            at = b
                .pinned_folders
                .get(&parent)
                .and_then(|f| f.parent_id.clone());
        }
        false
    };
    let live: Vec<&Row> = layout
        .rows
        .iter()
        .filter(|r| r.key != source_key && !inside_source(r))
        .collect();
    let members = |parent: &str| -> Vec<&Row> {
        live.iter()
            .copied()
            .filter(|m| m.parent.as_deref() == Some(parent))
            .collect()
    };
    // A folder drop goes before a folder, or a block's first tab.
    let folder_before = |before: Option<&Row>| {
        before.and_then(|r| match &r.kind {
            RowKind::Folder { id, .. } => Some(id.clone()),
            _ => first_tab(Some(r)),
        })
    };
    let tabs_drag = matches!(source, DragSource::Tabs { split: false, .. });
    let rows_drag = matches!(source, DragSource::Tabs { .. });
    if x < -40. || x > inner_width + 40. {
        return DropTarget::none();
    }

    // Over the Essentials: among the tiles.
    if let Some(tiles) = layout
        .rows
        .iter()
        .find(|r| matches!(r.kind, RowKind::Tiles { .. }))
        && tabs_drag
        && y >= tiles.y - 6.
        && y <= tiles.y + tiles.height + 6.
        && let RowKind::Tiles {
            ids,
            columns,
            tile_width,
        } = &tiles.kind
    {
        let cells: Vec<&String> = ids.iter().filter(|id| !dragged.contains(id)).collect();
        let line = ((y - tiles.y) / (metrics(b).tile + TILE_GAP))
            .floor()
            .max(0.) as usize;
        let column = ((x / (tile_width + TILE_GAP)).round() as usize).min(*columns);
        let at = (line * columns + column).min(cells.len());
        let before = cells.get(at).map(|id| (*id).clone());
        return DropTarget {
            gap_before: Some(
                before
                    .as_ref()
                    .map_or_else(|| "tail:tiles".to_owned(), |id| format!("t:{id}")),
            ),
            drop: Drop::Tabs(TabPlacement {
                pinned: true,
                before_id: before,
                ..Default::default()
            }),
            into: None,
        };
    }

    // Above the middle of the line under the Pinned section, a tab is pinned there.
    let divider = layout.row("divider");
    let pinning = rows_drag && divider.is_some_and(|d| y < d.mid());
    let folder_drag = matches!(source, DragSource::Folder(_));

    // Onto a folder's header (its middle third), or among its open rows; the deepest first.
    let folder = (rows_drag || folder_drag)
        .then(|| {
            let mut folders: Vec<&&Row> = live
                .iter()
                .filter(|r| matches!(r.kind, RowKind::Folder { .. }))
                .filter(|r| match (source, &r.kind) {
                    (DragSource::Folder(moving), RowKind::Folder { id, .. }) => {
                        b.can_move_folder(moving, Some(id))
                    }
                    _ => true,
                })
                .collect();
            folders.sort_by(|a, b2| b2.indent.total_cmp(&a.indent));
            folders.into_iter().find(|f| {
                let on_header = y >= f.y && y <= f.y + f.height;
                if on_header {
                    return (y - f.mid()).abs() < f.height / 3.;
                }
                let RowKind::Folder {
                    id,
                    collapsed: false,
                    ..
                } = &f.kind
                else {
                    return false;
                };
                members(id)
                    .last()
                    .is_some_and(|last| y > f.y && y <= last.y + last.height)
            })
        })
        .flatten();

    // Onto a group: a collapsed one's header (its middle third), or among an open one's members.
    let group = tabs_drag
        .then(|| {
            live.iter().find(|g| {
                let RowKind::Group { id, collapsed } = &g.kind else {
                    return false;
                };
                if *collapsed {
                    return y >= g.y && y <= g.y + g.height && (y - g.mid()).abs() < g.height / 3.;
                }
                members(id)
                    .last()
                    .is_some_and(|last| y > g.y + g.height * 0.75 && y <= last.y + last.height)
            })
        })
        .flatten();

    if let Some(f) = folder {
        let RowKind::Folder { id: folder_id, .. } = &f.kind else {
            unreachable!()
        };
        if y <= f.y + f.height {
            let drop = match source {
                DragSource::Folder(id) => Drop::Folder {
                    id: id.clone(),
                    parent: Some(folder_id.clone()),
                    before: None,
                },
                _ => Drop::Tabs(TabPlacement {
                    row: Some(true),
                    folder_id: Some(folder_id.clone()),
                    ..Default::default()
                }),
            };
            return DropTarget {
                drop,
                gap_before: None,
                into: Some(folder_id.clone()),
            };
        }
        let before = members(folder_id).into_iter().find(|m| m.mid() > y);
        let drop = match source {
            DragSource::Folder(id) => Drop::Folder {
                id: id.clone(),
                parent: Some(folder_id.clone()),
                before: folder_before(before),
            },
            _ => Drop::Tabs(TabPlacement {
                row: Some(true),
                folder_id: Some(folder_id.clone()),
                before_id: first_tab(before),
                ..Default::default()
            }),
        };
        return DropTarget {
            drop,
            gap_before: Some(
                before.map_or_else(|| format!("tail:folder:{folder_id}"), |r| r.key.clone()),
            ),
            into: None,
        };
    }
    if let Some(g) = group {
        let RowKind::Group {
            id: group_id,
            collapsed,
        } = &g.kind
        else {
            unreachable!()
        };
        if *collapsed {
            return DropTarget {
                drop: Drop::Tabs(TabPlacement {
                    group_id: Some(group_id.clone()),
                    ..Default::default()
                }),
                gap_before: None,
                into: Some(group_id.clone()),
            };
        }
        let before = members(group_id).into_iter().find(|m| m.mid() > y);
        return DropTarget {
            drop: Drop::Tabs(TabPlacement {
                group_id: Some(group_id.clone()),
                before_id: first_tab(before),
                ..Default::default()
            }),
            gap_before: Some(
                before.map_or_else(|| format!("tail:group:{group_id}"), |r| r.key.clone()),
            ),
            into: None,
        };
    }

    // Among the section's top-level blocks: a folder stays in Pinned, a group goes among the pinned groups or the list.
    let list_top = layout
        .rows
        .iter()
        .find(|r| r.section == Some(Section::List))
        .map(|r| r.y);
    let pinned_group =
        matches!(source, DragSource::Group(_)) && list_top.is_some_and(|top| y < top);
    let section = if folder_drag || pinning {
        Section::Pinned
    } else if pinned_group {
        Section::PinnedGroups
    } else {
        Section::List
    };
    let blocks: Vec<&&Row> = live
        .iter()
        .filter(|r| {
            r.section == Some(section) && r.parent.is_none() && !matches!(r.kind, RowKind::NewTab)
        })
        .collect();
    let before = blocks
        .iter()
        .find(|r| {
            r.mid() > y
                && (first_tab(Some(r)).is_some()
                    || matches!(r.kind, RowKind::Folder { .. }) && r.tab_ids.is_empty())
        })
        .map(|r| **r);
    let tail = format!(
        "tail:{}",
        match section {
            Section::Pinned => "pinned",
            Section::PinnedGroups => "pinnedGroups",
            Section::List => "list",
        }
    );
    // Held on a tab of the list: the two make a group.
    if section == Section::List
        && tabs_drag
        && resting
        && let Some(onto) = blocks.iter().find(|r| {
            matches!(r.kind, RowKind::Tab(_))
                && y >= r.y
                && y <= r.y + r.height
                && (y - r.mid()).abs() < r.height / 4.
        })
        && let RowKind::Tab(id) = &onto.kind
    {
        return DropTarget {
            drop: Drop::Merge(id.clone()),
            gap_before: None,
            into: Some(onto.key.clone()),
        };
    }
    let drop = match source {
        DragSource::Group(_) => Drop::Group(GroupPlacement {
            pinned: pinned_group,
            before_id: first_tab(before),
        }),
        DragSource::Folder(id) => Drop::Folder {
            id: id.clone(),
            parent: None,
            before: folder_before(before),
        },
        DragSource::Tabs { .. } => Drop::Tabs(TabPlacement {
            row: Some(section == Section::Pinned),
            before_id: first_tab(before),
            ..Default::default()
        }),
    };
    DropTarget {
        drop,
        gap_before: Some(before.map_or(tail, |r| r.key.clone())),
        into: None,
    }
}

/// Makes the drop in the store, recorded for the window's Undo (dnd.tsx end).
pub fn apply_drop(b: &mut Browser, window_id: &str, source: &DragSource, drop: &Drop) {
    let ids = source.tab_ids(b);
    let window = Some(window_id);
    match (drop, source) {
        (Drop::Tabs(placement), _) => b.record_sidebar_edit(window, |b| {
            if !placement.pinned {
                b.bring_favorites(window_id, &ids);
            }
            b.place_tabs(&ids, placement.clone())
        }),
        (Drop::Group(placement), DragSource::Group(id)) => {
            b.record_sidebar_edit(window, |b| b.move_group(id, placement.clone()))
        }
        (Drop::Folder { id, parent, before }, _) => b.record_sidebar_edit(window, |b| {
            b.move_pinned_folder(id, before.as_deref(), Some(parent.as_deref()));
        }),
        (Drop::Merge(onto), _) => b.record_sidebar_edit(window, |b| {
            let mut all = vec![onto.clone()];
            all.extend(ids.iter().filter(|id| *id != onto).cloned());
            b.group_tabs(&all, false, None, true);
        }),
        _ => {}
    }
}
