//! The menu bar's lists (lib/shellBridge.ts menuState, sidebarCommands.ts): History's recently closed tabs, windows
//! and groups, and Bookmarks' recent bookmarks, folders and trees for the window's space.

use bay_state::Browser;
use bay_state::store::{BookmarkNode, Bookmarks, is_incognito_space};

use crate::bookmarks_page::bookmark_space_id;
use crate::history_page::host_label;

/// A bookmark in a menu: a link (`url`) or a folder (`children`).
#[derive(Clone, Debug, PartialEq)]
pub struct MenuBookmark {
    pub id: String,
    pub title: String,
    pub url: Option<String>,
    pub children: Option<Vec<MenuBookmark>>,
}

/// Bookmarks' lists: the folders a page can be added to, the newest five, and both roots' trees.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BookmarkMenus {
    pub folders: Vec<(String, String)>,
    pub recent: Vec<MenuBookmark>,
    pub bar: Vec<MenuBookmark>,
    pub other: Vec<MenuBookmark>,
}

/// The ten most recently closed tabs (not private ones) and windows, newest first: (entry id, title).
pub fn recently_closed(b: &Browser) -> Vec<(String, String)> {
    enum Entry<'a> {
        Tab(&'a bay_state::model::TabSnapshot),
        Window(usize),
    }
    // Sort references first. Only the visible ten need titles and URL parsing.
    let mut closed: Vec<_> = b
        .closed_tabs
        .iter()
        .filter(|c| !is_incognito_space(&c.tab.space_id))
        .map(|c| (c.closed_at.0, &c.id, Entry::Tab(&c.tab)))
        .chain(
            b.closed_windows
                .iter()
                .map(|c| (c.closed_at.0, &c.id, Entry::Window(c.tabs.len()))),
        )
        .collect();
    closed.sort_by(|a, b| b.0.total_cmp(&a.0));
    closed
        .into_iter()
        .take(10)
        .map(|(_, id, entry)| {
            let title = match entry {
                Entry::Tab(tab) if !tab.title.is_empty() => tab.title.clone(),
                Entry::Tab(tab) if tab.url.is_empty() => "New Tab".to_owned(),
                Entry::Tab(tab) => host_label(&tab.url),
                Entry::Window(1) => "Window (1 Tab)".to_owned(),
                Entry::Window(n) => format!("Window ({n} Tabs)"),
            };
            (id.clone(), title)
        })
        .collect()
}

/// The ten most recently closed groups, newest first: (entry id, "Name (3 Tabs)").
pub fn recently_closed_groups(b: &Browser) -> Vec<(String, String)> {
    b.closed_groups
        .iter()
        .rev()
        .take(10)
        .map(|c| {
            let n = c.tabs.len();
            (
                c.id.clone(),
                format!(
                    "{} ({n} Tab{})",
                    c.group.name,
                    if n == 1 { "" } else { "s" }
                ),
            )
        })
        .collect()
}

fn menu_bookmarks(b: &Bookmarks, folder: &str, depth: usize) -> Vec<MenuBookmark> {
    b.folder_children(folder)
        .into_iter()
        .map(|n| match n {
            BookmarkNode::Url { id, title, url, .. } => MenuBookmark {
                id: id.clone(),
                title: if title.is_empty() {
                    url.clone()
                } else {
                    title.clone()
                },
                url: Some(url.clone()),
                children: None,
            },
            BookmarkNode::Folder { id, title, .. } => MenuBookmark {
                id: id.clone(),
                title: title.clone(),
                url: None,
                children: Some(if depth < 6 {
                    menu_bookmarks(b, id, depth + 1)
                } else {
                    Vec::new()
                }),
            },
        })
        .collect()
}

fn under(b: &Bookmarks, id: &str, roots: [&str; 2]) -> bool {
    let mut node = b.nodes.get(id);
    for _ in 0..64 {
        let Some(n) = node else {
            return false;
        };
        if roots.contains(&n.id()) {
            return true;
        }
        node = n.parent_id().and_then(|p| b.nodes.get(p));
    }
    false
}

/// The window's space's bookmark lists (bookmarkMenus); none when it has no bookmarks yet.
pub fn bookmark_menus(b: &Browser, window_id: &str) -> BookmarkMenus {
    let space = bookmark_space_id(b, window_id);
    let Some(roots) = b.bookmarks.roots.get(&space) else {
        return BookmarkMenus::default();
    };
    let tree = &b.bookmarks;
    let mut folders = vec![
        (roots.bar.clone(), "Bookmarks Bar".to_owned()),
        (roots.other.clone(), "Other Bookmarks".to_owned()),
    ];
    folders.extend(
        tree.folder_children(&roots.bar)
            .into_iter()
            .chain(tree.folder_children(&roots.other))
            .filter_map(|n| match n {
                BookmarkNode::Folder { id, title, .. } => Some((id.clone(), title.clone())),
                BookmarkNode::Url { .. } => None,
            }),
    );
    // Keep only the 5 most recent links under this space's roots without cloning/sorting the whole tree.
    let mut top5: Vec<(f64, usize, &str, &str, &str)> = Vec::with_capacity(6);
    for (order, n) in tree.nodes.values().enumerate() {
        let BookmarkNode::Url {
            id,
            title,
            url,
            added_at,
            ..
        } = n
        else {
            continue;
        };
        let at = added_at.0;
        if top5.len() == 5 && at.total_cmp(&top5[4].0) != std::cmp::Ordering::Greater {
            continue;
        }
        if !under(tree, id, [&roots.bar, &roots.other]) {
            continue;
        }
        let pos = top5
            .iter()
            .position(|(prev, _, _, _, _)| at.total_cmp(prev) == std::cmp::Ordering::Greater)
            .unwrap_or(top5.len());
        top5.insert(pos, (at, order, id.as_str(), title.as_str(), url.as_str()));
        if top5.len() > 5 {
            top5.pop();
        }
    }
    let recent = top5
        .into_iter()
        .map(|(_, _, id, title, url)| MenuBookmark {
            id: id.to_owned(),
            title: if title.is_empty() {
                url.to_owned()
            } else {
                title.to_owned()
            },
            url: Some(url.to_owned()),
            children: None,
        })
        .collect();
    BookmarkMenus {
        folders,
        recent,
        bar: menu_bookmarks(tree, &roots.bar, 0),
        other: menu_bookmarks(tree, &roots.other, 0),
    }
}
