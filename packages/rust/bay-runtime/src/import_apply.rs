//! An import's data into the store (components/import/apply.ts and commands.ts, runtime/importCommands.ts): the other
//! browser's bookmarks under the bar and Other Bookmarks, its history, its tabs (grouped as "Imported"), and Arc's and
//! Zen's spaces with their pins and folders. Bookmarks reach Chrome through the store's bookmark sync, history through
//! its ImportHistory effect.

use bay_state::Browser;
use bay_state::store::{BookmarkDraft, HistoryRow, NewTab};
use serde_json::{Value, json};

use crate::import_flow::{Counts, profile_color_for};

/// An over-long title is cut to this (IMPORT_TITLE_CHARS).
pub const TITLE_CHARS: usize = 4096;
/// Arc's folders deeper than this fold into the fifth level.
const MAX_FOLDER_LEVEL: usize = 5;

fn text<'a>(node: &'a Value, key: &str) -> &'a str {
    node.get(key).and_then(Value::as_str).unwrap_or("")
}

fn children(node: &Value) -> &[Value] {
    node.get("children")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn is_url(node: &Value) -> bool {
    text(node, "type") == "url"
}

fn cut(title: &str) -> String {
    title.chars().take(TITLE_CHARS).collect()
}

/// A whole, non-negative time, else none.
fn whole_time(value: Option<&Value>) -> Option<f64> {
    let t = value?.as_f64()?.round();
    (t.is_finite() && t >= 0.).then_some(t)
}

/// An export's top level: its toolbar's contents go to the bar, the rest (its "other" folder opened up) to Other.
pub fn split_imported_roots(children: &[Value]) -> (Vec<Value>, Vec<Value>) {
    let role = |c: &Value| c.get("role").and_then(Value::as_str).map(str::to_owned);
    let toolbar = children
        .iter()
        .filter(|c| role(c).as_deref() == Some("toolbar"))
        .flat_map(|c| self::children(c).to_vec())
        .collect();
    let other = children
        .iter()
        .filter(|c| role(c).as_deref() != Some("toolbar"))
        .flat_map(|c| {
            let r = role(c);
            if !is_url(c) && (r.is_none() || r.as_deref() == Some("other")) {
                self::children(c).to_vec()
            } else {
                vec![c.clone()]
            }
        })
        .collect();
    (toolbar, other)
}

fn draft(node: &Value) -> BookmarkDraft {
    let added_at = whole_time(node.get("dateAdded"));
    if is_url(node) {
        let url = text(node, "url");
        let title = text(node, "title");
        BookmarkDraft {
            title: cut(if title.is_empty() { url } else { title }),
            url: Some(url.to_owned()),
            added_at,
            children: None,
        }
    } else {
        BookmarkDraft {
            title: cut(text(node, "title")),
            url: None,
            added_at,
            children: Some(children(node).iter().map(draft).collect()),
        }
    }
}

fn link_count(nodes: &[Value]) -> usize {
    nodes
        .iter()
        .map(|n| {
            if is_url(n) {
                1
            } else {
                link_count(children(n))
            }
        })
        .sum()
}

/// The import's bookmarks into the space: straight into an empty bar or Other Bookmarks, else in an "Imported from
/// <browser>" folder there. How many links came.
pub fn import_bookmarks(
    b: &mut Browser,
    space_id: &str,
    root: &Value,
    browser_name: &str,
) -> usize {
    let top = children(root);
    if top.is_empty() || bay_state::store::is_incognito_space(space_id) {
        return 0;
    }
    b.add_bookmark_tree(space_id, &[], None, None);
    let Some(roots) = b.bookmarks.roots.get(space_id).cloned() else {
        return 0;
    };
    let (toolbar, other) = split_imported_roots(top);
    let title = format!("Imported from {browser_name}");
    for (nodes, parent) in [(&toolbar, &roots.bar), (&other, &roots.other)] {
        if nodes.is_empty() {
            continue;
        }
        let empty = b
            .bookmarks
            .nodes
            .get(parent)
            .is_some_and(|n| n.is_folder() && n.children().is_empty());
        let drafts: Vec<BookmarkDraft> = nodes.iter().map(draft).collect();
        let drafts = if empty {
            drafts
        } else {
            vec![BookmarkDraft {
                title: title.clone(),
                url: None,
                added_at: None,
                children: Some(drafts),
            }]
        };
        b.add_bookmark_tree(space_id, &drafts, Some(parent), None);
    }
    link_count(&toolbar) + link_count(&other)
}

/// The visits the space's history didn't have; how many came.
pub fn import_history(b: &mut Browser, space_id: &str, entries: &[Value]) -> usize {
    let rows: Vec<HistoryRow> = entries
        .iter()
        .map(|e| HistoryRow {
            url: text(e, "url").to_owned(),
            title: cut(text(e, "title")),
            visits: whole_time(e.get("visits")).unwrap_or(1.),
            last_visit: whole_time(e.get("lastVisit")).unwrap_or(0.),
        })
        .collect();
    if rows.is_empty() {
        return 0;
    }
    b.import_history(space_id, &rows)
}

/// A tab to open: its address, title, whether it's pinned, and the name the browser gave it.
#[derive(Clone, Debug, PartialEq)]
pub struct TabDraft {
    pub url: String,
    pub title: String,
    pub pinned: bool,
    pub custom_title: Option<String>,
}

impl TabDraft {
    fn of(tab: &Value) -> Self {
        Self {
            url: text(tab, "url").to_owned(),
            title: text(tab, "title").to_owned(),
            pinned: tab.get("pinned").and_then(Value::as_bool).unwrap_or(false),
            custom_title: tab
                .get("customTitle")
                .and_then(Value::as_str)
                .map(str::to_owned),
        }
    }

    /// Web and file pages only.
    pub fn usable(&self) -> bool {
        ["http:", "https:", "file:"]
            .iter()
            .any(|scheme| self.url.starts_with(scheme))
    }
}

/// The most recently focused regular window (not private, not Little Bay), which imported tabs open in.
pub fn regular_window_id(b: &Browser) -> Option<String> {
    let regular = |id: &String| {
        b.windows
            .get(id)
            .is_some_and(|w| !w.incognito && !w.is_small())
    };
    b.ui.focus_order
        .iter()
        .find(|id| regular(id))
        .or_else(|| b.window_order.iter().find(|id| regular(id)))
        .cloned()
}

fn window_for(b: &mut Browser, space_id: &str) -> String {
    regular_window_id(b).unwrap_or_else(|| {
        b.create_window(bay_state::store::CreateWindow {
            space_id: Some(space_id.to_owned()),
            background: true,
            ..Default::default()
        })
    })
}

/// Opens the tabs in the space behind what the window shows, unpinned ones one after another, none loading until it's
/// shown; their ids, in order.
fn open_tabs(b: &mut Browser, space_id: &str, tabs: &[TabDraft]) -> Vec<Option<String>> {
    let window_id = window_for(b, space_id);
    let mut last: Option<String> = None;
    tabs.iter()
        .map(|t| {
            let index = last
                .as_ref()
                .filter(|_| !t.pinned)
                .and_then(|after| {
                    let tab = b.tabs.get(after)?;
                    let key = b.tab_list_key(tab);
                    b.list_ids(&key).iter().position(|id| id == after)
                })
                .map(|at| at + 1);
            let snapshot = serde_json::from_value(json!({
                "url": t.url, "title": t.title, "pinned": t.pinned, "customTitle": t.custom_title, "spaceId": space_id,
            }))
            .ok();
            let id = b.new_tab(
                &window_id,
                NewTab {
                    url: Some(t.url.clone()),
                    background: true,
                    space_id: Some(space_id.to_owned()),
                    pinned: Some(t.pinned),
                    snapshot,
                    index,
                    ..Default::default()
                },
            );
            if let Some(tab) = id.as_ref().and_then(|id| b.tabs.get_mut(id)) {
                tab.navigation = None;
            }
            if !t.pinned && id.is_some() {
                last.clone_from(&id);
            }
            id
        })
        .collect()
}

/// Opens the usable tabs, the unpinned ones grouped under `group`; how many were asked for.
pub fn import_tabs(
    b: &mut Browser,
    space_id: &str,
    tabs: &[TabDraft],
    group: Option<&str>,
) -> usize {
    let fresh: Vec<TabDraft> = tabs.iter().filter(|t| t.usable()).cloned().collect();
    if fresh.is_empty() {
        return 0;
    }
    let ids = open_tabs(b, space_id, &fresh);
    let unpinned: Vec<String> = ids
        .iter()
        .zip(&fresh)
        .filter(|(_, t)| !t.pinned)
        .filter_map(|(id, _)| id.clone())
        .collect();
    if let Some(name) = group
        && !unpinned.is_empty()
    {
        b.create_group(&unpinned, Some(name), None, None);
    }
    fresh.len()
}

/// A folder of Arc's pins: its name, its parent's index, and the tabs it holds (start..end of the plan's tabs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedFolder {
    pub name: String,
    pub parent: Option<usize>,
    pub start: usize,
    pub end: usize,
}

/// Arc's pins as tabs in order and the folders over them, past the fifth level folded in (planArcSpace).
pub fn plan_arc_space(pinned: &[Value]) -> (Vec<TabDraft>, Vec<PlannedFolder>) {
    fn visit(
        node: &Value,
        parent: Option<usize>,
        depth: usize,
        tabs: &mut Vec<TabDraft>,
        folders: &mut Vec<PlannedFolder>,
    ) {
        if is_url(node) {
            let page_title = node.get("pageTitle").and_then(Value::as_str);
            let tab = TabDraft {
                url: text(node, "url").to_owned(),
                title: page_title.unwrap_or(text(node, "title")).to_owned(),
                pinned: false,
                custom_title: page_title.map(|_| text(node, "title").to_owned()),
            };
            if tab.usable() {
                tabs.push(tab);
            }
            return;
        }
        let mut parent = parent;
        let mut mine = None;
        if depth < MAX_FOLDER_LEVEL {
            folders.push(PlannedFolder {
                name: text(node, "title").to_owned(),
                parent,
                start: tabs.len(),
                end: tabs.len(),
            });
            mine = Some(folders.len() - 1);
            parent = mine;
        }
        for child in children(node) {
            visit(
                child,
                parent,
                (depth + 1).min(MAX_FOLDER_LEVEL),
                tabs,
                folders,
            );
        }
        if let Some(at) = mine {
            folders[at].end = tabs.len();
        }
    }
    let (mut tabs, mut folders) = (Vec::new(), Vec::new());
    for node in pinned {
        visit(node, None, 0, &mut tabs, &mut folders);
    }
    (tabs, folders)
}

/// An Arc or Zen space's pins (as pinned rows, in their folders) and its tabs (grouped as "Imported"); how many tabs.
pub fn import_arc_space(b: &mut Browser, space_id: &str, space: &Value) -> usize {
    let pinned = space
        .get("pinned")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let (tabs, folders) = plan_arc_space(pinned);
    let ids = open_tabs(b, space_id, &tabs);
    let rows: Vec<String> = ids.iter().flatten().cloned().collect();
    if !rows.is_empty() {
        b.pin_rows(&rows, true);
    }
    let window_id = rows
        .first()
        .and_then(|id| b.tabs.get(id))
        .map(|t| t.window_id.clone())
        .unwrap_or_else(|| window_for(b, space_id));
    let mut folder_ids: Vec<Option<String>> = Vec::new();
    for folder in &folders {
        let tab_ids: Vec<String> = ids[folder.start..folder.end]
            .iter()
            .flatten()
            .cloned()
            .collect();
        let before = if tab_ids.is_empty() {
            ids[folder.end..].iter().flatten().next().cloned()
        } else {
            None
        };
        let parent = folder
            .parent
            .and_then(|p| folder_ids.get(p).cloned().flatten());
        folder_ids.push(b.new_pinned_folder(
            &window_id,
            &tab_ids,
            &folder.name,
            parent.as_deref(),
            Some(space_id),
            before.as_deref(),
        ));
    }
    let open: Vec<TabDraft> = space
        .get("tabs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|t| TabDraft {
            pinned: false,
            ..TabDraft::of(t)
        })
        .collect();
    rows.len() + import_tabs(b, space_id, &open, Some("Imported"))
}

/// A result's tabs as drafts, each pinned as `pinned` says, else as it was.
pub fn tabs_of(value: Option<&Value>, pinned: Option<bool>) -> Vec<TabDraft> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|t| {
            let tab = TabDraft::of(t);
            TabDraft {
                pinned: pinned.unwrap_or(tab.pinned),
                ..tab
            }
        })
        .collect()
}

/// One profile's result into the space (applyResult): bookmarks, history, its open tabs (unless it brings spaces),
/// and its favorites as pinned tabs.
pub fn apply_result(b: &mut Browser, space_id: &str, result: &Value, browser_name: &str) -> Counts {
    let mut counts = Counts::default();
    if let Some(root) = result.get("bookmarks") {
        counts.bookmarks += import_bookmarks(b, space_id, root, browser_name);
    }
    if let Some(entries) = result.get("history").and_then(Value::as_array) {
        counts.history += import_history(b, space_id, entries);
    }
    let has_spaces = result
        .get("spaces")
        .and_then(Value::as_array)
        .is_some_and(|s| !s.is_empty());
    if !has_spaces {
        counts.tabs += import_tabs(
            b,
            space_id,
            &tabs_of(result.get("tabs"), None),
            Some("Imported"),
        );
    }
    counts.tabs += import_tabs(
        b,
        space_id,
        &tabs_of(result.get("favorites"), Some(true)),
        None,
    );
    counts
}

/// A space's result into the space made for it (applySpacedProfile's per destination): the profile's shared data, the
/// space's pins and tabs, and its own favorites (Zen's essentials).
pub fn apply_space(
    b: &mut Browser,
    space_id: &str,
    result: &Value,
    space: &Value,
    browser_name: &str,
) -> Counts {
    let mut counts = apply_result(b, space_id, result, browser_name);
    counts.tabs += import_arc_space(b, space_id, space);
    counts.tabs += import_tabs(
        b,
        space_id,
        &tabs_of(space.get("favorites"), Some(true)),
        None,
    );
    counts
}

/// Where a profile's or space's data goes: the first into `target`, each other into a new space named for it, its
/// colour the nearest space colour and its emoji its icon.
pub fn destination(
    b: &mut Browser,
    index: usize,
    target: &str,
    name: &str,
    color: Option<&str>,
    emoji: Option<&str>,
) -> String {
    if index == 0 && b.spaces.contains_key(target) {
        return target.to_owned();
    }
    b.create_space(name, profile_color_for(color), None, emoji, None)
}
