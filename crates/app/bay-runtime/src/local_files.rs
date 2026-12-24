//! Finder files and folders pinned in a space's sidebar (components/sidebar/LocalFiles.tsx, lib/localFileService.ts):
//! what the rows are, from what the Mac says it may read of each, and what opening, peeking at and closing one does to
//! the store. A path is only metadata: the native side holds the access a drop or the file picker gave, and a pin
//! synced from another device stays "Access required" until it's located here.

use std::collections::{HashMap, HashSet};

use bay_state::store::{Browser, NewTab, TabPatch};
use serde::Deserialize;
use serde_json::Value;

use crate::sidebar::SidebarLayout;

/// The rows' heights: a file or folder, and the line under one that can't be read.
pub const FILE_HEIGHT: f64 = crate::sidebar::ROW_HEIGHT;
/// LocalFiles.tsx FileNote: 4 pt above and below an 11 pt line, which lays out 13 pt tall.
pub const NOTE_HEIGHT: f64 = 21.;
/// The room an empty Pinned section keeps for files dropped on it.
const DROP_ROOM: f64 = 18.;
/// Subfolders stop setting in here.
const MAX_DEPTH: usize = 10;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Available,
    Missing,
    /// Not given to Bay on this Mac, or given and no longer readable.
    #[default]
    Inaccessible,
}

/// What this Mac may do with a pinned path, as the native side answers.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Access {
    pub status: Status,
    pub name: Option<String>,
    pub kind: Option<String>,
    pub url: Option<String>,
    /// A PDF, an image or a web page: it opens in a tab.
    pub browser_readable: bool,
}

impl Access {
    pub fn read(answer: &Value) -> Self {
        serde_json::from_value(answer.clone()).unwrap_or_default()
    }

    pub fn available(&self) -> bool {
        self.status == Status::Available
    }

    fn page(&self) -> Option<&str> {
        self.url
            .as_deref()
            .filter(|url| self.available() && self.browser_readable && url.starts_with("file://"))
    }
}

/// An entry of a listed folder.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Entry {
    pub relative_path: String,
    pub name: String,
    pub kind: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Listing {
    pub access: Access,
    pub entries: Vec<Entry>,
}

impl Listing {
    pub fn read(answer: &Value) -> Self {
        serde_json::from_value(answer.clone()).unwrap_or_default()
    }
}

/// What the sidebar says of a file it may not read (localFileStatusText).
pub fn status_text(access: Option<&Access>) -> &'static str {
    match access.map(|a| a.status) {
        None => "Checking access…",
        Some(Status::Missing) => "Missing on this Mac",
        Some(Status::Inaccessible) => "Access required on this Mac",
        Some(Status::Available) => "",
    }
}

/// encodeURIComponent.
fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' => out.push(byte as char),
            b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// A row's own id, apart from the tabs' and folders' (fileRowId).
pub fn row_id(pin_id: &str, relative: &str) -> String {
    if relative.is_empty() {
        format!("file|{}", encode(pin_id))
    } else {
        format!("file|{}|{}", encode(pin_id), encode(relative))
    }
}

pub fn is_file_row(key: &str) -> bool {
    key.starts_with("file|")
}

fn parent_of(relative: &str) -> &str {
    relative.rsplit_once('/').map_or("", |(parent, _)| parent)
}

/// A line under a row: what's wrong, and the button that puts it right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteAction {
    /// "Locate…": the file picker gives this Mac access.
    Locate,
    /// "Retry": asks again.
    Retry,
}

impl NoteAction {
    pub fn title(self) -> &'static str {
        match self {
            NoteAction::Locate => "Locate…",
            NoteAction::Retry => "Retry",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum FileRowKind {
    Item {
        name: String,
        /// Where it is, for its tooltip.
        path: String,
        folder: bool,
        expanded: bool,
        available: bool,
        /// The Mac hasn't answered yet: a click waits.
        checking: bool,
    },
    Note {
        text: String,
        action: Option<NoteAction>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct FileRow {
    pub key: String,
    pub pin_id: String,
    /// Its path under the pin's ("" for the pin itself).
    pub relative: String,
    pub depth: usize,
    pub kind: FileRowKind,
}

impl FileRow {
    pub fn height(&self) -> f64 {
        match self.kind {
            FileRowKind::Item { .. } => FILE_HEIGHT,
            FileRowKind::Note { .. } => NOTE_HEIGHT,
        }
    }

    pub fn indent(&self) -> f64 {
        self.depth.min(MAX_DEPTH) as f64 * crate::sidebar::FOLDER_INDENT
    }

    /// For the keyboard: the row it's in, and whether it's closed (None: it doesn't open).
    pub fn keyboard(&self) -> Option<(String, Option<String>, Option<bool>)> {
        let FileRowKind::Item {
            folder,
            expanded,
            available,
            ..
        } = &self.kind
        else {
            return None;
        };
        let parent =
            (!self.relative.is_empty()).then(|| row_id(&self.pin_id, parent_of(&self.relative)));
        Some((
            self.key.clone(),
            parent,
            (*folder && *available).then_some(!expanded),
        ))
    }

    /// What VoiceOver says.
    pub fn label(&self) -> String {
        match &self.kind {
            FileRowKind::Item {
                name,
                folder,
                available,
                ..
            } => format!(
                "{name}{}{}",
                if *folder { ", folder" } else { "" },
                if *available {
                    ""
                } else {
                    ", unavailable on this Mac"
                }
            ),
            FileRowKind::Note { text, .. } => text.clone(),
        }
    }
}

/// What to ask the native side.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Ask {
    Inspect { path: String },
    List { path: String, relative: String },
}

/// What's known of the pins' files: the Mac's answers, the subfolders each window has open, and what went wrong.
#[derive(Debug, Default)]
pub struct FileTree {
    access: HashMap<String, Access>,
    listings: HashMap<(String, String), Listing>,
    errors: HashMap<String, String>,
    /// Files dropped on a window that couldn't be pinned, until the next drag.
    drop_errors: HashMap<String, String>,
    /// Subfolders open in a window: (window, row id). A pin's own is the store's.
    open: HashSet<(String, String)>,
    asked: HashSet<Ask>,
}

impl FileTree {
    pub fn inspected(&mut self, path: &str, access: Access) {
        self.asked.remove(&Ask::Inspect {
            path: path.to_owned(),
        });
        self.access.insert(path.to_owned(), access);
    }

    pub fn listed(&mut self, path: &str, relative: &str, listing: Listing) {
        self.asked.remove(&Ask::List {
            path: path.to_owned(),
            relative: relative.to_owned(),
        });
        self.listings
            .insert((path.to_owned(), relative.to_owned()), listing);
    }

    pub fn set_error(&mut self, pin_id: &str, text: &str) {
        self.errors.insert(pin_id.to_owned(), text.to_owned());
    }

    /// What went wrong with files dropped on the window; None once another drag comes.
    pub fn set_drop_error(&mut self, window_id: &str, text: Option<String>) {
        match text {
            Some(text) => self.drop_errors.insert(window_id.to_owned(), text),
            None => self.drop_errors.remove(window_id),
        };
    }

    /// The pin is asked about again, its error gone (Refresh, Retry, and once it's located).
    pub fn retry(&mut self, pin_id: &str, path: &str) {
        self.errors.remove(pin_id);
        self.access.remove(path);
        self.listings.retain(|(p, _), _| p != path);
        self.asked.retain(|ask| match ask {
            Ask::Inspect { path: p } | Ask::List { path: p, .. } => p != path,
        });
    }

    /// Folds or unfolds a subfolder in one window.
    pub fn set_open(&mut self, window_id: &str, row: &str, open: bool) {
        let key = (window_id.to_owned(), row.to_owned());
        if open {
            self.open.insert(key);
        } else {
            self.open.remove(&key);
        }
    }

    fn is_open(&self, window_id: &str, pin_id: &str, relative: &str) -> bool {
        self.open
            .contains(&(window_id.to_owned(), row_id(pin_id, relative)))
    }

    /// The window's file rows for its space (or `space_id`'s), in the order shown: none in a private window or a Little
    /// Bay, nor while the space is folded.
    pub fn rows(&self, b: &Browser, window_id: &str, space_id: Option<&str>) -> Vec<FileRow> {
        let mut rows = Vec::new();
        let Some(w) = b
            .windows
            .get(window_id)
            .filter(|w| !w.incognito && !w.is_small())
        else {
            return rows;
        };
        let space = space_id.unwrap_or(&w.space_id);
        if b.spaces.get(space).and_then(|s| s.folded) == Some(true) {
            return rows;
        }
        for pin in b.local_file_pins(space) {
            let access = self.access.get(&pin.path);
            let available = access.is_some_and(Access::available);
            // Located again, a pin may be another kind than it was: the Mac's answer says which.
            let folder = match access.filter(|a| a.available()) {
                Some(a) => a.kind.as_deref() == Some("folder"),
                None => pin.kind == "folder",
            };
            let key = row_id(&pin.id, "");
            let note = |text: &str, action, suffix: &str, depth| FileRow {
                key: format!("{key}#{suffix}"),
                pin_id: pin.id.clone(),
                relative: String::new(),
                depth,
                kind: FileRowKind::Note {
                    text: text.to_owned(),
                    action,
                },
            };
            rows.push(FileRow {
                key: key.clone(),
                pin_id: pin.id.clone(),
                relative: String::new(),
                depth: 0,
                kind: FileRowKind::Item {
                    name: pin.name.clone(),
                    path: pin.path.clone(),
                    folder,
                    expanded: pin.expanded,
                    available,
                    checking: access.is_none(),
                },
            });
            if !available {
                let action = access.map(|_| NoteAction::Locate);
                rows.push(note(status_text(access), action, "status", 0));
            }
            if let Some(error) = self.errors.get(&pin.id) {
                rows.push(note(error, Some(NoteAction::Retry), "error", 0));
            }
            if available && folder && pin.expanded {
                self.contents(window_id, &pin.id, &pin.path, "", 1, &mut rows);
            }
        }
        if let Some(error) = self
            .drop_errors
            .get(window_id)
            .filter(|_| space == w.space_id)
        {
            rows.push(FileRow {
                key: "file|#drop".into(),
                pin_id: String::new(),
                relative: String::new(),
                depth: 0,
                kind: FileRowKind::Note {
                    text: error.clone(),
                    action: None,
                },
            });
        }
        rows
    }

    fn contents(
        &self,
        window_id: &str,
        pin_id: &str,
        path: &str,
        relative: &str,
        depth: usize,
        rows: &mut Vec<FileRow>,
    ) {
        let mut note = |text: &str, action| {
            rows.push(FileRow {
                key: format!("{}#note", row_id(pin_id, relative)),
                pin_id: pin_id.to_owned(),
                relative: relative.to_owned(),
                depth,
                kind: FileRowKind::Note {
                    text: text.to_owned(),
                    action,
                },
            })
        };
        let Some(listing) = self.listings.get(&(path.to_owned(), relative.to_owned())) else {
            return note("Loading…", None);
        };
        if !listing.access.available() {
            return note(status_text(Some(&listing.access)), Some(NoteAction::Retry));
        }
        if listing.entries.is_empty() {
            return note("Empty folder", None);
        }
        for entry in &listing.entries {
            let folder = entry.kind == "folder";
            let expanded = folder && self.is_open(window_id, pin_id, &entry.relative_path);
            rows.push(FileRow {
                key: row_id(pin_id, &entry.relative_path),
                pin_id: pin_id.to_owned(),
                relative: entry.relative_path.clone(),
                depth,
                kind: FileRowKind::Item {
                    name: entry.name.clone(),
                    path: format!("{path}/{}", entry.relative_path),
                    folder,
                    expanded,
                    available: true,
                    checking: false,
                },
            });
            if expanded {
                self.contents(
                    window_id,
                    pin_id,
                    path,
                    &entry.relative_path,
                    depth + 1,
                    rows,
                );
            }
        }
    }

    /// What the windows' rows still need from the native side, each asked once; what's known of pins gone is dropped.
    pub fn needs(&mut self, b: &Browser) -> Vec<Ask> {
        let pins: HashMap<&str, &str> = b
            .local_files
            .values()
            .map(|p| (p.id.as_str(), p.path.as_str()))
            .collect();
        let paths: HashSet<&str> = pins.values().copied().collect();
        self.access.retain(|path, _| paths.contains(path.as_str()));
        self.listings
            .retain(|(path, _), _| paths.contains(path.as_str()));
        self.errors.retain(|id, _| pins.contains_key(id.as_str()));
        self.open.retain(|(w, _)| b.windows.contains_key(w));
        let mut asks: Vec<Ask> = Vec::new();
        for w in b.windows.keys() {
            for row in self.rows(b, w, None) {
                let Some(path) = pins.get(row.pin_id.as_str()).map(|p| (*p).to_owned()) else {
                    continue;
                };
                let ask = match &row.kind {
                    FileRowKind::Item { checking: true, .. } => Ask::Inspect { path },
                    FileRowKind::Item {
                        folder: true,
                        expanded: true,
                        available: true,
                        ..
                    } if !self
                        .listings
                        .contains_key(&(path.clone(), row.relative.clone())) =>
                    {
                        Ask::List {
                            path,
                            relative: row.relative,
                        }
                    }
                    _ => continue,
                };
                if self.asked.insert(ask.clone()) {
                    asks.push(ask);
                }
            }
        }
        asks
    }

    /// Everything the rows show, to ask about again while they stay as they are: a window came forward, or a folder
    /// changed on disk.
    pub fn refresh(&self) -> Vec<Ask> {
        let mut asks: Vec<Ask> = self
            .access
            .keys()
            .map(|path| Ask::Inspect { path: path.clone() })
            .collect();
        asks.extend(self.listings.keys().map(|(path, relative)| Ask::List {
            path: path.clone(),
            relative: relative.clone(),
        }));
        asks
    }

    /// The folders the rows list, to watch for changes: (pin's path, path under it).
    pub fn watched(&self, b: &Browser) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = b
            .windows
            .keys()
            .flat_map(|w| self.rows(b, w, None))
            .filter(|r| {
                matches!(
                    r.kind,
                    FileRowKind::Item {
                        folder: true,
                        expanded: true,
                        available: true,
                        ..
                    }
                )
            })
            .filter_map(|r| Some((b.local_files.get(&r.pin_id)?.path.clone(), r.relative)))
            .collect();
        out.sort();
        out.dedup();
        out
    }
}

// MARK: What a row does to the store (LocalFileService)

/// The path to resolve for opening the pin's file in this window; None when the window can't show it.
pub fn openable(b: &Browser, window_id: &str, pin_id: &str) -> Option<String> {
    let pin = b.local_files.get(pin_id)?;
    let w = b.windows.get(window_id)?;
    (!w.incognito && b.spaces.contains_key(&pin.space_id)).then(|| pin.path.clone())
}

/// The native side resolved the file: a page it can show opens in a tab (or its tab is shown). `path` is the pin's when
/// it was asked: no tab appears after the pin or its window went meanwhile. What to say of it.
pub fn opened(
    b: &mut Browser,
    window_id: &str,
    pin_id: &str,
    path: &str,
    relative: &str,
    access: &Access,
) -> Status {
    let Some(url) = access.page() else {
        return access.status;
    };
    let Some(pin) = b
        .local_files
        .get(pin_id)
        .filter(|p| p.path == path && b.spaces.contains_key(&p.space_id))
        .cloned()
    else {
        return Status::Inaccessible;
    };
    if !b.windows.contains_key(window_id) {
        return Status::Inaccessible;
    }
    let existing = b
        .tabs
        .values()
        .find(|t| t.space_id == pin.space_id && t.url == url && t.peek_of.is_none())
        .map(|t| t.id.clone());
    if let Some(id) = existing {
        b.activate(&id, Some(window_id));
        return Status::Available;
    }
    let tab = b.new_tab(
        window_id,
        NewTab {
            url: Some(url.to_owned()),
            space_id: Some(pin.space_id.clone()),
            ..Default::default()
        },
    );
    if let Some(tab) = tab {
        let title = if relative.is_empty() {
            pin.name
        } else {
            access.name.clone().unwrap_or(pin.name)
        };
        let patch = TabPatch {
            custom_title: Some(Some(title)),
            ..Default::default()
        };
        b.update_tab(&tab, patch, None);
    }
    Status::Available
}

/// What a peek at a file came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Peeked {
    Done(Status),
    /// Not a page, or no page to peek over: it opens as a click does.
    Open,
}

/// Space on a row: the file beside the window's page.
pub fn peeked(
    b: &mut Browser,
    window_id: &str,
    pin_id: &str,
    path: &str,
    access: &Access,
) -> Peeked {
    let there = b.local_files.get(pin_id).is_some_and(|p| p.path == path);
    if !there || b.windows.get(window_id).is_none_or(|w| w.incognito) {
        return Peeked::Done(Status::Inaccessible);
    }
    if !access.available() {
        return Peeked::Done(access.status);
    }
    let (Some(from), Some(url)) = (b.active_tab_id(window_id, None), access.page()) else {
        return Peeked::Open;
    };
    // A shared space's tab can still be in another window; the peek belongs to this window's page.
    if b.tabs.get(&from).is_some_and(|t| t.window_id != window_id) {
        b.activate(&from, Some(window_id));
    }
    b.open_peek(&from, url, None, None);
    Peeked::Done(Status::Available)
}

/// ⌫ on a file in a pinned folder: the window's peek of it and the tabs that show it close. The file stays.
pub fn close(b: &mut Browser, window_id: &str, pin_id: &str, path: &str, access: &Access) {
    let Some(space) = b
        .local_files
        .get(pin_id)
        .filter(|p| p.path == path)
        .map(|p| p.space_id.clone())
    else {
        return;
    };
    let Some(url) = access
        .url
        .clone()
        .filter(|_| b.windows.contains_key(window_id))
    else {
        return;
    };
    let shows = |b: &Browser, id: &str| {
        b.tabs
            .get(id)
            .is_some_and(|t| t.space_id == space && t.url == url)
    };
    let previews: Vec<_> = b
        .peeks
        .values()
        .filter(|peek| shows(b, &peek.tab_id))
        .map(|peek| peek.tab_id.clone())
        .collect();
    for preview in previews {
        b.close_peek_tab(&preview);
    }
    let tabs: Vec<String> = b
        .tabs
        .values()
        .filter(|t| t.peek_of.is_none() && shows(b, &t.id))
        .map(|t| t.id.clone())
        .collect();
    if !tabs.is_empty() {
        b.close_tabs(&tabs);
    }
}

/// Move Up and Move Down in a pin's menu: one place among its space's.
pub fn move_step(b: &mut Browser, pin_id: &str, up: bool) {
    let Some(space) = b.local_files.get(pin_id).map(|p| p.space_id.clone()) else {
        return;
    };
    let ids: Vec<String> = b
        .local_file_pins(&space)
        .iter()
        .map(|p| p.id.clone())
        .collect();
    let Some(at) = ids.iter().position(|id| id == pin_id) else {
        return;
    };
    if up && at > 0 {
        b.move_local_file(pin_id, Some(&ids[at - 1]));
    } else if !up && at + 1 < ids.len() {
        b.move_local_file(pin_id, ids.get(at + 2).map(String::as_str));
    }
}

/// The band of the rows that takes files from the Finder (FinderDropZone): the Pinned section, or the room for one under
/// the space's title. None when the window takes none.
pub fn drop_zone(b: &Browser, window_id: &str, layout: &SidebarLayout) -> Option<(f64, f64)> {
    if !takes_drops(b, window_id) {
        return None;
    }
    let title = layout.row("space-title")?;
    let top = title.y + title.height;
    let line = layout.row("divider").map_or(top, |d| d.mid());
    Some((top, line.max(top + DROP_ROOM)))
}

/// Whether files dropped on this window's sidebar are pinned.
pub fn takes_drops(b: &Browser, window_id: &str) -> bool {
    b.windows.get(window_id).is_some_and(|w| {
        !w.incognito
            && !w.is_small()
            && b.spaces
                .get(&w.space_id)
                .is_some_and(|s| s.folded != Some(true))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use bay_state::store::{CreateWindow, FileDescriptor};
    use serde_json::json;

    const URL: &str = "file:///Users/me/Documents/notes.pdf";

    fn folder() -> FileDescriptor {
        FileDescriptor {
            path: "/Users/me/Documents".into(),
            name: "Documents".into(),
            kind: "folder".into(),
        }
    }

    fn browser(url: Option<&str>) -> (Browser, String, String) {
        let mut b = Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
        let w = b.create_window(CreateWindow {
            url: url.map(str::to_owned),
            ..Default::default()
        });
        let pin = b.pin_local_files(&w, &[folder()], None).remove(0);
        (b, w, pin)
    }

    fn page() -> Access {
        Access {
            status: Status::Available,
            name: Some("notes.pdf".into()),
            kind: Some("file".into()),
            url: Some(URL.into()),
            browser_readable: true,
        }
    }

    fn available(kind: &str) -> Access {
        Access {
            status: Status::Available,
            kind: Some(kind.into()),
            ..Default::default()
        }
    }

    fn listing(entries: &[(&str, &str)]) -> Listing {
        Listing {
            access: available("folder"),
            entries: entries
                .iter()
                .map(|(path, kind)| Entry {
                    relative_path: (*path).into(),
                    name: path.rsplit('/').next().unwrap_or_default().into(),
                    kind: (*kind).into(),
                })
                .collect(),
        }
    }

    fn texts(rows: &[FileRow]) -> Vec<String> {
        rows.iter()
            .map(|r| match &r.kind {
                FileRowKind::Item { name, .. } => format!("{}{name}", "  ".repeat(r.depth)),
                FileRowKind::Note { text, .. } => format!("{}({text})", "  ".repeat(r.depth)),
            })
            .collect()
    }

    const PATH: &str = "/Users/me/Documents";

    #[test]
    fn a_file_this_mac_may_read_opens_in_a_tab_of_the_window_once() {
        let (mut b, w, pin) = browser(None);
        let path = openable(&b, &w, &pin).unwrap();
        assert_eq!(
            opened(&mut b, &w, &pin, &path, "notes.pdf", &page()),
            Status::Available
        );
        let shows = |b: &Browser| {
            b.tabs
                .values()
                .filter(|t| t.url == URL || t.destination() == URL)
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(shows(&b).len(), 1);
        let tab = shows(&b).remove(0);
        assert_eq!(tab.custom_title.as_deref(), Some("notes.pdf"));
        b.update_tab(
            &tab.id,
            TabPatch {
                url: Some(URL.into()),
                ..Default::default()
            },
            None,
        );
        opened(&mut b, &w, &pin, &path, "notes.pdf", &page());
        assert_eq!(shows(&b).len(), 1, "its tab is shown again");
    }

    #[test]
    fn a_private_window_opens_no_file() {
        let (mut b, _, pin) = browser(None);
        let private = b.create_window(CreateWindow {
            incognito: true,
            ..Default::default()
        });
        assert_eq!(openable(&b, &private, &pin), None);
        assert!(!takes_drops(&b, &private));
        assert!(FileTree::default().rows(&b, &private, None).is_empty());
    }

    #[test]
    fn a_path_this_mac_may_not_read_keeps_its_own_outcome() {
        let (mut b, w, pin) = browser(None);
        let before = b.tabs.len();
        let refused = Access::default();
        assert_eq!(
            opened(&mut b, &w, &pin, PATH, "", &refused),
            Status::Inaccessible
        );
        // Not a page: the native side opened it in its own app.
        assert_eq!(
            opened(&mut b, &w, &pin, PATH, "", &available("folder")),
            Status::Available
        );
        assert_eq!(b.tabs.len(), before);
    }

    #[test]
    fn no_tab_appears_for_a_pin_removed_while_it_was_resolved() {
        let (mut b, w, pin) = browser(None);
        let before = b.tabs.len();
        b.remove_local_file(&pin);
        assert_eq!(
            opened(&mut b, &w, &pin, PATH, "notes.pdf", &page()),
            Status::Inaccessible
        );
        assert_eq!(b.tabs.len(), before);
    }

    #[test]
    fn closing_a_files_row_closes_the_windows_peek_of_it_and_the_tabs_that_show_it() {
        let (mut b, w, pin) = browser(Some("https://example.com/"));
        let opener = b.active_tab_id(&w, None).unwrap();
        opened(&mut b, &w, &pin, PATH, "notes.pdf", &page());
        let tab = b.active_tab_id(&w, None).unwrap();
        b.update_tab(
            &tab,
            TabPatch {
                url: Some(URL.into()),
                ..Default::default()
            },
            None,
        );
        b.activate(&opener, Some(&w));
        assert_eq!(
            peeked(&mut b, &w, &pin, PATH, &page()),
            Peeked::Done(Status::Available)
        );
        let peek = b.peeks[&opener].tab_id.clone();
        b.update_tab(
            &peek,
            TabPatch {
                url: Some(URL.into()),
                ..Default::default()
            },
            None,
        );
        b.activate(&tab, Some(&w));
        assert!(b.parked_peek(&peek));
        close(&mut b, &w, &pin, PATH, &page());
        assert!(!b.peeks.contains_key(&opener));
        assert!(b.tabs.values().all(|t| t.url != URL));
        assert!(b.tabs.contains_key(&opener));
    }

    #[test]
    fn a_folder_peeks_as_it_opens() {
        let (mut b, w, pin) = browser(Some("https://example.com/"));
        assert_eq!(
            peeked(&mut b, &w, &pin, PATH, &available("folder")),
            Peeked::Open
        );
        assert_eq!(
            peeked(
                &mut b,
                &w,
                &pin,
                PATH,
                &Access {
                    status: Status::Missing,
                    ..Default::default()
                }
            ),
            Peeked::Done(Status::Missing)
        );
    }

    #[test]
    fn rows_say_what_the_mac_answered_and_open_folders_in_place() {
        let (mut b, w, pin) = browser(None);
        let mut tree = FileTree::default();
        assert_eq!(
            texts(&tree.rows(&b, &w, None)),
            ["Documents", "(Checking access…)"]
        );
        assert_eq!(tree.needs(&b), [Ask::Inspect { path: PATH.into() }]);
        assert!(tree.needs(&b).is_empty(), "asked once");

        tree.inspected(PATH, Access::default());
        let rows = tree.rows(&b, &w, None);
        assert_eq!(texts(&rows), ["Documents", "(Access required on this Mac)"]);
        assert!(matches!(
            rows[1].kind,
            FileRowKind::Note {
                action: Some(NoteAction::Locate),
                ..
            }
        ));
        assert_eq!(
            rows[0].label(),
            "Documents, folder, unavailable on this Mac"
        );

        tree.retry(&pin, PATH);
        assert_eq!(tree.needs(&b).len(), 1, "and again once located");
        tree.inspected(PATH, available("folder"));
        assert_eq!(texts(&tree.rows(&b, &w, None)), ["Documents"]);
        b.set_local_file_expanded(&pin, true);
        assert_eq!(
            texts(&tree.rows(&b, &w, None)),
            ["Documents", "  (Loading…)"]
        );
        assert_eq!(
            tree.needs(&b),
            [Ask::List {
                path: PATH.into(),
                relative: String::new()
            }]
        );
        tree.listed(
            PATH,
            "",
            listing(&[("Trips", "folder"), ("notes.pdf", "file")]),
        );
        tree.set_open(&w, &row_id(&pin, "Trips"), true);
        tree.needs(&b);
        tree.listed(PATH, "Trips", listing(&[]));
        assert_eq!(
            texts(&tree.rows(&b, &w, None)),
            ["Documents", "  Trips", "    (Empty folder)", "  notes.pdf"]
        );
        assert_eq!(
            tree.watched(&b),
            [
                (PATH.to_owned(), String::new()),
                (PATH.to_owned(), "Trips".to_owned())
            ]
        );
        let keyboard: Vec<_> = tree
            .rows(&b, &w, None)
            .iter()
            .filter_map(FileRow::keyboard)
            .collect();
        assert_eq!(keyboard[0].2, Some(false));
        assert_eq!(
            keyboard[1].1.as_deref(),
            Some(row_id(&pin, "").as_str()),
            "← goes to its folder"
        );
        assert_eq!(keyboard[2].2, None);

        b.remove_local_file(&pin);
        assert!(tree.needs(&b).is_empty());
        assert!(tree.refresh().is_empty(), "nothing kept of a pin gone");
    }

    #[test]
    fn pins_move_one_place_at_a_time() {
        let (mut b, w, first) = browser(None);
        let file = |name: &str| FileDescriptor {
            path: format!("/Users/me/{name}"),
            name: name.into(),
            kind: "file".into(),
        };
        let more = b.pin_local_files(&w, &[file("a.pdf"), file("b.pdf")], None);
        let order = |b: &Browser| -> Vec<String> {
            let space = b.windows[&w].space_id.clone();
            b.local_file_pins(&space)
                .iter()
                .map(|p| p.id.clone())
                .collect()
        };
        move_step(&mut b, &first, false);
        assert_eq!(order(&b), [more[0].clone(), first.clone(), more[1].clone()]);
        move_step(&mut b, &first, false);
        assert_eq!(order(&b), [more[0].clone(), more[1].clone(), first.clone()]);
        move_step(&mut b, &first, false);
        move_step(&mut b, &more[1], true);
        assert_eq!(order(&b), [more[1].clone(), more[0].clone(), first.clone()]);
        move_step(&mut b, &more[1], true);
        assert_eq!(order(&b)[0], more[1]);
    }

    #[test]
    fn files_drop_on_the_pinned_section_which_grows_by_their_rows() {
        let (mut b, w, pin) = browser(Some("https://example.com/"));
        let mut tree = FileTree::default();
        tree.inspected(PATH, available("folder"));
        let layout = |b: &Browser, tree: &FileTree| {
            let files = tree.rows(b, &w, None);
            crate::sidebar::sidebar_layout_files(b, &w, None, 240., true, &[], &files, false)
        };
        let with_pin = layout(&b, &tree);
        let row = with_pin.row(&row_id(&pin, "")).unwrap();
        let (top, bottom) = drop_zone(&b, &w, &with_pin).unwrap();
        assert!(top <= row.y && bottom >= row.y + row.height);
        tree.set_drop_error(&w, Some("Couldn’t pin a.pdf".into()));
        assert_eq!(layout(&b, &tree).rows.len(), with_pin.rows.len() + 1);
        tree.set_drop_error(&w, None);
        b.remove_local_file(&pin);
        let empty = layout(&b, &tree);
        let (top, bottom) = drop_zone(&b, &w, &empty).unwrap();
        assert!(bottom - top >= DROP_ROOM);
        assert!(empty.height < with_pin.height);
        let space = b.windows[&w].space_id.clone();
        b.update_space(
            &space,
            bay_state::store::SpacePatch {
                folded: Some(true),
                ..Default::default()
            },
        );
        assert_eq!(drop_zone(&b, &w, &empty), None);
    }

    #[test]
    fn answers_read_as_the_native_side_sends_them() {
        let access = Access::read(
            &json!({"status": "available", "path": "/a/b.pdf", "name": "b.pdf", "kind": "file",
            "url": "file:///a/b.pdf", "browserReadable": true}),
        );
        assert_eq!(access.page(), Some("file:///a/b.pdf"));
        assert_eq!(Access::read(&Value::Null).status, Status::Inaccessible);
        let listing = Listing::read(&json!({"access": {"status": "available", "kind": "folder"},
            "entries": [{"path": "/a/c", "relativePath": "c", "name": "c", "kind": "folder"}]}));
        assert_eq!(listing.entries[0].relative_path, "c");
        assert_eq!(row_id("a b", "x/é|y"), "file|a%20b|x%2F%C3%A9%7Cy");
    }
}
