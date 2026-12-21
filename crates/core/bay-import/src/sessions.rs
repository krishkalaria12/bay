//! Open tabs: Chromium's session files (SNSS commands), Firefox's session store (mozLz4), and Zen's spaces.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::dto::{BookmarkNode, Space, Tab, TabGroup, TabsPayload, rgb_hex, to_value};
use crate::failure::{Failure, Result};
use crate::readers::{Cancel, chromium_time, read_bytes};

/// Little-endian fields of a session record.
struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let slice = self
            .bytes
            .get(self.offset..self.offset.saturating_add(n))
            .filter(|s| s.len() == n)
            .ok_or_else(|| Failure::new("unreadable", "Truncated session record"))?;
        self.offset += n;
        Ok(slice)
    }

    fn integer(&mut self, size: usize) -> Result<u64> {
        let bytes = self.take(size)?;
        Ok(bytes
            .iter()
            .enumerate()
            .fold(0u64, |acc, (i, &b)| acc | (u64::from(b) << (i * 8))))
    }

    fn i32(&mut self) -> Result<i32> {
        Ok(self.integer(4)? as u32 as i32)
    }

    fn string(&mut self, wide: bool) -> Result<String> {
        let count = self.i32()?;
        if count < 0 {
            return Err(Failure::new("unreadable", "Invalid session string"));
        }
        let size = (count as usize) * if wide { 2 } else { 1 };
        let raw = self
            .take(size)
            .map_err(|_| Failure::new("unreadable", "Truncated session string"))?;
        let out = if wide {
            let units = raw
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c));
            std::char::decode_utf16(units)
                .map(|r| r.unwrap_or('\u{fffd}'))
                .collect()
        } else {
            String::from_utf8_lossy(raw).into_owned()
        };
        let pad = (4 - self.offset % 4) % 4;
        self.offset = (self.offset + pad).min(self.bytes.len());
        Ok(out)
    }
}

/// Firefox's mozLz4 file: magic `mozLz40\0`, 4-byte LE uncompressed size, then one LZ4 block.
pub(crate) fn decompress_moz_lz4(input: &[u8]) -> Result<Vec<u8>> {
    let rest = input
        .strip_prefix(b"mozLz40\0")
        .filter(|r| r.len() >= 4)
        .ok_or_else(|| Failure::new("unreadable", "Not a Firefox session"))?;
    let size = u32::from_le_bytes(rest[..4].try_into().expect("four bytes")) as usize;
    if size > 64 * 1024 * 1024 {
        return Err(Failure::new("unreadable", "Firefox session is too large"));
    }
    let mut out = vec![0u8; size];
    let written = lz4_flex::block::decompress_into(&rest[4..], &mut out)
        .map_err(|_| Failure::new("unreadable", "Invalid LZ4 block"))?;
    if written != size {
        return Err(Failure::new("unreadable", "Firefox session size mismatch"));
    }
    Ok(out)
}

#[derive(Default)]
struct SnssTab {
    window: i32,
    index: i32,
    current: i32,
    pinned: bool,
    navigations: BTreeMap<i32, (String, String)>,
    group: String,
    last_active: f64,
}

struct SnssWindow {
    kind: i32,
    selected: i32,
}

impl Default for SnssWindow {
    fn default() -> Self {
        Self {
            kind: -1,
            selected: 0,
        }
    }
}

const GROUP_COLORS: [&str; 9] = [
    "grey", "blue", "red", "yellow", "green", "pink", "purple", "cyan", "orange",
];

fn apply(
    command: u64,
    payload: &[u8],
    tabs: &mut BTreeMap<i32, SnssTab>,
    windows: &mut BTreeMap<i32, SnssWindow>,
    groups: &mut BTreeMap<String, TabGroup>,
) -> Result<()> {
    let mut r = Reader::new(payload);
    match command {
        0 => {
            let (win, tab) = (r.i32()?, r.i32()?);
            tabs.entry(tab).or_default().window = win;
        }
        2 => {
            let (tab, idx) = (r.i32()?, r.i32()?);
            tabs.entry(tab).or_default().index = idx;
        }
        5 => {
            let (tab, idx) = (r.i32()?, r.i32()?);
            tabs.entry(tab)
                .or_default()
                .navigations
                .retain(|&at, _| at < idx);
        }
        6 => {
            r.take(4)?;
            let (tab, idx) = (r.i32()?, r.i32()?);
            let (url, title) = (r.string(false)?, r.string(true)?);
            tabs.entry(tab)
                .or_default()
                .navigations
                .insert(idx, (url, title));
        }
        7 => {
            let (tab, cur) = (r.i32()?, r.i32()?);
            tabs.entry(tab).or_default().current = cur;
        }
        8 => {
            let (win, sel) = (r.i32()?, r.i32()?);
            windows.entry(win).or_default().selected = sel;
        }
        9 => {
            let (win, kind) = (r.i32()?, r.i32()?);
            windows.entry(win).or_default().kind = kind;
        }
        11 | 24 => {
            let tab = r.i32()?;
            let index = if command == 24 { r.i32()? } else { 0 };
            let count = r.i32()?;
            if index < 0 || count <= 0 {
                return Ok(());
            }
            let tab = tabs.entry(tab).or_default();
            let end = i64::from(index) + i64::from(count);
            tab.navigations = std::mem::take(&mut tab.navigations)
                .into_iter()
                .filter_map(|(at, nav)| {
                    if at < index {
                        Some((at, nav))
                    } else if i64::from(at) >= end {
                        Some((at - count, nav))
                    } else {
                        None
                    }
                })
                .collect();
            if tab.current >= index && i64::from(tab.current) < end {
                tab.current = index - 1;
            } else if i64::from(tab.current) >= end {
                tab.current -= count;
            }
        }
        12 => {
            let tab = r.i32()?;
            tabs.entry(tab).or_default().pinned = r.integer(1)? != 0;
        }
        16 => {
            tabs.remove(&r.i32()?);
        }
        17 => {
            windows.remove(&r.i32()?);
        }
        21 => {
            let tab = r.i32()?;
            r.take(4)?;
            tabs.entry(tab).or_default().last_active = chromium_time(r.integer(8)? as i64);
        }
        25 => {
            let tab = r.i32()?;
            r.take(4)?;
            let (hi, lo) = (r.integer(8)?, r.integer(8)?);
            tabs.entry(tab).or_default().group = if r.integer(1)? != 0 {
                format!("{hi:016X}{lo:016X}")
            } else {
                String::new()
            };
        }
        27 => {
            r.take(4)?;
            let (hi, lo) = (r.integer(8)?, r.integer(8)?);
            let id = format!("{hi:016X}{lo:016X}");
            let title = r.string(true)?;
            let color = r.integer(4)? as usize;
            let collapsed = r.offset + 4 <= payload.len() && r.i32()? != 0;
            groups.insert(
                id.clone(),
                TabGroup {
                    id,
                    title,
                    color: GROUP_COLORS[if color < 9 { color } else { 0 }].into(),
                    collapsed,
                },
            );
        }
        _ => {}
    }
    Ok(())
}

/// A Chromium profile's newest session file.
pub(crate) fn chromium_session_file(profile: &Path) -> Option<PathBuf> {
    let mut latest: Option<(i64, PathBuf)> = None;
    for dir in ["Sessions", "Sessions_Encrypted"] {
        for entry in std::fs::read_dir(profile.join(dir))
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(rest) = name.strip_prefix("Session_") else {
                continue;
            };
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            let Ok(time) = rest[..digits].parse::<i64>() else {
                continue;
            };
            if latest.as_ref().is_none_or(|(best, _)| time > *best) {
                latest = Some((time, entry.path()));
            }
        }
    }
    latest.map(|(_, p)| p).or_else(|| {
        ["Current Session", "Last Session"]
            .into_iter()
            .map(|n| profile.join(n))
            .find(|p| p.is_file())
    })
}

/// The tabs a Chromium profile last had open, from its newest session file.
pub fn chromium_tabs(
    profile: &Path,
    cancel: Cancel<'_>,
    key: Option<&[u8]>,
    can_unlock: bool,
) -> Result<Value> {
    let latest = chromium_session_file(profile)
        .ok_or_else(|| Failure::new("notFound", "No saved tabs in this profile"))?;
    let bytes = read_bytes(&latest)?;
    let mut reader = Reader::new(&bytes);
    if reader.integer(4)? != 0x5353_4e53 {
        return Err(Failure::new("unreadable", "Not a Chromium session"));
    }
    let version = reader.integer(4)?;
    let mut tabs = BTreeMap::new();
    let mut windows = BTreeMap::new();
    let mut groups = BTreeMap::new();
    match (version, key) {
        (1 | 3, _) => {
            while reader.offset + 2 <= bytes.len() {
                cancel.check()?;
                let size = reader.integer(2)? as usize;
                if size < 1 || size > bytes.len() - reader.offset {
                    break;
                }
                let command = reader.integer(1)?;
                let payload = reader.take(size - 1)?;
                let _ = apply(command, payload, &mut tabs, &mut windows, &mut groups);
            }
        }
        (5, Some(key)) => {
            let mut saw_marker = false;
            while reader.offset + 4 <= bytes.len() {
                cancel.check()?;
                let size = reader.integer(4)? as usize;
                if size > bytes.len() - reader.offset {
                    break;
                }
                let sealed = reader.take(size)?;
                let Some(plain) = crate::crypto::decrypt_cbc(sealed, key) else {
                    break;
                };
                let Some((&cmd, payload)) = plain.split_first() else {
                    break;
                };
                if cmd == 255 && payload.is_empty() {
                    saw_marker = true;
                }
                let _ = apply(
                    u64::from(cmd),
                    payload,
                    &mut tabs,
                    &mut windows,
                    &mut groups,
                );
            }
            if !saw_marker {
                return Err(Failure::new(
                    "locked",
                    "Couldn't decrypt the session file with this key",
                ));
            }
        }
        (5, None) if can_unlock => {
            return Err(Failure::new(
                "locked",
                "This session file is encrypted; unlock the browser first",
            ));
        }
        _ => {
            return Err(Failure::new(
                "unsupported",
                "The saved session is encrypted or uses a newer format. Export bookmarks for these tabs",
            ));
        }
    }
    let mut out_tabs = Vec::new();
    let mut used = BTreeSet::new();
    let mut window_index = 0;
    for (window_id, window) in windows.iter().filter(|(_, w)| w.kind == 0) {
        let mut ordered: Vec<_> = tabs
            .iter()
            .filter(|(_, t)| t.window == *window_id && !t.navigations.is_empty())
            .collect();
        ordered.sort_by_key(|(id, t)| (t.index, **id));
        let mut pos = 0;
        for (_, tab) in ordered {
            let (url, title) = tab
                .navigations
                .range(tab.current..)
                .next()
                .or_else(|| tab.navigations.iter().next_back())
                .expect("tab has navigations")
                .1
                .clone();
            if url.is_empty() {
                continue;
            }
            let group_id = (!tab.group.is_empty()).then(|| {
                used.insert(tab.group.clone());
                tab.group.clone()
            });
            out_tabs.push(Tab {
                url,
                title,
                pinned: tab.pinned,
                window_index,
                active: pos == window.selected,
                custom_title: None,
                group_id,
                last_active: (tab.last_active != 0.0).then(|| json!(tab.last_active)),
            });
            pos += 1;
        }
        window_index += 1;
    }
    let out_groups = used
        .into_iter()
        .map(|id| {
            groups.get(&id).cloned().unwrap_or(TabGroup {
                id,
                title: String::new(),
                color: "grey".into(),
                collapsed: false,
            })
        })
        .collect();
    Ok(to_value(TabsPayload {
        tabs: out_tabs,
        groups: out_groups,
    }))
}

// MARK: Firefox & Zen sessions

#[derive(Default, Deserialize)]
#[serde(default)]
struct FfEntry {
    url: String,
    title: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ZenPinnedState {
    entry: FfEntry,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct FfTab {
    entries: Vec<FfEntry>,
    index: Option<i64>,
    #[serde(rename = "_zenPinnedInitialState")]
    zen_pinned: Option<ZenPinnedState>,
    user_typed_value: String,
    hidden: bool,
    zen_is_empty: bool,
    pinned: bool,
    zen_essential: bool,
    group_id: Option<String>,
    last_accessed: Option<Value>,
    zen_workspace: Option<String>,
    user_context_id: i64,
}

impl FfTab {
    fn page(&self) -> Option<(String, String)> {
        let entry = if self.entries.is_empty() {
            None
        } else {
            let last = self.entries.len() as i64 - 1;
            let idx = self.index.unwrap_or(self.entries.len() as i64);
            Some(&self.entries[(idx - 1).clamp(0, last) as usize])
        };
        let initial = self.zen_pinned.as_ref().map(|p| &p.entry);
        let url = [
            entry.map_or("", |e| e.url.as_str()),
            initial.map_or("", |e| e.url.as_str()),
            self.user_typed_value.as_str(),
        ]
        .into_iter()
        .find(|u| !u.is_empty() && *u != "about:blank" && !u.starts_with("about:newtab"))?
        .to_owned();
        let title = entry
            .map(|e| e.title.as_str())
            .filter(|t| !t.is_empty())
            .or_else(|| initial.map(|e| e.title.as_str()))
            .unwrap_or("")
            .to_owned();
        Some((url, title))
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct FfGroup {
    id: Option<String>,
    name: String,
    color: Option<String>,
    collapsed: bool,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ZenColorVal {
    Hex(String),
    Rgb(Vec<f64>),
    Other(#[allow(dead_code)] Value),
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ZenGradientStop {
    c: Option<ZenColorVal>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ZenTheme {
    gradient_colors: Vec<ZenGradientStop>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ZenSpace {
    uuid: Option<String>,
    name: String,
    icon: String,
    container_tab_id: i64,
    theme: Option<ZenTheme>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ZenFolder {
    id: Option<String>,
    name: String,
    parent_id: Option<String>,
    workspace_id: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct FfWindow {
    selected: Option<i64>,
    tabs: Vec<FfTab>,
    groups: Vec<FfGroup>,
    spaces: Vec<ZenSpace>,
    folders: Vec<ZenFolder>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct FfSession {
    windows: Option<Vec<FfWindow>>,
    #[serde(flatten)]
    root: FfWindow,
}

fn parse_session(bytes: &[u8]) -> Result<FfSession> {
    serde_json::from_slice(bytes)
        .map_err(|_| Failure::new("unreadable", "The saved session isn't valid JSON"))
}

/// The newest session store in a Firefox profile.
pub(crate) fn firefox_session_file(profile: &Path) -> Option<PathBuf> {
    [
        "sessionstore-backups/recovery.jsonlz4",
        "sessionstore.jsonlz4",
        "sessionstore-backups/previous.jsonlz4",
        "sessionstore.js",
    ]
    .into_iter()
    .filter_map(|name| {
        let p = profile.join(name);
        let modified: SystemTime = std::fs::metadata(&p).and_then(|m| m.modified()).ok()?;
        Some((p, modified))
    })
    .max_by_key(|(_, m)| *m)
    .map(|(p, _)| p)
}

fn firefox_session(profile: &Path) -> Result<FfSession> {
    let file = firefox_session_file(profile)
        .ok_or_else(|| Failure::new("notFound", "No Firefox session in this profile"))?;
    let mut bytes = read_bytes(&file)?;
    if file.extension().is_some_and(|e| e == "jsonlz4") {
        bytes = decompress_moz_lz4(&bytes)?;
    }
    parse_session(&bytes)
}

/// The tabs a Firefox profile last had open, with its tab groups.
pub fn firefox_tabs(profile: &Path, cancel: Cancel<'_>) -> Result<Value> {
    let data = firefox_session(profile)?;
    let mut tabs = Vec::new();
    let mut groups = Vec::new();
    for (win_idx, win) in data.windows.unwrap_or_default().into_iter().enumerate() {
        let selected = win.selected.unwrap_or(1) - 1;
        for (pos, tab) in win.tabs.into_iter().enumerate() {
            cancel.check()?;
            if tab.hidden || tab.zen_is_empty {
                continue;
            }
            let Some((url, title)) = tab.page() else {
                continue;
            };
            tabs.push(Tab {
                url,
                title,
                pinned: tab.pinned,
                active: pos as i64 == selected,
                window_index: win_idx,
                custom_title: None,
                group_id: tab.group_id,
                last_active: tab.last_accessed,
            });
        }
        for g in win.groups {
            if let Some(id) = g.id {
                groups.push(TabGroup {
                    id,
                    title: g.name,
                    color: g.color.unwrap_or_else(|| "grey".into()),
                    collapsed: g.collapsed,
                });
            }
        }
    }
    Ok(to_value(TabsPayload { tabs, groups }))
}

struct Row {
    folder_id: String,
    node: BookmarkNode,
    children: Vec<Row>,
}

fn add_row(
    rows: &mut Vec<Row>,
    node: BookmarkNode,
    path: &[String],
    folders: &BTreeMap<String, ZenFolder>,
) {
    let Some((first, rest)) = path.split_first() else {
        rows.push(Row {
            folder_id: String::new(),
            node,
            children: Vec::new(),
        });
        return;
    };
    let idx = match rows.iter().position(|r| r.folder_id == *first) {
        Some(i) => i,
        None => {
            let title = folders
                .get(first)
                .map(|f| f.name.as_str())
                .filter(|n| !n.is_empty())
                .unwrap_or("Folder");
            rows.push(Row {
                folder_id: first.clone(),
                node: BookmarkNode::folder(title),
                children: Vec::new(),
            });
            rows.len() - 1
        }
    };
    add_row(&mut rows[idx].children, node, rest, folders);
}

fn finish_rows(rows: Vec<Row>) -> Vec<BookmarkNode> {
    rows.into_iter()
        .map(|mut row| {
            if !row.folder_id.is_empty() {
                row.node.children = Some(finish_rows(row.children));
            }
            row.node
        })
        .collect()
}

fn zen_emoji(icon: &str) -> bool {
    !icon.is_empty()
        && icon.len() <= 32
        && icon.as_bytes()[0] >= 0x80
        && !icon.contains([':', '/', '.'])
}

fn zen_colors(space: &ZenSpace) -> Vec<String> {
    space
        .theme
        .iter()
        .flat_map(|t| &t.gradient_colors)
        .filter_map(|stop| match stop.c.as_ref()? {
            ZenColorVal::Hex(hex) if hex.starts_with('#') => Some(hex.clone()),
            ZenColorVal::Rgb(c) if c.len() >= 3 => Some(rgb_hex(
                (c[0] as i64 & 255) as u8,
                (c[1] as i64 & 255) as u8,
                (c[2] as i64 & 255) as u8,
            )),
            _ => None,
        })
        .collect()
}

fn zen_spaces_in(session: FfSession, profile_id: &str) -> Vec<Space> {
    let windows = session.windows.unwrap_or_else(|| vec![session.root]);
    let mut space_list = Vec::new();
    let mut folder_list = Vec::new();
    let mut tabs = Vec::new();
    for win in windows {
        if space_list.is_empty() && !win.spaces.is_empty() {
            space_list = win.spaces;
        }
        folder_list.extend(win.folders);
        tabs.extend(win.tabs);
    }
    let mut order = Vec::new();
    let mut spaces: BTreeMap<String, Space> = BTreeMap::new();
    let mut containers: BTreeMap<String, i64> = BTreeMap::new();
    for s in space_list {
        let Some(uuid) = s.uuid.as_deref() else {
            continue;
        };
        if spaces.contains_key(uuid) {
            continue;
        }
        let colors = zen_colors(&s);
        let color = colors.first().cloned();
        let emoji = zen_emoji(&s.icon).then(|| s.icon.clone());
        spaces.insert(
            uuid.to_owned(),
            Space {
                id: uuid.to_owned(),
                name: if s.name.is_empty() {
                    "Space".into()
                } else {
                    s.name
                },
                profile_id: profile_id.to_owned(),
                pinned: Vec::new(),
                tabs: Vec::new(),
                favorites: Some(Vec::new()),
                emoji,
                icon: None,
                color,
                colors: (!colors.is_empty()).then_some(colors),
            },
        );
        containers.insert(uuid.to_owned(), s.container_tab_id);
        order.push(uuid.to_owned());
    }
    if order.is_empty() {
        return Vec::new();
    }
    let folders: BTreeMap<String, ZenFolder> = folder_list
        .into_iter()
        .filter_map(|f| Some((f.id.clone()?, f)))
        .collect();
    let chain = |mut id: String| {
        let mut out = Vec::new();
        while let Some(folder) = folders
            .get(&id)
            .filter(|_| out.len() < 8 && !out.contains(&id))
        {
            out.insert(0, id.clone());
            let Some(parent) = &folder.parent_id else {
                break;
            };
            id = parent.clone();
        }
        out
    };
    let mut rows: BTreeMap<String, Vec<Row>> = BTreeMap::new();
    let mut essentials: Vec<(Tab, i64)> = Vec::new();
    for tab in tabs {
        if tab.zen_is_empty {
            continue;
        }
        let Some((url, title)) = tab.page() else {
            continue;
        };
        let item = Tab {
            url: url.clone(),
            title: title.clone(),
            pinned: tab.zen_essential,
            window_index: 0,
            active: false,
            custom_title: None,
            group_id: None,
            last_active: tab.last_accessed.filter(Value::is_number),
        };
        if tab.zen_essential {
            essentials.push((item, tab.user_context_id));
            continue;
        }
        let group = tab.group_id.unwrap_or_default();
        let space = tab
            .zen_workspace
            .filter(|id| spaces.contains_key(id))
            .or_else(|| {
                folders
                    .get(&group)
                    .and_then(|f| f.workspace_id.as_ref())
                    .filter(|id| spaces.contains_key(*id))
                    .cloned()
            })
            .unwrap_or_else(|| order[0].clone());
        if tab.pinned {
            let path = if group.is_empty() {
                Vec::new()
            } else {
                chain(group)
            };
            add_row(
                rows.entry(space).or_default(),
                BookmarkNode::url(title, url),
                &path,
                &folders,
            );
        } else {
            spaces.get_mut(&space).expect("known space").tabs.push(item);
        }
    }
    order
        .into_iter()
        .map(|uuid| {
            let mut space = spaces.remove(&uuid).expect("known space");
            space.pinned = finish_rows(rows.remove(&uuid).unwrap_or_default());
            let container = containers[&uuid];
            space.favorites = Some(
                essentials
                    .iter()
                    .filter(|(_, c)| *c == container)
                    .map(|(t, _)| t.clone())
                    .collect(),
            );
            space
        })
        .collect()
}

pub(crate) fn zen_spaces_list(profile: &Path, profile_id: &str) -> Result<Vec<Space>> {
    let sessions = profile.join("zen-sessions.jsonlz4");
    if sessions.exists() {
        let found = zen_spaces_in(
            parse_session(&decompress_moz_lz4(&read_bytes(&sessions)?)?)?,
            profile_id,
        );
        if !found.is_empty() {
            return Ok(found);
        }
    }
    match firefox_session(profile) {
        Ok(session) => Ok(zen_spaces_in(session, profile_id)),
        Err(f) if f.code == "notFound" => Ok(Vec::new()),
        Err(f) => Err(f),
    }
}

/// Zen's spaces (SpaceSuggestion), each with its pins, folders, open tabs and its container's essentials.
pub fn zen_spaces(profile: &Path, profile_id: &str) -> Result<Value> {
    zen_spaces_list(profile, profile_id).map(to_value)
}
