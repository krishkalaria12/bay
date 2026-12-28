//! What each of the Library's sections lists (LibraryPage.tsx, LibrarySpaces.tsx), its grid's size, where the Library
//! opens (actions.ts libraryFitsSidebar) and how wide its sidebar is (sidebarState.ts libraryWidth).

use bay_state::Browser;
use bay_state::model::{Download, Tab, TabSnapshot, internal_page_of};
use bay_state::store::is_incognito_space;

use super::doc::{Easel, LibraryData, LibraryMedia};
use crate::history_page::{host_label, matches_query, site_beside};
use crate::site::address::own_page;

/// The Library button combines active transfers by byte count, including paused ones.
pub struct DownloadProgress {
    pub count: usize,
    pub fraction: f64,
    pub all_paused: bool,
}

pub fn download_progress<'a>(
    downloads: impl IntoIterator<Item = &'a Download>,
) -> DownloadProgress {
    let mut count = 0;
    let mut total = 0.;
    let mut received = 0.;
    let mut all_paused = true;
    for d in downloads.into_iter().filter(|d| d.state == "downloading") {
        count += 1;
        total += d.total.map_or(0., |n| n.0.max(0.));
        received += d.received.map_or(0., |n| n.0.max(0.));
        all_paused &= d.paused == Some(true);
    }
    let fraction = if total > 0. {
        (received / total).min(1.)
    } else {
        0.2
    };
    DownloadProgress {
        count,
        fraction,
        all_paused,
    }
}

/// The Library's sections, shared by its page and its sidebar (sections.ts).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    Media,
    Downloads,
    Easels,
    Spaces,
    Boosts,
    Archive,
}

pub const SECTIONS: [Section; 6] = [
    Section::Media,
    Section::Downloads,
    Section::Easels,
    Section::Spaces,
    Section::Boosts,
    Section::Archive,
];

impl Section {
    pub fn id(self) -> &'static str {
        match self {
            Self::Media => "media",
            Self::Downloads => "downloads",
            Self::Easels => "easels",
            Self::Spaces => "spaces",
            Self::Boosts => "boosts",
            Self::Archive => "archive",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Media => "Media",
            Self::Downloads => "Downloads",
            Self::Easels => "Easels",
            Self::Spaces => "Spaces",
            Self::Boosts => "Boosts",
            Self::Archive => "Archived Tabs",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Media => "photo.on.rectangle",
            Self::Downloads => "arrow.down.circle",
            Self::Easels => "rectangle.on.rectangle",
            Self::Spaces => "square.stack",
            Self::Boosts => "paintbrush.pointed",
            Self::Archive => "archivebox",
        }
    }
}

/// The section a name asks for (sectionOf): Media for any other.
pub fn section_of(value: &str) -> Section {
    if value == "archived-tabs" || value == "archived" {
        return Section::Archive;
    }
    SECTIONS
        .into_iter()
        .find(|s| s.id() == value)
        .unwrap_or(Section::Media)
}

/// The Library in the sidebar takes its place, wider, for its rail and list (sidebarState.ts).
pub const LIBRARY_SIDEBAR_WIDTH: f64 = 400.;
pub const LIBRARY_RAIL: f64 = 80.;
pub const SPACE_COLUMN: f64 = 236.;
pub const SPACE_COLUMN_GAP: f64 = 12.;
pub const SPACES_PAD: f64 = 12.;
pub const NEW_SPACE_ROOM: f64 = 52.;
const MIN_PAGE: f64 = 220.;

/// The Library sidebar's width: 400, or for Spaces wide enough for a column each while the page keeps 220.
pub fn library_width(section: Section, space_count: usize, window_width: f64) -> f64 {
    if section != Section::Spaces {
        return LIBRARY_SIDEBAR_WIDTH;
    }
    let n = space_count as f64;
    let columns = n * SPACE_COLUMN + (n - 1.).max(0.) * SPACE_COLUMN_GAP;
    let wanted = LIBRARY_RAIL + SPACES_PAD + columns + NEW_SPACE_ROOM;
    LIBRARY_SIDEBAR_WIDTH.max(wanted.min(window_width - MIN_PAGE))
}

/// Whether the Library opens in the window's sidebar (Settings › General › Open Library in): its tabs are in a
/// sidebar that's open and the setting isn't "A Page".
pub fn fits_sidebar(b: &Browser, window_id: &str) -> bool {
    let Some(w) = b.windows.get(window_id) else {
        return false;
    };
    b.settings.str("libraryIn") != Some("page")
        && w.sidebar_open
        && w.tab_layout
            .as_deref()
            .or(b.settings.str("tabLayout"))
            .unwrap_or("sidebar")
            == "sidebar"
}

/// A window the Library can show in: not a private one (libraryWindow).
pub fn public_window(b: &Browser, window_id: &str) -> bool {
    b.windows
        .get(window_id)
        .is_some_and(|w| !w.incognito && !is_incognito_space(&w.space_id))
}

/// A grid's columns and card size (gridSize): the page's cards at least 204 wide and 174 tall, the sidebar's 116
/// wide and three quarters as tall.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub columns: usize,
    pub card_width: f64,
    pub card_height: f64,
    /// The list's padding (horizontal, top, bottom) and each cell's (horizontal, bottom).
    pub content: (f64, f64, f64),
    pub cell: (f64, f64),
}

pub fn grid_size(width: f64, compact: bool) -> Grid {
    let (edge, gap, min, height, content, cell) = if compact {
        (10., 8., 116., 0., (6., 10., 16.), (4., 12.))
    } else {
        (24., 16., 204., 174., (16., 24., 20.), (8., 20.))
    };
    let columns = (((width - 2. * edge + gap) / (min + gap)).floor() as usize).max(1);
    let card_width = ((width - 2. * edge - (columns as f64 - 1.) * gap) / columns as f64).max(1.);
    Grid {
        columns,
        card_width,
        card_height: if height > 0. {
            height
        } else {
            (card_width * 0.75).round()
        },
        content,
        cell,
    }
}

/// The media that match, newest first, none from a private window (MediaSection).
pub fn media_shown<'a>(data: &'a LibraryData, query: &str) -> Vec<&'a LibraryMedia> {
    let mut shown: Vec<&LibraryMedia> = data
        .media
        .values()
        .filter(|m| {
            m.source
                .as_ref()
                .and_then(|s| s.profile_id.as_deref())
                .is_none_or(|p| !is_incognito_space(p))
        })
        .filter(|m| {
            let (title, url) = m
                .source
                .as_ref()
                .map_or(("", ""), |s| (s.title.as_str(), s.url.as_str()));
            matches_query(query, &[&m.name, title, url])
        })
        .collect();
    shown.sort_by(|a, b| b.created_at.0.total_cmp(&a.created_at.0));
    shown
}

/// The Easels that match, last edited first (EaselsSection).
pub fn easels_shown<'a>(data: &'a LibraryData, query: &str) -> Vec<&'a Easel> {
    let mut shown: Vec<&Easel> = data
        .easels
        .values()
        .filter(|e| !is_incognito_space(&e.space_id) && matches_query(query, &[&e.title]))
        .collect();
    shown.sort_by(|a, b| b.updated_at.0.total_cmp(&a.updated_at.0));
    shown
}

/// The line under a media card: its site, its size, or why it can't show (MediaCard).
pub fn media_detail(m: &LibraryMedia, available: bool) -> String {
    if !available {
        return "The file may have been moved or deleted.".into();
    }
    match &m.source {
        Some(s) => host_label(&s.url),
        None => format!("{} × {}", m.width.0, m.height.0),
    }
}

/// An item of an Easel's preview, placed in the card (EaselCard): left, top, width, height and the text size.
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewItem {
    pub index: usize,
    pub frame: [f64; 4],
    pub font_size: f64,
}

/// The images, notes and links an Easel's card shows, scaled to fit with a 12 point margin.
pub fn easel_preview(easel: &Easel, width: f64, height: f64) -> Vec<PreviewItem> {
    let items = &easel.items;
    let left = items.iter().map(|i| i.x.0).fold(0., f64::min);
    let top = items.iter().map(|i| i.y.0).fold(0., f64::min);
    let wide = items
        .iter()
        .map(|i| i.x.0 + i.width.0 - left)
        .fold(320., f64::max);
    let tall = items
        .iter()
        .map(|i| i.y.0 + i.height.0 - top)
        .fold(200., f64::max);
    let scale = ((width - 24.) / wide).min((height - 24.) / tall);
    items
        .iter()
        .enumerate()
        .filter(|(_, i)| matches!(i.kind.as_str(), "image" | "text" | "link"))
        .map(|(index, i)| PreviewItem {
            index,
            frame: [
                12. + (i.x.0 - left) * scale,
                12. + (i.y.0 - top) * scale,
                i.width.0 * scale,
                i.height.0 * scale,
            ],
            font_size: (i.font_size.map_or(18., |f| f.0) * scale).max(6.),
        })
        .collect()
}

/// The spaces the Library lists: every one but a private window's (spaces.ts publicSpaceIds).
pub fn public_space_ids(b: &Browser) -> Vec<String> {
    b.space_order
        .iter()
        .filter(|id| {
            b.spaces.get(*id).is_some_and(|s| {
                !is_incognito_space(&s.id)
                    && !is_incognito_space(s.profile_id.as_deref().unwrap_or_default())
            })
        })
        .cloned()
        .collect()
}

/// A tab's name in its row (sidebar/actions.ts tabTitle). One of the app's own pages goes by its name; an Easel has a
/// title of its own.
pub fn tab_title(t: &Tab) -> String {
    let own = own_page(&t.url).map(|page| page.name);
    let titled = internal_page_of(&t.url) == Some("easel");
    let names = if titled {
        [Some(t.title.as_str()), own]
    } else {
        [own, Some(t.title.as_str())]
    };
    std::iter::once(t.custom_title.as_deref())
        .chain(names)
        .flatten()
        .find(|n| !n.is_empty())
        .map_or_else(|| t.label(), str::to_owned)
}

fn space_tabs<'a>(b: &'a Browser, space_id: &str) -> Vec<&'a Tab> {
    b.space_tab_ids(space_id)
        .iter()
        .filter_map(|id| b.tabs.get(id))
        .filter(|t| !b.windows.get(&t.window_id).is_some_and(|w| w.incognito))
        .collect()
}

/// A space on the Library page: how many tabs it has and those that match (SpacesSection).
#[derive(Clone, Debug, PartialEq)]
pub struct SpaceEntry {
    pub space_id: String,
    pub name: String,
    pub tab_count: usize,
    pub tab_ids: Vec<String>,
}

pub fn space_entries(b: &Browser, query: &str) -> Vec<SpaceEntry> {
    public_space_ids(b)
        .into_iter()
        .filter_map(|id| {
            let space = b.spaces.get(&id)?;
            let tabs = space_tabs(b, &id);
            let shown: Vec<String> = tabs
                .iter()
                .filter(|t| matches_query(query, &[&tab_title(t), &t.url, &space.name]))
                .map(|t| t.id.clone())
                .collect();
            (matches_query(query, &[&space.name]) || !shown.is_empty()).then(|| SpaceEntry {
                space_id: id.clone(),
                name: space.name.clone(),
                tab_count: tabs.len(),
                tab_ids: shown,
            })
        })
        .collect()
}

/// A space's column in the Library sidebar: its top-level folders, pinned tabs and open tabs that match
/// (LibrarySpaces.tsx).
#[derive(Clone, Debug, PartialEq)]
pub struct SpaceColumn {
    pub space_id: String,
    pub name: String,
    pub folders: Vec<(String, String)>,
    pub pinned: Vec<String>,
    pub open: Vec<String>,
}

pub fn space_columns(b: &Browser, query: &str) -> Vec<SpaceColumn> {
    public_space_ids(b)
        .into_iter()
        .filter_map(|id| {
            let space = b.spaces.get(&id)?;
            let shown: Vec<&Tab> = space_tabs(b, &id)
                .into_iter()
                .filter(|t| t.folder_id.is_none())
                .filter(|t| matches_query(query, &[&tab_title(t), &t.url, &space.name]))
                .collect();
            let folders: Vec<(String, String)> = b
                .child_folder_ids(None, Some(&id))
                .into_iter()
                .filter_map(|f| b.pinned_folders.get(&f))
                .filter(|f| matches_query(query, &[&f.name, &space.name]))
                .map(|f| (f.id.clone(), f.name.clone()))
                .collect();
            let pinned_row = |t: &Tab| t.pinned || t.pinned_row == Some(true);
            let column = SpaceColumn {
                space_id: id.clone(),
                name: space.name.clone(),
                folders,
                pinned: shown
                    .iter()
                    .filter(|t| pinned_row(t))
                    .map(|t| t.id.clone())
                    .collect(),
                open: shown
                    .iter()
                    .filter(|t| !pinned_row(t))
                    .map(|t| t.id.clone())
                    .collect(),
            };
            let keep = query.trim().is_empty()
                || matches_query(query, &[&space.name])
                || !column.folders.is_empty()
                || !column.pinned.is_empty()
                || !column.open.is_empty();
            keep.then_some(column)
        })
        .collect()
}

/// A closed or cleaned-up tab, group or window in Archived Tabs (ArchiveSection's ArchiveEntry).
#[derive(Clone, Debug, PartialEq)]
pub struct ArchiveEntry {
    /// Only the batch's header has a destination. Its id is the batch id.
    pub batch_space: Option<String>,
    pub batch_count: usize,
    pub id: String,
    pub title: String,
    pub detail: String,
    pub at: f64,
    pub icon: &'static str,
    pub cleaned: bool,
    /// From a Little Bay window.
    pub small: bool,
    pub tab: Option<TabSnapshot>,
}

impl ArchiveEntry {
    pub fn key(&self) -> String {
        format!(
            "{}:{}",
            if self.cleaned { "cleaned" } else { "closed" },
            self.id
        )
    }
}

/// "No tabs", "1 tab", "3 tabs".
pub fn tab_count(count: usize) -> String {
    match count {
        0 => "No tabs".to_owned(),
        1 => "1 tab".to_owned(),
        n => format!("{n} tabs"),
    }
}

fn snapshot_title(t: &TabSnapshot) -> String {
    [t.custom_title.as_deref(), Some(t.title.as_str())]
        .into_iter()
        .flatten()
        .find(|n| !n.is_empty())
        .map_or_else(|| host_label(&t.url), str::to_owned)
}

/// Everything Archived Tabs can restore, newest first, none of a private window's; `only_small` keeps Little
/// Bay's. Also whether any is Little Bay's, for its filter.
pub fn archive_entries(b: &Browser, query: &str, only_small: bool) -> (Vec<ArchiveEntry>, bool) {
    let public = |t: &TabSnapshot| {
        !is_incognito_space(&t.space_id)
            && !is_incognito_space(
                b.spaces
                    .get(&t.space_id)
                    .and_then(|s| s.profile_id.as_deref())
                    .unwrap_or_default(),
            )
    };
    let private_window = |id: &str| b.windows.get(id).is_some_and(|w| w.incognito);
    let space_name = |id: &str| {
        b.spaces
            .get(id)
            .map_or("Deleted space".to_owned(), |s| s.name.clone())
    };
    let list = |tabs: &[&TabSnapshot]| {
        tabs.iter()
            .map(|t| snapshot_title(t))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut entries: Vec<ArchiveEntry> = Vec::new();
    let mut batches = std::collections::HashMap::new();
    for e in &b.cleaned_tabs {
        if let Some(batch) = &e.batch
            && batch.version == 1
            && public(&e.tab)
            && !private_window(&e.window_id)
        {
            *batches
                .entry((&e.tab.space_id, &batch.id))
                .or_insert(0usize) += 1;
        }
    }
    let tabs = b
        .cleaned_tabs
        .iter()
        .map(|e| (e, true))
        .chain(b.closed_tabs.iter().map(|e| (e, false)));
    for (entry, cleaned) in tabs {
        if !public(&entry.tab) || private_window(&entry.window_id) {
            continue;
        }
        let small = !cleaned && entry.small == Some(true);
        let how = if cleaned {
            entry
                .batch
                .as_ref()
                .map_or("Cleaned up", |b| b.source.label())
        } else if small {
            "Little Bay"
        } else {
            "Closed"
        };
        let t = &entry.tab;
        let title = [t.custom_title.as_deref(), Some(t.title.as_str())]
            .into_iter()
            .flatten()
            .find(|n| !n.is_empty())
            .map(str::to_owned)
            .or_else(|| Some(host_label(&t.url)).filter(|h| !h.is_empty()))
            .unwrap_or_else(|| "New Tab".into());
        let mut detail = format!("{} · {how}", space_name(&t.space_id));
        if let Some(site) = site_beside(&title, &t.url) {
            detail = format!("{detail} · {site}");
        }
        if let Some(batch) = &entry.batch
            && let Some(count) = batches.remove(&(&t.space_id, &batch.id))
        {
            entries.push(ArchiveEntry {
                batch_space: Some(t.space_id.clone()),
                batch_count: count,
                id: batch.id.clone(),
                title: format!("{how} · {}", tab_count(count)),
                detail: space_name(&t.space_id),
                at: entry.closed_at.0,
                icon: "archivebox",
                cleaned: true,
                small: false,
                tab: None,
            });
        }
        entries.push(ArchiveEntry {
            batch_space: None,
            batch_count: 0,
            id: entry.id.clone(),
            title,
            detail,
            at: entry.closed_at.0,
            icon: "archivebox",
            cleaned,
            small,
            tab: Some(t.clone()),
        });
    }
    for entry in &b.closed_groups {
        let Some(first) = entry.tabs.first() else {
            continue;
        };
        if !entry.tabs.iter().all(public) || private_window(&entry.window_id) {
            continue;
        }
        let tabs: Vec<&TabSnapshot> = entry.tabs.iter().collect();
        entries.push(ArchiveEntry {
            batch_space: None,
            batch_count: 0,
            id: entry.id.clone(),
            title: if entry.group.name.is_empty() {
                "Tab group".into()
            } else {
                entry.group.name.clone()
            },
            detail: format!(
                "{} · {} · {}",
                space_name(&first.space_id),
                tab_count(tabs.len()),
                list(&tabs)
            ),
            at: entry.closed_at.0,
            icon: "rectangle.stack",
            cleaned: false,
            small: false,
            tab: None,
        });
    }
    for entry in &b.closed_windows {
        let tabs: Vec<&TabSnapshot> = entry.tabs.iter().map(|t| &t.tab).collect();
        if is_incognito_space(&entry.window.space_id) || !tabs.iter().all(|t| public(t)) {
            continue;
        }
        entries.push(ArchiveEntry {
            batch_space: None,
            batch_count: 0,
            id: entry.id.clone(),
            title: "Closed window".into(),
            detail: format!(
                "{} · {} · {}",
                space_name(&entry.window.space_id),
                tab_count(tabs.len()),
                list(&tabs)
            ),
            at: entry.closed_at.0,
            icon: "macwindow",
            cleaned: false,
            small: false,
            tab: None,
        });
    }
    let any_small = entries.iter().any(|e| e.small);
    let mut shown: Vec<ArchiveEntry> = entries
        .into_iter()
        .filter(|e| !only_small || e.small)
        .filter(|e| {
            let url = e.tab.as_ref().map_or("", |t| t.url.as_str());
            matches_query(query, &[&e.title, &e.detail, url])
        })
        .collect();
    shown.sort_by(|a, b| b.at.total_cmp(&a.at));
    (shown, any_small)
}

/// What a finished download is, in a word (LibrarySidebar.tsx fileKind): "Image", "Video"… else its extension.
pub fn file_kind(name: &str) -> String {
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .filter(|e| (1..=6).contains(&e.len()) && e.chars().all(|c| c.is_ascii_alphanumeric()));
    let Some(ext) = ext else {
        return "File".into();
    };
    let kind = match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "heic" | "heif" | "avif" | "svg" | "bmp"
        | "tif" | "tiff" => "Image",
        "mp4" | "mov" | "m4v" | "webm" | "mkv" | "avi" => "Video",
        "mp3" | "m4a" | "wav" | "aac" | "flac" | "ogg" => "Audio",
        "zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "7z" | "rar" => "Archive",
        "dmg" => "Disk image",
        _ => return ext.to_ascii_uppercase(),
    };
    kind.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::doc::LibraryData;

    #[test]
    fn own_pages_go_by_their_names() {
        let named = |url: &str, title: &str, custom: Option<&str>| {
            let tab: Tab = serde_json::from_value(serde_json::json!({
                "id": "t", "url": url, "title": title, "customTitle": custom,
                "createdAt": 0, "lastActiveAt": 0, "spaceId": "s", "windowId": "w"
            }))
            .unwrap();
            tab_title(&tab)
        };
        assert_eq!(named("bay://history?q=cats", "", None), "History");
        assert_eq!(named("bay://bookmarks", "Old page", None), "Bookmarks");
        assert_eq!(named("bay://library?q=downloads", "", None), "Downloads");
        assert_eq!(named("bay://history", "", Some("Mine")), "Mine");
        assert_eq!(named("bay://easel/1", "Plans", None), "Plans");
        assert_eq!(named("bay://easel/1", "", None), "Easel");
        assert_eq!(named("https://a.com/", "A", None), "A");
    }

    #[test]
    fn progress_includes_paused_transfers_but_not_finished_ones() {
        let downloads: Vec<Download> = serde_json::from_value(serde_json::json!([
            {"id":"a", "state":"downloading", "received":3, "total":4, "paused":true},
            {"id":"b", "state":"downloading", "received":2, "total":6},
            {"id":"c", "state":"complete", "received":70, "total":70},
            {"id":"d", "state":"downloading"}
        ]))
        .unwrap();
        let progress = download_progress(&downloads);
        assert_eq!(progress.count, 3);
        assert_eq!(progress.fraction, 0.5);
        assert!(!progress.all_paused);
        assert!(download_progress(&downloads[..1]).all_paused);
        assert_eq!(download_progress(&downloads[3..]).fraction, 0.2);
        assert_eq!(download_progress(&downloads[2..3]).count, 0);
    }

    fn library() -> LibraryData {
        LibraryData::parse(Some(
            &serde_json::json!({
                "version": 1,
                "easels": {
                    "a": {"id": "a", "title": "Trip", "background": "#FFFFFF", "items": [], "createdAt": 1, "updatedAt": 2, "spaceId": "default"},
                    "b": {"id": "b", "title": "Work board", "background": "#FFFFFF", "items": [
                        {"id": "1", "kind": "text", "x": -100, "y": 0, "width": 200, "height": 50, "text": "Hi", "fontSize": 24},
                        {"id": "2", "kind": "pen", "x": 0, "y": 0, "width": 10, "height": 10},
                        {"id": "3", "kind": "image", "x": 500, "y": 300, "width": 300, "height": 100, "path": "/a.png"}
                    ], "createdAt": 1, "updatedAt": 9, "spaceId": "work"},
                    "p": {"id": "p", "title": "Secret", "background": "#FFFFFF", "items": [], "createdAt": 1, "updatedAt": 99, "spaceId": "incognito:w"}
                },
                "media": {
                    "old": {"id": "old", "name": "Old", "path": "/o.png", "width": 10, "height": 10, "createdAt": 1},
                    "new": {"id": "new", "name": "Shot", "path": "/n.png", "width": 10, "height": 20, "createdAt": 5,
                            "source": {"url": "https://www.cats.example/a", "title": "Cats"}},
                    "priv": {"id": "priv", "name": "P", "path": "/p.png", "width": 1, "height": 1, "createdAt": 9,
                            "source": {"url": "https://x.example/", "title": "x", "profileId": "incognito:w"}}
                }
            })
            .to_string(),
        ))
        .unwrap()
    }

    #[test]
    fn media_and_easels_newest_first_without_private_ones() {
        let data = library();
        let ids = |m: Vec<&LibraryMedia>| m.into_iter().map(|m| m.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(media_shown(&data, "")), ["new", "old"]);
        assert_eq!(ids(media_shown(&data, "cats")), ["new"]);
        let titles: Vec<&str> = easels_shown(&data, "")
            .iter()
            .map(|e| e.title.as_str())
            .collect();
        assert_eq!(titles, ["Work board", "Trip"]);
        assert_eq!(easels_shown(&data, "trip").len(), 1);
        assert_eq!(media_detail(&data.media["new"], true), "cats.example");
        assert_eq!(media_detail(&data.media["old"], true), "10 × 10");
        assert_eq!(
            media_detail(&data.media["old"], false),
            "The file may have been moved or deleted."
        );
    }
}
