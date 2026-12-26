//! The Bookmarks page (components/pages/BookmarksPage.tsx, bookmarks/FolderTree.tsx): the folder tree beside the
//! open folder's rows (or every match for a search), picking rows as Finder does, and where a dragged row lands.

use std::collections::HashSet;

use bay_state::Browser;
use bay_state::store::{BookmarkNode, Bookmarks, Roots};

use crate::history_page::CompiledQuery;

/// The space whose bookmarks a window shows (bookmarkSpaceId): a private window shows the default space's.
pub fn bookmark_space_id(b: &Browser, window_id: &str) -> String {
    match b.windows.get(window_id) {
        Some(w) if !w.incognito => w.space_id.clone(),
        _ => b
            .settings
            .str("defaultSpaceId")
            .unwrap_or("default")
            .to_owned(),
    }
}

/// A folder in the tree: its depth, and whether it holds folders (its chevron).
#[derive(Clone, Debug, PartialEq)]
pub struct FolderRow {
    pub id: String,
    pub title: String,
    pub depth: usize,
    pub has_children: bool,
}

/// What a key in the tree of folders does, by the row's place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FolderStep {
    Choose(usize),
    Toggle(usize),
}

/// Where a key goes from the row at `at`; `rows` is each one's depth and whether it's open, if it has folders in it.
pub fn folder_step(
    key: &str,
    at: Option<usize>,
    rows: &[(usize, Option<bool>)],
) -> Option<FolderStep> {
    let last = rows.len().checked_sub(1)?;
    let Some(at) = at else {
        return matches!(key, "down" | "up" | "home" | "end").then_some(FolderStep::Choose(0));
    };
    let (depth, open) = rows[at];
    let to = match key {
        "down" => (at + 1).min(last),
        "up" => at.saturating_sub(1),
        "home" => 0,
        "end" => last,
        "right" => match open {
            Some(false) => return Some(FolderStep::Toggle(at)),
            Some(true) => (at + 1).min(last),
            None => return None,
        },
        "left" if open == Some(true) => return Some(FolderStep::Toggle(at)),
        "left" => rows[..at].iter().rposition(|(above, _)| *above < depth)?,
        _ => return None,
    };
    Some(FolderStep::Choose(to))
}

/// The tree's rows: the bar and the other folder, and the folders inside those expanded.
pub fn folder_rows(b: &Bookmarks, roots: &Roots, expanded: &HashSet<String>) -> Vec<FolderRow> {
    fn walk(
        b: &Bookmarks,
        id: &str,
        depth: usize,
        expanded: &HashSet<String>,
        out: &mut Vec<FolderRow>,
    ) {
        let Some(BookmarkNode::Folder {
            title, children, ..
        }) = b.nodes.get(id)
        else {
            return;
        };
        let has_children = children
            .iter()
            .any(|c| b.nodes.get(c).is_some_and(BookmarkNode::is_folder));
        out.push(FolderRow {
            id: id.to_owned(),
            title: title.clone(),
            depth,
            has_children,
        });
        if has_children && expanded.contains(id) {
            for c in children {
                if b.nodes.get(c).is_some_and(BookmarkNode::is_folder) {
                    walk(b, c, depth + 1, expanded, out);
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(b, &roots.bar, 0, expanded, &mut out);
    walk(b, &roots.other, 0, expanded, &mut out);
    out
}

/// The folders the tree opens with: the roots, and those above the folder shown.
pub fn expanded_for(b: &Bookmarks, roots: &Roots, shown: Option<&str>) -> HashSet<String> {
    let mut open: HashSet<String> = [roots.bar.clone(), roots.other.clone()].into();
    if let Some(shown) = shown {
        open.extend(b.ancestors(shown).into_iter().map(|a| a.id().to_owned()));
    }
    open
}

fn matching_links_and_folders(
    b: &Bookmarks,
    folder: &str,
    compiled: &CompiledQuery,
    out: &mut Vec<String>,
) {
    let Some(BookmarkNode::Folder { children, .. }) = b.nodes.get(folder) else {
        return;
    };
    for id in children {
        let Some(node) = b.nodes.get(id) else {
            continue;
        };
        let matched = match node {
            BookmarkNode::Url { title, url, .. } => compiled.matches(&[title, url]),
            BookmarkNode::Folder { title, .. } => compiled.matches(&[title]),
        };
        if matched {
            out.push(id.clone());
        }
        if node.is_folder() {
            matching_links_and_folders(b, id, compiled, out);
        }
    }
}

/// The rows: every bookmark and folder that matches the search, else the folder's own.
pub fn list_ids(b: &Bookmarks, roots: &Roots, folder: Option<&str>, query: &str) -> Vec<String> {
    let compiled = CompiledQuery::new(query);
    if !compiled.is_empty() {
        let mut out = Vec::new();
        matching_links_and_folders(b, &roots.bar, &compiled, &mut out);
        matching_links_and_folders(b, &roots.other, &compiled, &mut out);
        return out;
    }
    folder
        .and_then(|f| b.nodes.get(f))
        .map(|f| f.children().to_vec())
        .unwrap_or_default()
}

/// Where a search result is: its folders from the top, "Bookmarks Bar › Work".
pub fn path_label(b: &Bookmarks, id: &str) -> String {
    let mut titles: Vec<&str> = b
        .ancestors(id)
        .into_iter()
        .filter_map(|a| match a {
            BookmarkNode::Folder { title, .. } => Some(title.as_str()),
            BookmarkNode::Url { .. } => None,
        })
        .collect();
    titles.reverse();
    titles.join(" \u{203a} ")
}

/// A click on a row (select): ⇧ takes the rows from the anchor to it, ⌘ adds or drops it, else it alone.
pub fn select(
    ids: &[String],
    selected: &mut Vec<String>,
    anchor: &mut Option<String>,
    id: &str,
    command: bool,
    shift: bool,
) {
    if shift
        && let Some(from) = anchor
            .as_ref()
            .and_then(|a| ids.iter().position(|x| x == a))
        && let Some(to) = ids.iter().position(|x| x == id)
    {
        *selected = ids[from.min(to)..=from.max(to)].to_vec();
        return;
    }
    *anchor = Some(id.to_owned());
    if command {
        if let Some(at) = selected.iter().position(|x| x == id) {
            selected.remove(at);
        } else {
            selected.push(id.to_owned());
        }
    } else {
        *selected = vec![id.to_owned()];
    }
}

/// The rows a drag takes: the picked rows in the list's order when it starts on one of them, else the row alone.
pub fn dragged(ids: &[String], selected: &[String], id: &str) -> Vec<String> {
    if selected.len() > 8 {
        let picked: HashSet<&str> = selected.iter().map(String::as_str).collect();
        if !picked.contains(id) {
            return vec![id.to_owned()];
        }
        return ids
            .iter()
            .filter(|x| picked.contains(x.as_str()))
            .cloned()
            .collect();
    }
    if selected.iter().any(|s| s == id) {
        ids.iter()
            .filter(|x| selected.contains(x))
            .cloned()
            .collect()
    } else {
        vec![id.to_owned()]
    }
}

/// What the pointer is over while dragging: a folder in the tree, or a row (`fraction` down its height).
#[derive(Clone, Debug, PartialEq)]
pub enum DropOver {
    Folder(String),
    Row {
        id: String,
        index: usize,
        folder: bool,
        fraction: f32,
    },
}

/// Where the dragged rows would land: into a folder, or at a place in the folder shown.
#[derive(Clone, Debug, PartialEq)]
pub enum Drop {
    Into(String),
    At { parent: String, index: usize },
}

/// The landing for a drag over `over` (dropFor): a folder's middle takes the rows in; a row's top or bottom half puts
/// them before or after it, except in search results (no order to keep).
pub fn drop_for(
    over: &DropOver,
    moving: &[String],
    folder: Option<&str>,
    searching: bool,
) -> Option<Drop> {
    let folder = folder?;
    match over {
        DropOver::Folder(id) => (!moving.contains(id)).then(|| Drop::Into(id.clone())),
        DropOver::Row {
            id,
            index,
            folder: is_folder,
            fraction,
        } => {
            if *is_folder && *fraction > 0.25 && *fraction < 0.75 && !moving.contains(id) {
                return Some(Drop::Into(id.clone()));
            }
            if searching {
                return None;
            }
            Some(Drop::At {
                parent: folder.to_owned(),
                index: if *fraction < 0.5 { *index } else { index + 1 },
            })
        }
    }
}

/// The drop made (onDragEnd): the rows go into the folder, or to the place in their order. Each goes before the first
/// row there that isn't moving (onDragEnd placed each by index, which scrambled rows dragged down from above it).
pub fn apply_drop(b: &mut Browser, drop: &Drop, moving: &[String], ids: &[String]) {
    match drop {
        Drop::Into(folder) => {
            for id in moving {
                b.move_bookmark(id, folder, None);
            }
        }
        Drop::At { parent, index } => {
            let before = if moving.len() > 8 {
                let moving_set: HashSet<&str> = moving.iter().map(String::as_str).collect();
                ids.iter()
                    .skip(*index)
                    .find(|id| !moving_set.contains(id.as_str()))
                    .cloned()
            } else {
                ids.iter()
                    .skip(*index)
                    .find(|id| !moving.contains(id))
                    .cloned()
            };
            for id in moving {
                let at = before.as_ref().and_then(|anchor| {
                    b.bookmarks.nodes.get(parent).and_then(|p| {
                        p.children()
                            .iter()
                            .filter(|c| *c != id)
                            .position(|c| c == anchor)
                    })
                });
                b.move_bookmark(id, parent, at);
            }
        }
    }
}
