//! The sidebar's menus (components/sidebar/contextMenus.ts, spaces/SpaceSwitcher.tsx, sidebar/NewMenu.tsx): a tab's,
//! a group's, a folder's, the space's, the sidebar's own and the + menu. Native menus at the pointer; the choice runs
//! on the store as one sidebar edit, so ⌘Z takes it back.

use bay_runtime::window_requests::WindowRequest;
use bay_state::Browser;
use bay_state::store::{CreateWindow, GroupPatch, OpenPane, TabPlacement};
use bay_widgets::MenuItem;
use gpui::{App, Entity};

use super::tab_title;
use crate::app::{Shell, SpaceEdit, update_store};
use bay_widgets::tokens::GROUP_COLORS;

/// Resolve only the captured browser and revalidate its current space before applying a stale choice.
pub(crate) fn open_popup(
    shell: &Entity<Shell>,
    window_id: &str,
    items: Vec<MenuItem>,
    cx: &mut App,
    done: impl FnOnce(&Entity<Shell>, &str, String, &mut App) + 'static,
) {
    let Some(parent) = shell.read(cx).menu_parent(window_id) else {
        return;
    };
    let Some(origin) = shell.read(cx).window_handle(window_id) else {
        return;
    };
    let space = shell
        .read(cx)
        .store
        .windows
        .get(window_id)
        .map(|window| window.space_id.clone());
    let window_id = window_id.to_owned();
    let weak = shell.downgrade();
    parent.show(items, cx, move |answer, cx| {
        let Ok(Some(choice)) = answer else { return };
        let Some(shell) = weak.upgrade() else { return };
        let current = shell.read(cx);
        if current.window_handle(&window_id) != Some(origin)
            || current
                .store
                .windows
                .get(&window_id)
                .map(|window| &window.space_id)
                != space.as_ref()
        {
            return;
        }
        done(&shell, &window_id, choice, cx);
    });
}

/// The tab's space, or None once it's closed.
fn tab_space(shell: &Entity<Shell>, tab_id: &str, cx: &App) -> Option<String> {
    shell
        .read(cx)
        .store
        .tabs
        .get(tab_id)
        .map(|tab| tab.space_id.clone())
}

/// Whether a group's or folder's space (None once it's gone) is still the window's.
fn in_window_space(b: &Browser, window_id: &str, space: Option<&String>) -> bool {
    space.is_some_and(|s| b.windows.get(window_id).is_some_and(|w| w.space_id == *s))
}

fn item(id: &str, title: &str, symbol: &str) -> MenuItem {
    MenuItem::action(id, title).symbol(symbol)
}

/// Runs the choice as one sidebar edit of the window.
fn edit(
    shell: &Entity<Shell>,
    window_id: &str,
    cx: &mut App,
    change: impl FnOnce(&mut Browser, &str),
) {
    let w = window_id.to_owned();
    update_store(shell, cx, |b| {
        b.record_sidebar_edit(Some(&w), |b| change(b, &w))
    });
}

/// The folders a tab or folder can move into, and New Folder.
fn folder_items(b: &Browser, window_id: &str, prefix: &str, except: Option<&str>) -> Vec<MenuItem> {
    let space = b
        .windows
        .get(window_id)
        .map(|w| w.space_id.clone())
        .unwrap_or_default();
    let mut items: Vec<MenuItem> = b
        .pinned_folders
        .values()
        .filter(|f| f.space_id == space && Some(f.id.as_str()) != except)
        .map(|f| MenuItem::action(format!("{prefix}{}", f.id), f.name.clone()).symbol("folder"))
        .collect();
    if !items.is_empty() {
        items.push(MenuItem::separator());
    }
    items.push(item(
        &format!("{prefix}new"),
        "New Folder",
        "folder.badge.plus",
    ));
    items
}

fn links(b: &Browser, ids: &[String], markdown: bool) -> String {
    ids.iter()
        .filter_map(|id| b.tabs.get(id))
        .filter(|t| !t.url.is_empty())
        .map(|t| {
            if markdown {
                format!("- [{}]({})", tab_title(t), t.url)
            } else {
                t.url.clone()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A tab's menu (openTabMenu), or a selection's when the tab is part of one.
pub fn tab_menu(shell: &Entity<Shell>, window_id: &str, tab_id: &str, cx: &mut App) {
    let items = {
        let b = &shell.read(cx).store;
        let Some(t) = b.tabs.get(tab_id) else {
            return;
        };
        let selection = b.selection.get(window_id).cloned().unwrap_or_default();
        if selection.len() > 1 && selection.contains(&t.id) {
            return selection_menu(shell, window_id, selection, cx);
        }
        let away = bay_state::store::away_from_pin(t);
        let group = b
            .groups
            .values()
            .find(|g| g.tab_ids.contains(&t.id))
            .map(|g| g.id.clone());
        let split = b.split_of(&t.id).cloned();
        let active = b.active_tab_id(window_id, None);
        let current = active.as_deref() == Some(t.id.as_str());
        let private = bay_state::store::is_incognito_space(&t.space_id);
        let view = b.view_tab_ids(window_id, None);
        let list: Vec<&String> = view
            .iter()
            .filter(|id| b.tabs.get(*id).is_some_and(|o| !o.pinned_page()))
            .collect();
        let at = list.iter().position(|id| **id == t.id);
        let above = at.is_some_and(|i| i > 0) && !t.pinned_page();
        let below = at.is_some_and(|i| i + 1 < list.len()) && !t.pinned_page();
        let others = list.iter().any(|id| **id != t.id);
        let mut spaces: Vec<MenuItem> = b
            .space_order
            .iter()
            .filter_map(|id| b.spaces.get(id))
            .map(|s| {
                MenuItem::action(format!("space:{}", s.id), s.name.clone())
                    .checked(s.id == t.space_id)
                    .enabled(s.id != t.space_id)
            })
            .collect();
        spaces.push(MenuItem::separator());
        spaces.push(item("space:new", "New Space…", "plus"));
        let groups: Vec<MenuItem> = b
            .groups
            .values()
            .filter(|g| g.space_id == t.space_id && Some(&g.id) != group.as_ref())
            .map(|g| MenuItem::action(format!("group:{}", g.id), b.group_label(g)))
            .collect();
        let windows: Vec<MenuItem> = b
            .window_order
            .iter()
            .filter(|w| {
                *w != window_id
                    && b.windows
                        .get(*w)
                        .is_some_and(|w| !w.incognito && !w.is_small())
            })
            .map(|w| MenuItem::action(format!("window:{w}"), b.window_title(w)))
            .collect();
        let folder = t.is_row().then(|| t.folder_id.clone()).flatten();
        let has_page = !t.url.is_empty();
        let mut more = Vec::new();
        if !t.pinned_page() {
            more.push(item(
                "keep",
                if t.kept == Some(true) {
                    "Don’t Keep Tab"
                } else {
                    "Keep Tab"
                },
                "anchor",
            ));
        }
        if t.custom_title.is_some() {
            more.push(item("resetName", "Reset Name", "arrow.counterclockwise"));
        }
        if t.custom_icon.is_some() {
            more.push(item("resetIcon", "Reset Icon", "arrow.counterclockwise"));
        }
        more.push(
            item("copyMd", "Copy URL as Markdown", "m.square")
                .enabled(has_page)
                .shortcut("c", &["option", "shift", "command"]),
        );
        let private_window = b.windows.get(window_id).is_some_and(|w| w.incognito);
        if split.is_some() && !private && !private_window {
            more.push(item(
                "shareSplit",
                "Share Split View…",
                "square.and.arrow.up",
            ));
        }
        more.push(MenuItem::separator());
        more.push(item("siteControls", "Site Controls", "slider.horizontal.3").enabled(has_page));
        more.push(
            item(
                "mute",
                if t.muted { "Unmute Site" } else { "Mute Site" },
                if t.muted {
                    "speaker.wave.2"
                } else {
                    "speaker.slash"
                },
            )
            .enabled(has_page),
        );
        more.push(MenuItem::separator());
        if !t.pinned_page() {
            match &group {
                Some(_) => more.push(item("ungroup", "Remove from Group", "folder.badge.minus")),
                None => more.push(
                    item(
                        "newGroup",
                        "New Group with Tab",
                        "plus.rectangle.on.rectangle",
                    )
                    .shortcut("n", &["control", "command"]),
                ),
            }
            if !groups.is_empty() {
                more.push(MenuItem::submenu("Move to Group", groups).symbol("rectangle.stack"));
            }
        }
        more.push(MenuItem::separator());
        more.push(
            item("window:new", "Move to New Window", "macwindow.on.rectangle")
                .enabled(!private)
                .shortcut("n", &["option", "shift", "command"]),
        );
        if !windows.is_empty() && !private {
            more.push(MenuItem::submenu("Move to Window", windows).symbol("macwindow"));
        }
        more.push(
            item(
                "copyToWindow",
                "Open Copy in New Window",
                "macwindow.badge.plus",
            )
            .enabled(has_page),
        );
        if !private && has_page && bay_core::input::space_routes::link_domain(&t.url).is_some() {
            let destinations = bay_runtime::links_pane::rule_spaces(b)
                .into_iter()
                .map(|(id, name)| MenuItem::action(format!("copy-space:{id}"), name))
                .collect();
            more.push(
                MenuItem::submenu("Open Copy in Space", destinations).symbol("square.stack.3d.up"),
            );
        }
        more.push(MenuItem::separator());
        more.push(
            item("closeOthers", "Close Other Tabs", "xmark.square")
                .enabled(others)
                .shortcut("w", &["option", "command"]),
        );
        more.push(item("closeAbove", "Close Tabs Above", "arrow.up").enabled(above));
        let mut items = Vec::new();
        if t.pinned_page() {
            items.push(
                item("backToPin", "Back to Pinned URL", "arrow.uturn.backward")
                    .enabled(away)
                    .shortcut("\r", &["command"]),
            );
            items.push(item("replacePin", "Replace Pin with Current Page", "pin").enabled(away));
            if bay_runtime::shortcuts::pins::eligible(b, t)
                && bay_runtime::shortcuts::pins::public_window(b, window_id)
            {
                items.push(item("assignShortcut", "Assign Shortcut…", "keyboard"));
            }
            items.push(MenuItem::separator());
        }
        items.push(
            item(
                "pinRow",
                if t.is_row() { "Unpin Tab" } else { "Pin Tab" },
                if t.is_row() { "pin.slash" } else { "pin" },
            )
            .shortcut("d", &["shift", "command"]),
        );
        items.push(item(
            "essential",
            if t.pinned {
                "Remove from Favorites"
            } else {
                "Add to Favorites"
            },
            "square.grid.2x2",
        ));
        items.push(
            MenuItem::submenu(
                "Move to Folder",
                folder_items(b, window_id, "folder:", folder.as_deref()),
            )
            .symbol("folder"),
        );
        if folder.is_some() {
            items.push(item(
                "leaveFolder",
                "Remove from Folder",
                "folder.badge.minus",
            ));
        }
        items.push(
            MenuItem::submenu("Move to Space", spaces)
                .symbol("square.stack.3d.up")
                .enabled(!private),
        );
        items.push(MenuItem::separator());
        items.push(
            item("copy", "Copy URL", "link")
                .enabled(has_page)
                .shortcut("c", &["shift", "command"]),
        );
        if bay_platform::capabilities::CURRENT.share_sheet {
            items.push(
                item("share", "Share…", "square.and.arrow.up")
                    .enabled(crate::site::shared_url(t).is_some()),
            );
        }
        items.push(item("rename", "Rename…", "pencil").shortcut("r", &["control", "command"]));
        items.push(item("duplicate", "Duplicate", "plus.square.on.square"));
        if !current
            && active.is_some()
            && !split
                .as_ref()
                .is_some_and(|s| active.as_ref().is_some_and(|a| s.tab_ids.contains(a)))
        {
            items.push(item(
                "split",
                "Split with Current Tab",
                "rectangle.split.2x1",
            ));
        }
        if split.is_some() {
            items.push(
                item(
                    "unsplit",
                    "Remove from Split View",
                    "rectangle.split.2x1.slash",
                )
                .shortcut("-", &["shift", "control"]),
            );
        }
        if has_page && bay_state::model::internal_page_of(t.destination()).is_none() {
            let shell = shell.read(cx);
            let asleep = shell.is_asleep(tab_id);
            let mut resources = vec![
                item("keepAwake", "Keep Awake", "sun.max")
                    .checked(shell.lifecycle.kept_awake.contains(tab_id)),
            ];
            resources.push(if asleep {
                item("wake", "Wake Tab", "sunrise")
            } else {
                item("sleep", "Put Tab to Sleep", "moon").enabled(shell.may_sleep(tab_id, false))
            });
            items.push(
                MenuItem::submenu(shell.resource_status(tab_id), resources).symbol(if asleep {
                    "moon"
                } else {
                    "sun.max"
                }),
            );
        }
        items.push(MenuItem::submenu("More", more).symbol("ellipsis.circle"));
        items.extend(crate::plugins::tab_menu_items());
        items.push(MenuItem::separator());
        items.push(item("close", "Close Tab", "xmark").shortcut("w", &["command"]));
        items.push(item("closeBelow", "Close Tabs Below", "arrow.down").enabled(below));
        items
    };
    let tab = tab_id.to_owned();
    // A shared space lists the tab in windows its page isn't in; the stale check is its space, not its page's window.
    let opened_space = tab_space(shell, &tab, cx);
    let opened_at = shell
        .read(cx)
        .menu_parent(window_id)
        .and_then(|parent| parent.point());
    open_popup(
        shell,
        window_id,
        items,
        cx,
        move |shell, window_id, choice, cx| {
            if opened_space.is_none() || tab_space(shell, &tab, cx) != opened_space {
                return;
            }
            let from_menu = crate::plugins::Source::TabMenu;
            if crate::plugins::run_choice(window_id, &choice, from_menu, Some(&tab), cx) {
                return;
            }
            match choice.as_str() {
                "rename" => {
                    let key = format!("t:{tab}");
                    return begin_rename_in(shell, window_id, &key, cx);
                }
                "copy" | "copyMd" => {
                    let b = &shell.read(cx).store;
                    let text = links(b, std::slice::from_ref(&tab), choice == "copyMd");
                    return crate::site::copy_text(text.trim_start_matches("- "), cx);
                }
                "share" => {
                    return crate::site::share_tab(shell, window_id, &tab, opened_at, cx);
                }
                "assignShortcut" => {
                    let b = &shell.read(cx).store;
                    if bay_runtime::shortcuts::pins::public_window(b, window_id)
                        && bay_runtime::shortcuts::pins::row(b, &tab).is_some()
                    {
                        let host = crate::settings_host::host(shell, cx);
                        let id = tab.clone();
                        crate::settings::open_then(
                            &host,
                            Some("shortcuts"),
                            None,
                            cx,
                            move |view, _, cx| view.assign_pin_shortcut(id, cx),
                        );
                    }
                    return;
                }
                "backToPin" => return crate::prompts::pin_home(&tab, window_id, cx),
                "siteControls" => {
                    let (window, id) = (window_id.to_owned(), tab.clone());
                    update_store(shell, cx, |b| b.activate(&id, Some(&window)));
                    return crate::site::open_controls(shell, &tab, cx);
                }
                "shareSplit" => {
                    let split = shell.read(cx).store.split_of(&tab).map(|s| s.id.clone());
                    if let Some(split) = split {
                        crate::sharing::share_collection(
                            &crate::library_host::host(shell),
                            window_id,
                            bay_runtime::sharing::collections::CollectionSource::Split(split),
                            cx,
                        );
                    }
                    return;
                }
                "sleep" | "wake" | "keepAwake" => {
                    return shell.update(cx, |shell, cx| {
                        match choice.as_str() {
                            "keepAwake" => shell.toggle_keep_awake(&tab, window_id),
                            "wake" => shell.store.activate(&tab, Some(window_id)),
                            _ => shell.put_to_sleep(&tab),
                        }
                        shell.changed(cx);
                    });
                }
                _ => {}
            }
            if let Some(space) = choice.strip_prefix("space:") {
                return crate::prompts::move_tab_to_space(&tab, space, window_id, cx);
            }
            edit(shell, window_id, cx, |b, w| {
                if let Some(space) = choice.strip_prefix("copy-space:") {
                    if let Some(source) = b.tabs.get(&tab)
                        && !bay_state::store::is_incognito_space(&source.space_id)
                        && !bay_state::store::is_incognito_space(space)
                        && b.spaces.contains_key(space)
                        && bay_core::input::space_routes::link_domain(&source.url).is_some()
                    {
                        b.new_tab(
                            w,
                            bay_state::store::NewTab {
                                url: Some(source.url.clone()),
                                space_id: Some(space.to_owned()),
                                ..Default::default()
                            },
                        );
                    }
                    return;
                }
                let ids = vec![tab.clone()];
                if matches!(choice.as_str(), "essential" | "pinRow")
                    || choice.starts_with("folder:")
                {
                    b.bring_favorites(w, &ids);
                }
                match choice.as_str() {
                    "replacePin" => {
                        let url = b.tabs.get(&tab).map(|t| t.url.clone());
                        b.set_pinned_url(&tab, url.as_deref());
                    }
                    "pinRow" => {
                        let row = b.tabs.get(&tab).is_some_and(|t| t.is_row());
                        b.pin_rows(&ids, !row);
                    }
                    "essential" => b.toggle_pin(&tab),
                    "leaveFolder" => {
                        let parent = b
                            .tabs
                            .get(&tab)
                            .and_then(|t| t.folder_id.clone())
                            .and_then(|f| b.pinned_folders.get(&f))
                            .and_then(|f| f.parent_id.clone());
                        b.place_tabs(
                            &ids,
                            TabPlacement {
                                row: Some(true),
                                folder_id: parent,
                                ..Default::default()
                            },
                        );
                    }
                    "keep" => {
                        let kept = b.tabs.get(&tab).is_some_and(|t| t.kept == Some(true));
                        b.update_tab(
                            &tab,
                            bay_state::store::TabPatch {
                                kept: Some((!kept).then_some(true)),
                                ..Default::default()
                            },
                            None,
                        );
                    }
                    "resetName" | "resetIcon" => {
                        let mut patch = bay_state::store::TabPatch::default();
                        if choice == "resetName" {
                            patch.custom_title = Some(None);
                        } else {
                            patch.custom_icon = Some(None);
                        }
                        b.update_tab(&tab, patch, None);
                    }
                    "mute" => {
                        let muted = b.tabs.get(&tab).is_some_and(|t| t.muted);
                        b.set_site_muted(&tab, !muted);
                    }
                    "ungroup" => b.remove_tabs_from_group(&ids),
                    "newGroup" => {
                        b.create_group(&ids, None, None, None);
                    }
                    "window:new" => {
                        b.move_tabs_to_window(&ids, None);
                    }
                    "copyToWindow" => {
                        if let Some(t) = b.tabs.get(&tab).cloned() {
                            let private = bay_state::store::is_incognito_space(&t.space_id);
                            b.create_window(CreateWindow {
                                incognito: private,
                                space_id: (!private).then_some(t.space_id),
                                url: Some(t.url),
                                ..Default::default()
                            });
                        }
                    }
                    "closeOthers" | "closeAbove" | "closeBelow" => {
                        let view = b.view_tab_ids(w, None);
                        let list: Vec<String> = view
                            .into_iter()
                            .filter(|id| b.tabs.get(id).is_some_and(|o| !o.pinned_page()))
                            .collect();
                        let at = list.iter().position(|id| *id == tab).unwrap_or(0);
                        let closing: Vec<String> = match choice.as_str() {
                            "closeAbove" => list[..at].to_vec(),
                            "closeBelow" => list
                                .get(at + 1..)
                                .map(<[String]>::to_vec)
                                .unwrap_or_default(),
                            _ => list.into_iter().filter(|id| *id != tab).collect(),
                        };
                        b.close_other_tabs(&closing);
                    }
                    "duplicate" => {
                        b.duplicate_tab(&tab);
                    }
                    "split" => {
                        let _ = crate::feature_metrics::split(
                            b,
                            "sidebar",
                            w,
                            OpenPane {
                                tab_id: Some(tab.clone()),
                                ..Default::default()
                            },
                        );
                    }
                    "unsplit" => b.remove_tab_from_split(&tab),
                    "close" => bay_runtime::sidebar::close_tab_target(b, w, &tab),
                    other => {
                        if let Some(group) = other.strip_prefix("group:") {
                            b.add_tabs_to_group(group, &ids);
                        } else if let Some(target) = other.strip_prefix("window:") {
                            b.move_tabs_to_window(&ids, Some(target));
                        } else if let Some(folder) = other.strip_prefix("folder:") {
                            into_folder(b, w, &ids, folder);
                        }
                    }
                }
            });
        },
    );
}

/// Rows into a folder, or a new one made for them (named "New Folder").
fn into_folder(b: &mut Browser, window_id: &str, ids: &[String], folder: &str) {
    if folder == "new" {
        crate::feature_metrics::new_folder(b, window_id, ids, "New Folder", None, None, None);
    } else {
        b.place_tabs(
            ids,
            TabPlacement {
                row: Some(true),
                folder_id: Some(folder.to_owned()),
                ..Default::default()
            },
        );
    }
}

/// A selection's menu (openMultiMenu).
fn selection_menu(shell: &Entity<Shell>, window_id: &str, ids: Vec<String>, cx: &mut App) {
    let count = ids.len();
    let private = shell
        .read(cx)
        .store
        .windows
        .get(window_id)
        .is_some_and(|w| w.incognito);
    let mut items = vec![
        item(
            "group",
            &format!("New Group with {count} Tabs"),
            "plus.rectangle.on.rectangle",
        ),
        item("pinRows", &format!("Pin {count} Tabs"), "pin"),
        item("split", "Open in Split View", "rectangle.split.2x1")
            .enabled((2..=bay_state::store::MAX_SPLIT_PANES).contains(&count)),
        item("copy", "Copy URLs", "link"),
        MenuItem::separator(),
        item(
            "close",
            &bay_runtime::desktop_text::close_tabs("desktop.close", count),
            "xmark",
        ),
    ];
    if !private {
        items.insert(
            3,
            item("window", "Move to New Window", "macwindow.on.rectangle"),
        );
        items.insert(5, item("share", "Share Items…", "square.and.arrow.up"));
    }
    let spaces: Vec<Option<String>> = ids.iter().map(|id| tab_space(shell, id, cx)).collect();
    open_popup(
        shell,
        window_id,
        items,
        cx,
        move |shell, window_id, choice, cx| {
            if ids
                .iter()
                .zip(&spaces)
                .any(|(id, space)| space.is_none() || tab_space(shell, id, cx) != *space)
            {
                return;
            }

            if choice == "copy" {
                let text = links(&shell.read(cx).store, &ids, false);
                return crate::site::copy_text(&text, cx);
            }
            if choice == "share" {
                return crate::sharing::share_collection(
                    &crate::library_host::host(shell),
                    window_id,
                    bay_runtime::sharing::collections::CollectionSource::Selection(ids),
                    cx,
                );
            }
            edit(shell, window_id, cx, |b, w| {
                if matches!(choice.as_str(), "group" | "pinRows" | "split") {
                    b.bring_favorites(w, &ids);
                }
                match choice.as_str() {
                    "group" => {
                        b.create_group(&ids, None, None, None);
                    }
                    "pinRows" => b.pin_rows(&ids, true),
                    "split" => {
                        if let Some(split) = b.create_split(&ids, "horizontal")
                            && let Some(first) = b
                                .splits
                                .get(&split)
                                .and_then(|s| s.tab_ids.first().cloned())
                        {
                            b.activate(&first, Some(w));
                        }
                    }
                    "window" => {
                        b.move_tabs_to_window(&ids, None);
                    }
                    "close" => b.close_tabs(&ids),
                    _ => {}
                }
                b.set_selection(w, &[]);
            });
        },
    );
}

/// A group's menu (openGroupMenu).
pub fn group_menu(shell: &Entity<Shell>, window_id: &str, group_id: &str, cx: &mut App) {
    let items = {
        let b = &shell.read(cx).store;
        let Some(g) = b.groups.get(group_id) else {
            return;
        };
        let mut colors = vec![
            MenuItem::action("color:", "Neutral").checked(g.color.is_none()),
            MenuItem::separator(),
        ];
        colors.extend(GROUP_COLORS.iter().map(|(id, name, hex)| {
            MenuItem::action(format!("color:{id}"), *name)
                .swatch(&format!("#{hex:06X}"))
                .checked(g.color.as_deref() == Some(*id))
        }));
        vec![
            item("rename", "Rename…", "character.cursor.ibeam"),
            MenuItem::submenu("Color", colors).symbol("paintpalette"),
            MenuItem::separator(),
            item("newTab", "New Tab in Group", "plus").shortcut("t", &["option", "command"]),
            item(
                "pin",
                if g.pinned { "Unpin Group" } else { "Pin Group" },
                if g.pinned { "pin.slash" } else { "pin" },
            ),
            item(
                "collapse",
                if g.collapsed {
                    "Expand Group"
                } else {
                    "Collapse Group"
                },
                if g.collapsed {
                    "chevron.down"
                } else {
                    "chevron.up"
                },
            ),
            MenuItem::separator(),
            item("copy", "Copy All Links", "link"),
            item(
                "copyMd",
                "Copy All Links as Markdown",
                "text.badge.checkmark",
            ),
            MenuItem::separator(),
            item("ungroup", "Ungroup", "folder.badge.minus"),
            item("bookmarkBar", "Move to Bookmarks Bar", "bookmark"),
            item("close", "Close Group", "xmark"),
            item("delete", "Delete Group", "trash"),
        ]
    };
    let group = group_id.to_owned();
    open_popup(
        shell,
        window_id,
        items,
        cx,
        move |shell, window_id, choice, cx| {
            let b = &shell.read(cx).store;
            if !in_window_space(b, window_id, b.groups.get(&group).map(|g| &g.space_id)) {
                return;
            }
            match choice.as_str() {
                "rename" => return begin_rename_in(shell, window_id, &format!("g:{group}"), cx),
                "copy" | "copyMd" => {
                    let b = &shell.read(cx).store;
                    let ids = b
                        .groups
                        .get(&group)
                        .map(|g| g.tab_ids.clone())
                        .unwrap_or_default();
                    let text = links(b, &ids, choice == "copyMd");
                    return crate::site::copy_text(&text, cx);
                }
                "newTab" => {
                    let w = window_id.to_owned();
                    return update_store(shell, cx, |b| b.open_new_tab_panel(&w, Some(&group)));
                }
                _ => {}
            }
            edit(shell, window_id, cx, |b, _| {
                let g = b.groups.get(&group).cloned();
                match choice.as_str() {
                    "pin" => b.update_group(
                        &group,
                        GroupPatch {
                            pinned: Some(!g.as_ref().is_some_and(|g| g.pinned)),
                            ..Default::default()
                        },
                    ),
                    "collapse" => b.update_group(
                        &group,
                        GroupPatch {
                            collapsed: Some(!g.as_ref().is_some_and(|g| g.collapsed)),
                            ..Default::default()
                        },
                    ),
                    "ungroup" => b.ungroup(&group),
                    "bookmarkBar" => b.move_group_to_bookmarks_bar(&group),
                    "close" => b.close_group(&group),
                    "delete" => b.delete_group(&group),
                    other => {
                        if let Some(color) = other.strip_prefix("color:") {
                            let color = (!color.is_empty()).then(|| color.to_owned());
                            b.update_group(
                                &group,
                                GroupPatch {
                                    color: Some(color),
                                    ..Default::default()
                                },
                            );
                        }
                    }
                }
            });
        },
    );
}

/// A folder's menu (openFolderMenu).
pub fn folder_menu(shell: &Entity<Shell>, window_id: &str, folder_id: &str, cx: &mut App) {
    let items = {
        let b = &shell.read(cx).store;
        let Some(f) = b.pinned_folders.get(folder_id) else {
            return;
        };
        let members = !b.folder_tab_ids(folder_id, true).is_empty();
        let depth = bay_state::store::folder_depth(&b.pinned_folders, folder_id);
        let mut items = vec![
            item(
                "collapse",
                if f.collapsed {
                    "Open Folder"
                } else {
                    "Close Folder"
                },
                if f.collapsed { "folder" } else { "folder.fill" },
            ),
            item("rename", "Rename…", "character.cursor.ibeam"),
        ];
        if f.icon.is_some() {
            items.push(item("resetIcon", "Reset Icon", "arrow.counterclockwise"));
        }
        items.push(MenuItem::separator());
        items.push(
            item("newFolder", "New Folder Inside", "folder.badge.plus")
                .enabled(depth < bay_state::store::MAX_FOLDER_DEPTH),
        );
        items.push(
            MenuItem::submenu(
                "Move to Folder",
                folder_items(b, window_id, "folder:", Some(folder_id)),
            )
            .symbol("folder"),
        );
        if f.parent_id.is_some() {
            items.push(item("moveOut", "Move Out of Folder", "folder.badge.minus"));
        }
        items.push(item("copy", "Copy All Links", "link").enabled(members));
        items.push(
            item(
                "copyMd",
                "Copy All Links as Markdown",
                "text.badge.checkmark",
            )
            .enabled(members),
        );
        let private = bay_state::store::is_incognito_space(&f.space_id)
            || b.windows.get(window_id).is_some_and(|w| w.incognito);
        if !private {
            items.push(item("share", "Share Folder…", "square.and.arrow.up").enabled(members));
            items.extend(crate::sharing::folders::menu_items(folder_id, cx));
        }
        items.push(MenuItem::separator());
        items.push(item("delete", "Remove Folder", "trash"));
        items
    };
    let folder = folder_id.to_owned();
    open_popup(
        shell,
        window_id,
        items,
        cx,
        move |shell, window_id, choice, cx| {
            let b = &shell.read(cx).store;
            if !in_window_space(
                b,
                window_id,
                b.pinned_folders.get(&folder).map(|f| &f.space_id),
            ) {
                return;
            }
            match choice.as_str() {
                "rename" => return begin_rename_in(shell, window_id, &format!("f:{folder}"), cx),
                "share" => {
                    return crate::sharing::share_collection(
                        &crate::library_host::host(shell),
                        window_id,
                        bay_runtime::sharing::collections::CollectionSource::Folder(folder),
                        cx,
                    );
                }
                shared if shared.starts_with("shared:") => {
                    return crate::sharing::folders::run_menu(
                        &crate::library_host::host(shell),
                        window_id,
                        &folder,
                        shared,
                        cx,
                    );
                }
                "copy" | "copyMd" => {
                    let b = &shell.read(cx).store;
                    let text = links(b, &b.folder_tab_ids(&folder, true), choice == "copyMd");
                    return crate::site::copy_text(&text, cx);
                }
                _ => {}
            }
            edit(shell, window_id, cx, |b, w| {
                let f = b.pinned_folders.get(&folder).cloned();
                match choice.as_str() {
                    "collapse" => b.update_pinned_folder(
                        &folder,
                        None,
                        None,
                        Some(!f.as_ref().is_some_and(|f| f.collapsed)),
                    ),
                    "resetIcon" => b.update_pinned_folder(&folder, None, Some(None), None),
                    "newFolder" => {
                        crate::feature_metrics::new_folder(
                            b,
                            w,
                            &[],
                            "New Folder",
                            Some(&folder),
                            None,
                            None,
                        );
                    }
                    "moveOut" => {
                        let grand = f
                            .and_then(|f| f.parent_id)
                            .and_then(|p| b.pinned_folders.get(&p))
                            .and_then(|p| p.parent_id.clone());
                        b.move_pinned_folder(&folder, None, Some(grand.as_deref()));
                    }
                    "delete" => b.delete_pinned_folder(&folder),
                    other => {
                        if let Some(target) = other.strip_prefix("folder:") {
                            let parent = if target == "new" {
                                crate::feature_metrics::new_folder(
                                    b,
                                    w,
                                    &[],
                                    "New Folder",
                                    None,
                                    None,
                                    None,
                                )
                            } else {
                                Some(target.to_owned())
                            };
                            b.move_pinned_folder(&folder, None, Some(parent.as_deref()));
                        }
                    }
                }
            });
        },
    );
}

/// The space's menu (SpaceSwitcher.tsx, its title's ellipsis).
pub fn space_menu(shell: &Entity<Shell>, window_id: &str, space_id: &str, cx: &mut App) {
    let more_than_one = shell.read(cx).store.space_order.len() > 1;
    let items = vec![
        item("rename", "Rename…", "character.cursor.ibeam"),
        item("icon", "Change Icon…", "face.smiling"),
        item("look", "Edit Theme…", "paintpalette"),
        item("overview", "All Spaces…", "square.grid.2x2"),
        item("space-copy", "Save Pins as Folder…", "folder.badge.plus").enabled(
            shell
                .read(cx)
                .store
                .windows
                .get(window_id)
                .is_some_and(|w| !w.incognito && !w.is_small()),
        ),
        item("space-export", "Export Space…", "square.and.arrow.up"),
        item("space-import", "Import Space…", "square.and.arrow.down"),
        MenuItem::separator(),
        item("newFolder", "New Folder", "folder.badge.plus"),
        crate::live::menus::new_folder_item(),
        MenuItem::submenu(
            "Export Pinned Tabs",
            vec![
                MenuItem::action("export:html", "This Space as Bookmarks…"),
                MenuItem::action("export:all", "All Spaces as Bookmarks…").enabled(more_than_one),
                MenuItem::action("export:json", "This Space as JSON…"),
            ],
        ),
        MenuItem::separator(),
        item("settings", "Settings…", "gearshape"),
        item("delete", "Delete Space…", "trash").enabled(more_than_one),
    ];
    let space = space_id.to_owned();
    open_popup(
        shell,
        window_id,
        items,
        cx,
        move |shell, window_id, choice, cx| {
            let space_id = space.as_str();
            if !shell.read(cx).store.spaces.contains_key(space_id) {
                return;
            }
            if choice == "space-copy" {
                return super::space_copy::open(shell, window_id, space_id, None, cx);
            }
            if matches!(choice.as_str(), "space-export" | "space-import") {
                return super::portable::open(
                    shell,
                    window_id,
                    (choice == "space-export").then_some(space_id),
                    cx,
                );
            }
            if choice == "overview" {
                return shell.update(cx, |shell, cx| {
                    shell.requests.ask(window_id, WindowRequest::Overview);
                    shell.changed(cx);
                });
            }
            if choice.starts_with("export:") {
                return crate::library::export_pinned(
                    &crate::library_host::host(shell),
                    window_id,
                    space_id,
                    &choice,
                    cx,
                );
            }
            if choice.starts_with("live:") {
                update_store(shell, cx, |b| {
                    crate::feature_metrics::switch(b, "sidebar", window_id, space_id)
                });
                let shown = shell.read(cx).store.window_showing(window_id, space_id);
                crate::live::menus::run_new_folder(&crate::live::host(cx), &shown, &choice, cx);
                return;
            }
            match choice.as_str() {
                "settings" => {
                    return crate::settings_host::open(shell, Some("spaces"), Some(space_id), cx);
                }
                "icon" => {
                    return crate::space_panel_host::open_icon(shell, window_id, space_id, cx);
                }
                "rename" | "look" => {
                    let w = window_id.to_owned();
                    return shell.update(cx, |shell, cx| {
                        shell.sheets.space = Some(SpaceEdit {
                            window: w,
                            space: Some(space),
                            at_look: choice == "look",
                        });
                        shell.changed(cx);
                    });
                }
                "delete" => return crate::prompts::delete_space(shell, window_id, &space, cx),
                _ => {}
            }
            edit(shell, window_id, cx, |b, w| {
                if choice == "newFolder" {
                    crate::feature_metrics::switch(b, "sidebar", w, &space);
                    let shown = b.window_showing(w, &space);
                    crate::feature_metrics::new_folder(
                        b,
                        &shown,
                        &[],
                        "New Folder",
                        None,
                        Some(&space),
                        None,
                    );
                }
            });
        },
    );
}

/// The sidebar's own menu, on its empty room (openSidebarMenu).
pub fn sidebar_menu(shell: &Entity<Shell>, window_id: &str, cx: &mut App) {
    let b = &shell.read(cx).store;
    let Some(window) = b.windows.get(window_id) else {
        return;
    };
    let view = b.view_tab_ids(window_id, None);
    let muted = !view.is_empty()
        && view
            .iter()
            .all(|id| b.tabs.get(id).is_some_and(|t| t.muted));
    let mut items = vec![
        item("newTab", "New Tab", "plus").shortcut("t", &["command"]),
        item("search", "Search Tabs…", "magnifyingglass").shortcut("a", &["shift", "command"]),
        MenuItem::separator(),
        item(
            "clean",
            &bay_runtime::cleanup::inactive_label(b, window_id),
            "wand.and.stars",
        )
        .enabled(b.clean_up_hours(&window.space_id).is_some())
        .shortcut("k", &["option", "command"]),
        item("duplicates", "Review duplicates…", "square.stack")
            .enabled(!b.duplicate_groups(window_id, &window.space_id).is_empty()),
        item("tidy", "Group tabs", "rectangle.stack"),
        item(
            "mute",
            if muted {
                "Unmute All Tabs"
            } else {
                "Mute All Tabs"
            },
            if muted {
                "speaker.wave.2"
            } else {
                "speaker.slash"
            },
        ),
        item("closeAll", "Close All Tabs", "xmark").shortcut("k", &["shift", "command"]),
        MenuItem::separator(),
        item("newFolder", "New Folder", "folder.badge.plus"),
        crate::live::menus::new_folder_item(),
    ];
    let current = shell.read(cx);
    if current
        .store
        .windows
        .get(window_id)
        .is_some_and(|w| !w.incognito)
    {
        let mut unfinished = current
            .store
            .view_tab_ids(window_id, None)
            .into_iter()
            .filter_map(|id| {
                let tab = current.store.tabs.get(&id)?;
                let percent = current.reading_percent(&id, true);
                (percent > 0).then_some((tab, percent))
            })
            .collect::<Vec<_>>();
        unfinished.sort_by(|(a, _), (b, _)| b.last_active_at.0.total_cmp(&a.last_active_at.0));
        items.push(MenuItem::separator());
        for (tab, percent) in unfinished.into_iter().take(3) {
            let title = tab_title(tab).chars().take(44).collect::<String>();
            items.push(item(
                &format!("reading:{}", tab.id),
                &format!("Continue Reading · {title} ({percent}%)"),
                "book",
            ));
        }
        items.push(
            item("readingProgress", "Remember Reading Progress", "book")
                .checked(current.reading.enabled()),
        );
        items.push(MenuItem::separator());
        items.push(item("theme", "Edit Theme…", "paintpalette"));
    }
    if let Some(synced) = crate::sync::menu::for_window(shell, window_id, cx) {
        items.insert(1, synced);
    }
    open_popup(
        shell,
        window_id,
        items,
        cx,
        move |shell, window_id, choice, cx| {
            if crate::sync::menu::open(shell, window_id, &choice, cx) {
                return;
            }
            if crate::live::menus::run_new_folder(&crate::live::host(cx), window_id, &choice, cx) {
                return;
            }
            if choice == "readingProgress" {
                shell.read(cx).toggle_reading();
                cx.refresh_windows();
                return;
            }
            if let Some(id) = choice.strip_prefix("reading:") {
                let current = shell.read(cx);
                if current.reading_percent(id, true) > 0
                    && current
                        .store
                        .view_tab_ids(window_id, None)
                        .iter()
                        .any(|t| t == id)
                {
                    update_store(shell, cx, |b| b.activate(id, Some(window_id)));
                }
                return;
            }
            if choice == "newTab" {
                let w = window_id.to_owned();
                return update_store(shell, cx, |b| b.open_new_tab_panel(&w, None));
            }
            if choice == "search" {
                return update_store(shell, cx, |b| b.open_search_tabs(window_id));
            }
            if choice == "theme" {
                let w = window_id.to_owned();
                return shell.update(cx, |shell, cx| {
                    if let Some(space) = shell.store.windows.get(&w).map(|w| w.space_id.clone()) {
                        shell.sheets.space = Some(SpaceEdit {
                            window: w,
                            space: Some(space),
                            at_look: true,
                        });
                        shell.changed(cx);
                    }
                });
            }
            if choice == "tidy" {
                return crate::tidy::tidy_tabs(window_id, cx);
            }
            if choice == "clean" {
                return shell.update(cx, |shell, _| {
                    shell.request_archive(
                        window_id,
                        bay_state::model::CleanupSource::Inactive,
                        None,
                    )
                });
            }
            if choice == "duplicates" {
                return super::overflow::duplicates(shell, window_id, None, cx);
            }
            edit(shell, window_id, cx, |b, w| match choice.as_str() {
                "mute" => {
                    let view = b.view_tab_ids(w, None);
                    b.set_muted(&view, !muted);
                }
                "closeAll" => {
                    let all: Vec<String> = b
                        .view_tab_ids(w, None)
                        .into_iter()
                        .filter(|id| !b.in_pinned_container(id))
                        .collect();
                    b.close_tabs(&all);
                }
                "newFolder" => {
                    crate::feature_metrics::new_folder(b, w, &[], "New Folder", None, None, None);
                }
                _ => {}
            });
        },
    );
}

/// Renaming a row from a menu: the window's view starts it.
fn begin_rename_in(shell: &Entity<Shell>, window_id: &str, key: &str, cx: &mut App) {
    shell.update(cx, |shell, cx| {
        shell
            .requests
            .ask(window_id, WindowRequest::Rename(key.to_owned()));
        shell.changed(cx);
    });
}
