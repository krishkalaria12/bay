//! The bookmark dialogs (components/bookmarks/EditBookmarkDialog.tsx, BookmarkDialog.tsx, edit.ts, actions.ts): what
//! opens them, and what saving does. Add bookmark, New folder, Edit bookmark and Rename folder are one sheet; ⌘D's
//! "Bookmark added" panel and Bookmark All Tabs… another.

use bay_state::Browser;
use bay_state::model::Tab;
use bay_state::store::{BookmarkDraft, BookmarkNode};

use crate::bookmarks_page::bookmark_space_id;

#[derive(Clone, Debug, PartialEq)]
pub enum Dialog {
    /// The sheet: a bookmark or folder to edit, or one to add (into `parent_id` at `index`, else the bar's end).
    Editor {
        bookmark_id: Option<String>,
        folder: bool,
        space_id: String,
        parent_id: Option<String>,
        index: Option<usize>,
    },
    /// ⌘D: the page's bookmark, just added or found, to name and file.
    Page { bookmark_id: String },
    /// Bookmark All Tabs…: the window's pages, to save as a folder.
    AllTabs {
        space_id: String,
        tabs: Vec<(String, String)>,
    },
}

/// A dialog and the window it shows in.
#[derive(Clone, Debug, PartialEq)]
pub struct DialogRequest {
    pub window_id: String,
    pub dialog: Dialog,
}

/// The space whose roots hold the node (profileOfNode).
pub fn space_of_node(b: &Browser, id: &str) -> Option<String> {
    let mut node = b.bookmarks.nodes.get(id)?;
    for _ in 0..64 {
        match node.parent_id().and_then(|p| b.bookmarks.nodes.get(p)) {
            Some(parent) => node = parent,
            None => break,
        }
    }
    let root = node.id();
    b.bookmarks
        .roots
        .iter()
        .find(|(_, r)| r.bar == root || r.other == root)
        .map(|(space, _)| space.clone())
}

/// Opens the sheet on a bookmark or folder, or to add one (editBookmark). The space is the one named, else the node's,
/// else the default.
pub fn edit_bookmark(
    b: &Browser,
    id: Option<&str>,
    window_id: Option<&str>,
    space_id: Option<&str>,
    parent_id: Option<&str>,
    folder: bool,
) -> Option<DialogRequest> {
    let window_id = b.resolve_window_id(window_id)?;
    let node = match id {
        Some(id) => Some(b.bookmarks.nodes.get(id)?),
        None => None,
    };
    let space_id = space_id
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| id.and_then(|id| space_of_node(b, id)))
        .unwrap_or_else(|| {
            b.settings
                .str("defaultSpaceId")
                .unwrap_or("default")
                .to_owned()
        });
    Some(DialogRequest {
        window_id,
        dialog: Dialog::Editor {
            bookmark_id: id.map(str::to_owned),
            folder: node.map_or(folder, BookmarkNode::is_folder),
            space_id,
            parent_id: parent_id.map(str::to_owned),
            index: None,
        },
    })
}

/// The sheet's heading.
pub fn editor_heading(folder: bool, editing: bool) -> &'static str {
    match (folder, editing) {
        (true, true) => "Rename folder",
        (true, false) => "New folder",
        (false, true) => "Edit bookmark",
        (false, false) => "Add bookmark",
    }
}

fn is_under(b: &Browser, id: &str, roots: &[&str]) -> bool {
    let mut node = b.bookmarks.nodes.get(id);
    for _ in 0..64 {
        let Some(n) = node else {
            return false;
        };
        if roots.contains(&n.id()) {
            return true;
        }
        node = n.parent_id().and_then(|p| b.bookmarks.nodes.get(p));
    }
    false
}

/// The window, the page it shows and the space its bookmarks go to.
fn page_to_bookmark(b: &Browser, window_id: Option<&str>) -> Option<(String, Tab, String)> {
    let window_id = b.resolve_window_id(window_id)?;
    let tab = b
        .active_tab_id(&window_id, None)
        .and_then(|t| b.tabs.get(&t))
        .cloned()?;
    if tab.url.is_empty() {
        return None;
    }
    let space = bookmark_space_id(b, &window_id);
    Some((window_id, tab, space))
}

/// ⌘D (bookmarkTab): the page's bookmark in the window's space, added when it has none, and its panel.
pub fn bookmark_tab(b: &mut Browser, window_id: Option<&str>) -> Option<DialogRequest> {
    let (window_id, tab, space) = page_to_bookmark(b, window_id)?;
    let roots = b.bookmarks.roots.get(&space).cloned();
    let existing = roots.and_then(|r| {
        b.bookmarks
            .nodes
            .values()
            .find(|n| {
                matches!(n, BookmarkNode::Url { url, .. } if *url == tab.url)
                    && is_under(b, n.id(), &[&r.bar, &r.other])
            })
            .map(|n| n.id().to_owned())
    });
    let bookmark_id = match existing {
        Some(id) => id,
        None => {
            let title = [tab.custom_title.as_deref(), Some(tab.title.as_str())]
                .into_iter()
                .flatten()
                .find(|t| !t.is_empty())
                .unwrap_or(&tab.url)
                .to_owned();
            b.add_bookmark(&space, &tab.url, &title, tab.favicon.clone(), None, None)
        }
    };
    Some(DialogRequest {
        window_id,
        dialog: Dialog::Page { bookmark_id },
    })
}

/// Bookmark All Tabs… (bookmarkAllTabs): the window's web and file pages.
pub fn bookmark_all_tabs(b: &Browser, window_id: Option<&str>) -> Option<DialogRequest> {
    let window_id = b.resolve_window_id(window_id)?;
    let tabs: Vec<(String, String)> = b
        .view_tab_ids(&window_id, None)
        .iter()
        .filter_map(|t| b.tabs.get(t))
        .filter(|t| {
            ["http:", "https:", "file:"]
                .iter()
                .any(|s| t.url.starts_with(s))
        })
        .map(|t| {
            let title = [t.custom_title.as_deref(), Some(t.title.as_str())]
                .into_iter()
                .flatten()
                .find(|x| !x.is_empty())
                .unwrap_or(&t.url)
                .to_owned();
            (t.url.clone(), title)
        })
        .collect();
    if tabs.is_empty() {
        return None;
    }
    Some(DialogRequest {
        dialog: Dialog::AllTabs {
            space_id: bookmark_space_id(b, &window_id),
            tabs,
        },
        window_id,
    })
}

/// Add Bookmark to Folder (addBookmarkToFolder): the page into the folder, or into a new one with this title.
pub fn add_to_folder(
    b: &mut Browser,
    window_id: Option<&str>,
    folder: Option<&str>,
    new_title: Option<&str>,
) -> Option<String> {
    let (_, tab, space) = page_to_bookmark(b, window_id)?;
    let parent = match (folder, new_title) {
        (Some(folder), _) => folder.to_owned(),
        (None, Some(title)) if !title.trim().is_empty() => {
            b.add_bookmark_folder(&space, title.trim(), None, None)
        }
        _ => return None,
    };
    Some(b.add_bookmark(
        &space,
        &tab.url,
        &tab.title,
        tab.favicon.clone(),
        Some(&parent),
        None,
    ))
}

/// Whether the sheet can save: a folder needs a name, a bookmark an address.
pub fn editor_valid(b: &Browser, folder: bool, title: &str, url: &str) -> bool {
    if folder {
        !title.trim().is_empty()
    } else {
        !url.trim().is_empty() && !b.resolve_input(url).is_empty()
    }
}

/// Saves the sheet (EditBookmarkDialog save): the bookmark changed and moved, or the new one added. False when it
/// can't save yet.
pub fn save_editor(
    b: &mut Browser,
    dialog: &Dialog,
    title: &str,
    url: &str,
    parent: Option<&str>,
) -> bool {
    let Dialog::Editor {
        bookmark_id,
        folder,
        space_id,
        index,
        ..
    } = dialog
    else {
        return false;
    };
    if !editor_valid(b, *folder, title, url) {
        return false;
    }
    let title = title.trim();
    let resolved = if *folder {
        String::new()
    } else {
        b.resolve_input(url)
    };
    match bookmark_id
        .as_ref()
        .and_then(|id| b.bookmarks.nodes.get(id).cloned())
    {
        Some(node) => {
            let id = node.id().to_owned();
            if *folder {
                b.update_bookmark(&id, Some(title.to_owned()), None, None);
            } else {
                b.update_bookmark(&id, Some(title.to_owned()), Some(resolved), None);
            }
            if let Some(parent) = parent.filter(|p| Some(*p) != node.parent_id()) {
                b.move_bookmark(&id, parent, None);
            }
        }
        None if *folder => {
            b.add_bookmark_folder(space_id, title, parent, *index);
        }
        None => {
            let shown = if title.is_empty() {
                resolved.as_str()
            } else {
                title
            };
            let shown = shown.to_owned();
            b.add_bookmark(space_id, &resolved, &shown, None, parent, *index);
        }
    }
    true
}

/// Done on ⌘D's panel or Bookmark All Tabs… (BookmarkDialog done): the bookmark renamed and filed, or the tabs saved
/// as a folder ("Tabs" when unnamed).
pub fn finish_panel(b: &mut Browser, dialog: &Dialog, name: &str, folder: Option<&str>) {
    match dialog {
        Dialog::Page { bookmark_id } => {
            let Some(node) = b.bookmarks.nodes.get(bookmark_id).cloned() else {
                return;
            };
            let title = match &node {
                BookmarkNode::Url { title, .. } | BookmarkNode::Folder { title, .. } => {
                    title.clone()
                }
            };
            if !name.trim().is_empty() && name != title {
                b.update_bookmark(bookmark_id, Some(name.trim().to_owned()), None, None);
            }
            if let Some(folder) = folder.filter(|f| Some(*f) != node.parent_id()) {
                b.move_bookmark(bookmark_id, folder, None);
            }
        }
        Dialog::AllTabs { space_id, tabs } => {
            let title = if name.trim().is_empty() {
                "Tabs"
            } else {
                name.trim()
            };
            let draft = BookmarkDraft {
                title: title.to_owned(),
                children: Some(
                    tabs.iter()
                        .map(|(url, title)| BookmarkDraft {
                            title: title.clone(),
                            url: Some(url.clone()),
                            ..Default::default()
                        })
                        .collect(),
                ),
                ..Default::default()
            };
            b.add_bookmark_tree(space_id, &[draft], folder, None);
        }
        Dialog::Editor { .. } => {}
    }
}
