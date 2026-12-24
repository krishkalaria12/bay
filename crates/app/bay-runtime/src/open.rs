//! Opening an address from one of the app's pages (components/bookmarks/actions.ts openUrl, openModeFor): in the
//! window's tab, a new tab in front or behind, beside it in Split View, or a new window, private or not.

use bay_state::Browser;
use bay_state::store::{CreateWindow, NewTab, OpenPane};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenMode {
    Current,
    Foreground,
    Background,
    Split,
    Window,
    Incognito,
}

/// The mode a click with these modifiers asks for (openModeFor): ⌘ (or the middle button) a new tab, behind unless ⇧
/// is held too; ⌥ beside in Split View; ⇧ a new window; else this tab.
pub fn open_mode_for(command: bool, shift: bool, option: bool, middle: bool) -> OpenMode {
    if command || middle {
        if shift {
            OpenMode::Foreground
        } else {
            OpenMode::Background
        }
    } else if option {
        OpenMode::Split
    } else if shift {
        OpenMode::Window
    } else {
        OpenMode::Current
    }
}

/// Opens `url` from `window_id` (else the focused window) as `mode` asks (openUrl).
pub fn open_url(b: &mut Browser, url: &str, window_id: Option<&str>, mode: OpenMode) {
    let id = b.resolve_window_id(window_id);
    if mode == OpenMode::Incognito {
        b.create_window(CreateWindow {
            incognito: true,
            url: Some(url.to_owned()),
            ..Default::default()
        });
        return;
    }
    let Some(id) = id.clone().filter(|_| mode != OpenMode::Window) else {
        // From a private window, a new window stays private.
        let source = id.as_ref().and_then(|id| b.windows.get(id)).cloned();
        let created = b.create_window(CreateWindow {
            incognito: source.as_ref().is_some_and(|w| w.incognito),
            space_id: source.filter(|w| !w.incognito).map(|w| w.space_id),
            url: Some(url.to_owned()),
            ..Default::default()
        });
        b.set_focused_window(&created);
        return;
    };
    let tab = b.active_tab_id(&id, None);
    if mode == OpenMode::Split {
        let pane = OpenPane {
            url: Some(url.to_owned()),
            ..Default::default()
        };
        if b.open_split_pane(&id, pane).is_ok() {
            return;
        }
        b.new_tab(
            &id,
            NewTab {
                url: Some(url.to_owned()),
                ..Default::default()
            },
        );
        return;
    }
    if let (OpenMode::Current, Some(tab)) = (mode, &tab) {
        b.navigate(tab, url, true);
        return;
    }
    let background = mode == OpenMode::Background;
    let space_id = crate::little_bay::new_tab_space(b, &id, url)
        .filter(|space| b.windows.get(&id).is_some_and(|w| w.space_id != *space));
    b.new_tab(
        &id,
        NewTab {
            url: Some(url.to_owned()),
            background,
            opener_id: if background && space_id.is_none() {
                tab
            } else {
                None
            },
            space_id,
            ..Default::default()
        },
    );
}

/// How a folder's bookmarks open (openFolder's mode): as tabs in the window, or in a new window, private or not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderMode {
    Tabs,
    Window,
    Incognito,
}

/// More links than this ask first (openFolder's "Open N tabs?").
pub const FOLDER_CONFIRM_OVER: usize = 15;

/// The folder's links, every level down, in order: each one's address and title.
fn folder_pages(b: &Browser, folder_id: &str) -> Vec<(String, String)> {
    b.bookmarks
        .folder_links(folder_id)
        .into_iter()
        .filter_map(|n| match n {
            bay_state::store::BookmarkNode::Url { url, title, .. } => {
                Some((url.clone(), title.clone()))
            }
            bay_state::store::BookmarkNode::Folder { .. } => None,
        })
        .collect()
}

/// The folder's addresses, every level down, in order.
pub fn folder_urls(b: &Browser, folder_id: &str) -> Vec<String> {
    folder_pages(b, folder_id)
        .into_iter()
        .map(|(url, _)| url)
        .collect()
}

/// Opens every link in the folder (openFolder), in the folder's order whatever the new-tab position setting: the first
/// in front, the rest behind it. A new window from a private one stays private.
pub fn open_folder(b: &mut Browser, folder_id: &str, window_id: Option<&str>, mode: FolderMode) {
    b.opening_together(|b| open_pages(b, folder_id, window_id, mode));
}

fn open_pages(b: &mut Browser, folder_id: &str, window_id: Option<&str>, mode: FolderMode) {
    let pages = folder_pages(b, folder_id);
    let Some(((first, _), rest)) = pages.split_first() else {
        return;
    };
    let id = b.resolve_window_id(window_id);
    let source = id.as_ref().and_then(|id| b.windows.get(id)).cloned();
    let (window, mut after) = match id.filter(|_| mode == FolderMode::Tabs) {
        Some(id) => {
            let first = b.new_tab(
                &id,
                NewTab {
                    url: Some(first.clone()),
                    ..Default::default()
                },
            );
            (id, first)
        }
        None => {
            let incognito =
                mode == FolderMode::Incognito || source.as_ref().is_some_and(|w| w.incognito);
            let created = b.create_window(CreateWindow {
                incognito,
                space_id: source.filter(|_| !incognito).map(|w| w.space_id),
                url: Some(first.clone()),
                ..Default::default()
            });
            b.set_focused_window(&created);
            let shown = b.active_tab_id(&created, None);
            (created, shown)
        }
    };
    for (url, title) in rest {
        let key = b
            .windows
            .get(&window)
            .map(|w| b.window_list_key(w))
            .unwrap_or_default();
        let ids = b.list_ids(&key);
        let index = after
            .as_ref()
            .and_then(|a| ids.iter().position(|t| t == a))
            .map(|i| i + 1);
        let opened = b.new_tab(
            &window,
            NewTab {
                url: Some(url.clone()),
                background: true,
                index,
                ..Default::default()
            },
        );
        // A tab that waits to load shows its bookmark's title.
        if let Some(tab) = opened.as_ref().and_then(|id| b.tabs.get_mut(id)) {
            tab.title.clone_from(title);
        }
        after = opened.or(after);
    }
}
