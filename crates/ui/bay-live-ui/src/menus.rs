//! The live folders' menus (sidebar/activityFolderMenus.ts): New Live Folder in the sidebar's menu, a folder's (its
//! status, Refresh, filters, sources, rename, read, collapse, move, settings, delete) and an item's.

use bay_live::store::FolderPatch;
use bay_live::{Filters, FolderKind, LiveItem};
use bay_widgets::MenuItem;
use gpui::App;

use super::{change, read};
use crate::Host;
use bay_host::HostExt;

fn item(id: &str, title: &str, symbol: &str) -> MenuItem {
    MenuItem::action(id, title).symbol(symbol)
}

/// New Live Folder, with its kinds (newLiveFolderMenuItem).
pub fn new_folder_item() -> MenuItem {
    MenuItem::submenu(
        "New Live Folder",
        vec![
            item("live:pullRequests", "Pull Requests", "arrow.triangle.pull"),
            item("live:documents", "Documents", "doc.text"),
            item(
                "live:feed",
                "RSS or Atom Feed…",
                "dot.radiowaves.left.and.right",
            ),
        ],
    )
    .symbol("dot.radiowaves.left.and.right")
}

/// Runs New Live Folder's choice (runNewLiveFolder); whether it was one.
pub fn run_new_folder(host: &Host, window_id: &str, choice: &str, cx: &mut App) -> bool {
    let kind = match choice {
        "live:pullRequests" => FolderKind::PullRequests,
        "live:documents" => FolderKind::Documents,
        "live:feed" => {
            super::feeds::prompt(host, window_id, cx);
            return true;
        }
        _ => return false,
    };
    super::new_folder(host, window_id, kind, cx);
    true
}

/// A folder's menu items (openLiveFolderMenu).
fn folder_items(host: &Host, folder_id: &str) -> Vec<MenuItem> {
    read(|s| {
        let Some(folder) = s.folders.get(folder_id) else {
            return Vec::new();
        };
        let index = s
            .folder_order
            .iter()
            .position(|f| f == folder_id)
            .unwrap_or(0);
        let pr = folder.kind == FolderKind::PullRequests;
        let updating = s
            .status
            .get(folder_id)
            .is_some_and(|st| st.state == bay_live::FolderState::Updating);
        let mut items = vec![
            MenuItem::action(
                "status",
                bay_live::refresh::status_text(s, folder_id, super::now()),
            )
            .enabled(false),
            item("refresh", "Refresh", "arrow.clockwise").enabled(!updating),
            MenuItem::separator(),
        ];
        if folder.kind == FolderKind::Feed {
            let paused = folder.feed_paused();
            items[1] = item("refresh", "Refresh", "arrow.clockwise")
                .enabled(!updating && folder.feed_due(super::now(), true));
            items.extend([
                item(
                    "pause",
                    if paused {
                        "Resume Refresh"
                    } else {
                        "Pause Refresh"
                    },
                    if paused { "play" } else { "pause" },
                ),
                item("read", "Mark All as Read", "circle")
                    .enabled(s.unread.get(folder_id).is_some_and(|u| !u.is_empty())),
                item("rename", "Rename…", "character.cursor.ibeam"),
                MenuItem::separator(),
                item("delete", "Unsubscribe", "trash"),
            ]);
            return items;
        }
        if pr {
            items.extend([
                MenuItem::action("filter:authored", "Created by Me")
                    .checked(folder.filters.authored),
                MenuItem::action("filter:reviewRequests", "Awaiting My Review")
                    .checked(folder.filters.review_requests),
                MenuItem::separator(),
            ]);
        }
        let mut sources: Vec<MenuItem> = bay_live::sources::sources_for(folder.kind)
            .iter()
            .map(|id| {
                let name = bay_live::sources::source_info(id).name;
                let title = if s.accounts.contains_key(*id) {
                    name.into_owned()
                } else {
                    format!("{name} (Not Connected)")
                };
                MenuItem::action(format!("source:{id}"), title)
                    .checked(folder.sources.iter().any(|x| x == id))
            })
            .collect();
        // The plugins' sources, and one the folder still has from a plugin that's off now.
        let mut from_plugins = host.plugin_sources(folder.kind);
        for id in folder.sources.iter().filter(|id| id.starts_with("plugin:")) {
            if !from_plugins.contains(id) {
                from_plugins.push(id.clone());
            }
        }
        sources.extend(from_plugins.iter().map(|id| {
            MenuItem::action(
                format!("source:{id}"),
                bay_live::sources::source_info(id).name,
            )
            .checked(folder.sources.contains(id))
        }));
        items.extend([
            MenuItem::submenu(if pr { "Pull Requests" } else { "Documents" }, sources).symbol(
                if pr {
                    "arrow.triangle.pull"
                } else {
                    "doc.text"
                },
            ),
            MenuItem::separator(),
            item("rename", "Rename…", "character.cursor.ibeam"),
            item(
                "icon",
                if folder.icon.is_some() {
                    "Change Icon…"
                } else {
                    "Add Icon…"
                },
                "face.smiling",
            ),
            item("read", "Mark All as Read", "circle")
                .enabled(s.unread.get(folder_id).is_some_and(|u| !u.is_empty())),
            item(
                "collapse",
                if folder.collapsed {
                    "Expand"
                } else {
                    "Collapse"
                },
                if folder.collapsed {
                    "chevron.down"
                } else {
                    "chevron.up"
                },
            ),
            MenuItem::action("up", "Move Up").enabled(index > 0),
            MenuItem::action("down", "Move Down").enabled(index + 1 < s.folder_order.len()),
            MenuItem::separator(),
            item("settings", "Live Folder Settings…", "gearshape"),
            item("delete", "Delete Live Folder", "trash"),
        ]);
        if folder.icon.is_some() {
            items.insert(
                items.len().saturating_sub(3),
                item("resetIcon", "Reset Icon", "arrow.counterclockwise"),
            );
        }
        items
    })
}

/// Shows a folder's menu at the pointer and runs the choice.
pub fn folder_menu(host: &Host, window_id: &str, folder_id: &str, cx: &mut App) {
    let Some(origin) = host.menu_parent(window_id, cx) else {
        return;
    };
    let weak = host.downgrade();
    let (window_id, folder_id) = (window_id.to_owned(), folder_id.to_owned());
    origin.show(folder_items(host, &folder_id), cx, move |answer, cx| {
        let Ok(choice) = answer else { return };
        let Some(host) = weak() else { return };
        let host = &host;
        let window_id = window_id.as_str();
        let folder_id = folder_id.as_str();
        if !host.store(cx).windows.contains_key(window_id) {
            return;
        };

        if let Some(choice) = choice {
            run_folder_choice(host, window_id, folder_id, &choice, cx);
        }
    });
}

/// What a folder menu's choice does.
pub fn run_folder_choice(
    host: &Host,
    window_id: &str,
    folder_id: &str,
    choice: &str,
    cx: &mut App,
) {
    let Some(folder) = read(|s| s.folders.get(folder_id).cloned()) else {
        return;
    };
    if folder.kind == FolderKind::Feed {
        match choice {
            "pause" => return super::feeds::pause(folder_id, !folder.feed_paused(), cx),
            "refresh" => return super::feeds::refresh(folder_id, true, cx),
            "rename" | "read" | "collapse" | "delete" => {}
            _ => return,
        }
    }
    let patch = |cx: &mut App, patch: FolderPatch| super::update_folder(folder_id, patch, cx);
    if let Some(key) = choice.strip_prefix("filter:") {
        let mut filters: Filters = folder.filters;
        match key {
            "authored" => filters.authored = !filters.authored,
            _ => filters.review_requests = !filters.review_requests,
        }
        patch(
            cx,
            FolderPatch {
                filters: Some(filters),
                ..Default::default()
            },
        );
        return super::refresh_folder(folder_id, cx);
    }
    if let Some(id) = choice.strip_prefix("source:") {
        // A source that isn't connected is connected in Settings first.
        if !id.starts_with("plugin:") && !read(|s| s.accounts.contains_key(id)) {
            return host.open_settings(Some("liveFolders"), None, cx);
        }
        let mut sources = folder.sources.clone();
        if sources.iter().any(|s| s == id) {
            sources.retain(|s| s != id);
        } else {
            sources.push(id.to_owned());
        }
        if !sources.is_empty() {
            patch(
                cx,
                FolderPatch {
                    sources: Some(sources),
                    ..Default::default()
                },
            );
        }
        return super::refresh_folder(folder_id, cx);
    }
    match choice {
        "refresh" => super::refresh_folder(folder_id, cx),
        "rename" => {
            let (w, key) = (window_id.to_owned(), format!("l:{folder_id}"));
            host.rename(w, key, cx);
        }
        "icon" => host.open_icon_picker(window_id, folder_id, cx),
        "resetIcon" => patch(
            cx,
            FolderPatch {
                icon: Some(None),
                ..Default::default()
            },
        ),
        "read" => {
            change(cx, |s| s.mark_read(folder_id, None));
        }
        "collapse" => patch(
            cx,
            FolderPatch {
                collapsed: Some(!folder.collapsed),
                ..Default::default()
            },
        ),
        "up" => {
            change(cx, |s| s.move_folder(folder_id, -1));
        }
        "down" => {
            change(cx, |s| s.move_folder(folder_id, 1));
        }
        "settings" => host.open_settings(Some("liveFolders"), None, cx),
        "delete" => super::delete_folder(host, folder_id, cx),
        _ => {}
    }
}

/// An item's menu items (openLiveItemMenu); `tab`: the window's tab for it.
pub fn item_items(folder_id: &str, item: &LiveItem, tab: Option<&str>) -> Vec<MenuItem> {
    let unread = read(|s| s.is_unread(folder_id, &item.id));
    let mut items = vec![
        item_entry(
            "open",
            if tab.is_some() { "Show Tab" } else { "Open" },
            "arrow.up.forward.square",
        ),
        MenuItem::action("background", "Open in Background").enabled(tab.is_none()),
        MenuItem::separator(),
        item_entry("copy", "Copy Link", "link").shortcut("c", &["shift", "command"]),
        item_entry("copyMd", "Copy Link as Markdown", "text.badge.checkmark"),
        item_entry(
            "unread",
            if unread {
                "Mark as Read"
            } else {
                "Mark as Unread"
            },
            if unread { "circle" } else { "circle.fill" },
        ),
    ];
    if item.source == "feed" {
        items.push(item_entry("save", "Save to Pinned", "pin"));
    }
    if tab.is_some() {
        items.extend([
            MenuItem::separator(),
            item_entry("close", "Close Tab", "xmark").shortcut("w", &["command"]),
        ]);
    }
    items
}

fn item_entry(id: &str, title: &str, symbol: &str) -> MenuItem {
    item(id, title, symbol)
}

pub fn item_menu(
    host: &Host,
    window_id: &str,
    folder_id: &str,
    item: &LiveItem,
    tab: Option<&str>,
    cx: &mut App,
) {
    let Some(origin) = host.menu_parent(window_id, cx) else {
        return;
    };
    let items = item_items(folder_id, item, tab);
    let (weak, window_id, folder_id, item) = (
        host.downgrade(),
        window_id.to_owned(),
        folder_id.to_owned(),
        item.clone(),
    );
    origin.show(items, cx, move |answer, cx| {
        let Ok(Some(choice)) = answer else { return };
        let Some(host) = weak() else { return };
        if !host.store(cx).windows.contains_key(&window_id) {
            return;
        };
        let Some(item) = read(|s| {
            s.items
                .get(&folder_id)
                .and_then(|items| items.iter().find(|i| i.id == item.id))
                .cloned()
        }) else {
            return;
        };
        run_item_choice(&host, &window_id, &folder_id, &item, &choice, cx);
    });
}

/// A link as Markdown (markdownLink).
pub fn markdown_link(title: &str, url: &str) -> String {
    let title = title.replace('[', "\\[").replace(']', "\\]");
    format!("[{title}]({url})")
}

/// What an item menu's choice does.
pub fn run_item_choice(
    host: &Host,
    window_id: &str,
    folder_id: &str,
    item: &LiveItem,
    choice: &str,
    cx: &mut App,
) {
    let tab = super::item_tab(host.store(cx), window_id, folder_id, &item.id);
    match choice {
        "save" => super::feeds::save(host, window_id, folder_id, item, cx),
        "open" => super::open_item(host, window_id, folder_id, item, false, cx),
        "background" => super::open_item(host, window_id, folder_id, item, true, cx),
        "copy" => bay_widgets::copy_text(&bay_core::input::clean::clean_url(&item.url), cx),
        "copyMd" => bay_widgets::copy_text(&markdown_link(&item.title, &item.url), cx),
        "unread" => {
            change(cx, |s| {
                if s.is_unread(folder_id, &item.id) {
                    s.mark_read(folder_id, Some(std::slice::from_ref(&item.id)));
                } else {
                    s.mark_unread(folder_id, &item.id);
                }
            });
        }
        "close" => {
            if let Some(tab) = tab {
                host.edit(cx, |b| b.close_tab(&tab));
            }
        }
        _ => {}
    }
}
