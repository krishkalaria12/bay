//! The bookmarks bar (bookmarks/BookmarksBar.tsx): when it shows over a tab, what ⇧⌘B makes of the setting, and the
//! folder menus it opens.

use bay_state::Browser;
use bay_state::store::{BookmarkNode, Bookmarks, is_incognito_space};
use serde_json::json;

use crate::bookmarks_page::bookmark_space_id;

/// The setting's modes (settings.bookmarksBar).
pub const MODES: [&str; 3] = ["always", "newTab", "never"];

/// Whether the bar shows over the tab (useBookmarksBarShown): always, or on a blank tab for "newTab", never in a
/// private space.
pub fn shown(b: &Browser, tab_id: &str) -> bool {
    let Some(tab) = b.tabs.get(tab_id) else {
        return false;
    };
    if is_incognito_space(&tab.space_id) {
        return false;
    }
    match b.settings.str("bookmarksBar").unwrap_or("never") {
        "always" => true,
        "newTab" => tab.url.is_empty(),
        _ => false,
    }
}

/// Sets the bar's mode; anything but the three modes is ignored.
pub fn set_mode(b: &mut Browser, mode: &str) {
    if MODES.contains(&mode) {
        b.update_settings([("bookmarksBar".to_owned(), json!(mode))]);
    }
}

/// ⇧⌘B (toggleBookmarksBar): hides the bar when the window's tab shows it, else shows it always.
pub fn toggle(b: &mut Browser, window_id: &str) {
    let showing = b
        .active_tab_id(window_id, None)
        .is_some_and(|tab| shown(b, &tab));
    set_mode(b, if showing { "never" } else { "always" });
}

/// The bar's folder and the space's other bookmarks, for the window's space.
pub struct BarRoots {
    pub space_id: String,
    pub bar: Option<String>,
    pub other: Option<String>,
}

pub fn roots(b: &Browser, window_id: &str) -> BarRoots {
    let space_id = bookmark_space_id(b, window_id);
    let roots = b.bookmarks.roots.get(&space_id);
    BarRoots {
        bar: roots.map(|r| r.bar.clone()),
        other: roots.map(|r| r.other.clone()),
        space_id,
    }
}

/// A folder's menu entry, as its items' ids say what they do: `open:<id>`, `openAll:<folder>`,
/// `openAllWindow:<folder>` and `openAllIncognito:<folder>`.
#[derive(Clone, Debug, PartialEq)]
pub enum FolderEntry {
    Link {
        id: String,
        title: String,
    },
    Folder {
        id: String,
        title: String,
        children: Vec<FolderEntry>,
    },
    Empty,
    Separator,
    Action {
        id: String,
        title: String,
    },
}

const MENU_DEPTH: usize = 8;

/// The entries for `ids` (openFolderMenu's build): their links and folders, then a folder's Open All choices.
pub fn folder_entries(b: &Bookmarks, ids: &[String], parent: Option<&str>) -> Vec<FolderEntry> {
    entries(b, ids, parent, 0)
}

fn entries(b: &Bookmarks, ids: &[String], parent: Option<&str>, depth: usize) -> Vec<FolderEntry> {
    let mut out: Vec<FolderEntry> = ids
        .iter()
        .filter_map(|id| b.nodes.get(id))
        .map(|node| match node {
            BookmarkNode::Url { id, title, url, .. } => FolderEntry::Link {
                id: id.clone(),
                title: if title.is_empty() { url } else { title }.clone(),
            },
            BookmarkNode::Folder {
                id,
                title,
                children,
                ..
            } => FolderEntry::Folder {
                id: id.clone(),
                title: title.clone(),
                children: if depth < MENU_DEPTH {
                    entries(b, children, Some(id), depth + 1)
                } else {
                    Vec::new()
                },
            },
        })
        .collect();
    if out.is_empty() {
        out.push(FolderEntry::Empty);
    }
    let links = parent.map_or(0, |p| b.folder_links(p).len());
    if let (Some(parent), true) = (parent, links > 0) {
        out.extend([
            FolderEntry::Separator,
            FolderEntry::Action {
                id: format!("openAll:{parent}"),
                title: format!("Open All ({links})"),
            },
            FolderEntry::Action {
                id: format!("openAllWindow:{parent}"),
                title: "Open All in New Window".to_owned(),
            },
            FolderEntry::Action {
                id: format!("openAllIncognito:{parent}"),
                title: "Open All in Incognito Window".to_owned(),
            },
        ]);
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use bay_state::store::{CreateWindow, NewTab, resolve_typed};

    /// A window whose active tab, the last one returned, shows `url`.
    pub(crate) fn browser(url: &str) -> (Browser, String, String) {
        let mut b = Browser::new(resolve_typed, crate::clock::now_ms);
        let w = b.create_window(CreateWindow::default());
        let tab = b.new_tab(
            &w,
            NewTab {
                url: Some(url.into()),
                ..Default::default()
            },
        );
        assert_eq!(b.active_tab_id(&w, None), tab);
        (b, w, tab.expect("a tab"))
    }

    #[test]
    fn shows_by_mode_and_toggles() {
        let (mut b, w, tab) = browser("");
        assert!(!shown(&b, &tab));
        set_mode(&mut b, "newTab");
        assert!(shown(&b, &tab));
        toggle(&mut b, &w);
        assert_eq!(b.settings.str("bookmarksBar"), Some("never"));
        toggle(&mut b, &w);
        assert_eq!(b.settings.str("bookmarksBar"), Some("always"));
        set_mode(&mut b, "sometimes");
        assert_eq!(b.settings.str("bookmarksBar"), Some("always"));

        let (mut b, _, tab) = browser("https://example.com/");
        set_mode(&mut b, "newTab");
        assert!(!shown(&b, &tab));
    }

    #[test]
    fn folder_entries_offer_open_all_only_with_links() {
        let (mut b, w, _) = browser("");
        let space = bookmark_space_id(&b, &w);
        let folder = b.add_bookmark_folder(&space, "Reading", None, None);
        assert_eq!(
            roots(&b, &w).bar.as_deref(),
            b.bookmarks.nodes[&folder].parent_id()
        );
        assert_eq!(
            folder_entries(&b.bookmarks, std::slice::from_ref(&folder), None),
            [FolderEntry::Folder {
                id: folder.clone(),
                title: "Reading".to_owned(),
                children: vec![FolderEntry::Empty],
            }]
        );
        let link = b.add_bookmark(
            &space,
            "https://example.com/",
            "",
            None,
            Some(&folder),
            None,
        );
        let entries = folder_entries(&b.bookmarks, std::slice::from_ref(&link), Some(&folder));
        assert_eq!(
            entries[0],
            FolderEntry::Link {
                id: link,
                title: "https://example.com/".to_owned(),
            }
        );
        assert!(entries.contains(&FolderEntry::Action {
            id: format!("openAll:{folder}"),
            title: "Open All (1)".to_owned(),
        }));
    }
}
