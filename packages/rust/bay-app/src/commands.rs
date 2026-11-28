//! The app's commands, as the menu bar and shortcuts name them (apps/browser/src/lib/appCommands.ts dispatchCommand).
//! A command acts on the focused window and its shown tab. `RUNS` lists the ones the GPUI app has so far: the menu bar
//! keeps the others disabled.

use std::collections::BTreeMap;

use bay_state::Browser;
use bay_state::store::{CreateWindow, NewTab};
use bay_widgets::MenuState;
use serde_json::json;

use crate::app::Shell;

/// The commands this build runs.
const RUNS: &[&str] = &[
    "newTab",
    "newWindow",
    "newIncognitoWindow",
    "reopenClosedTab",
    "reopenClosedWindow",
    "restoreClosed",
    "focusCommandBar",
    "closeTab",
    "closeWindow",
    "stop",
    "reload",
    "forceReload",
    "back",
    "forward",
    "nextTab",
    "previousTab",
    "selectTab",
    "selectLastTab",
    "moveTabDown",
    "moveTabUp",
    "togglePin",
    "togglePinRow",
    "duplicateTab",
    "toggleSidebar",
    "toggleTabLayout",
    "toggleSidebarPosition",
    "toggleAddressBar",
    "toggleFullUrl",
    "zoomIn",
    "zoomOut",
    "zoomReset",
    "devTools",
    "toggleDevTools",
    "viewSource",
    "print",
    "mergeAllWindows",
    "switchSpace",
    "nextSpace",
    "previousSpace",
    "moveTabToSpace",
    "moveTabToWindow",
];

fn split(id: &str) -> (&str, Option<&str>) {
    match id.split_once('|') {
        Some((command, arg)) => (command, Some(arg)),
        None => (id, None),
    }
}

pub fn runs(command: &str) -> bool {
    RUNS.contains(&command)
}

/// The focused window, else the frontmost one (store/model.ts resolveWindowId).
fn window_of(b: &Browser) -> Option<String> {
    b.resolve_window_id(None)
}

pub fn run(shell: &mut Shell, id: &str) {
    let (command, arg) = split(id);
    let b = &mut shell.store;
    // The commands that need no window.
    match command {
        "newWindow" => {
            b.create_window(CreateWindow {
                space_id: arg.map(str::to_owned),
                ..Default::default()
            });
            return;
        }
        "newIncognitoWindow" => {
            b.create_window(CreateWindow {
                incognito: true,
                ..Default::default()
            });
            return;
        }
        "reopenClosedWindow" => return b.reopen_closed_window(),
        "toggleSidebarPosition" => {
            let right = b.settings.str("sidebarPosition") == Some("right");
            return b.update_settings([(
                "sidebarPosition".to_owned(),
                json!(if right { "left" } else { "right" }),
            )]);
        }
        "toggleAddressBar" => {
            let sidebar = b.settings.str("addressBar") == Some("sidebar");
            return b.update_settings([(
                "addressBar".to_owned(),
                json!(if sidebar { "toolbar" } else { "sidebar" }),
            )]);
        }
        "toggleFullUrl" => {
            let full = b
                .settings
                .value("showFullUrl")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            return b.update_settings([("showFullUrl".to_owned(), json!(!full))]);
        }
        _ => {}
    }
    let Some(window_id) = window_of(b) else {
        match command {
            "newTab" => {
                let w = b.create_window(CreateWindow::default());
                b.open_new_tab_panel(&w, None);
            }
            "reopenClosedTab" => b.reopen_closed(None),
            "restoreClosed" => {
                if let Some(entry) = arg {
                    b.restore_closed(entry, None);
                }
            }
            _ => {}
        }
        return;
    };
    let tab_id = b.active_tab_id(&window_id, None);
    let tab = tab_id.as_ref().and_then(|id| b.tabs.get(id)).cloned();
    let page = tab.clone().filter(|t| !t.url.is_empty());
    match command {
        "newTab" => b.open_new_tab_panel(&window_id, None),
        "reopenClosedTab" => {
            // A peek closed last comes back over its tab, as Arc's.
            if !b.reopen_peek(&window_id) {
                b.reopen_closed(Some(&window_id));
            }
        }
        "restoreClosed" => {
            if let Some(entry) = arg {
                b.restore_closed(entry, Some(&window_id));
            }
        }
        "focusCommandBar" => {
            let url = page.as_ref().map(|t| t.url.clone()).unwrap_or_default();
            b.open_panel(&window_id, &url);
        }
        "closeTab" => {
            let find_open = tab_id
                .as_ref()
                .and_then(|id| b.find.get(id))
                .is_some_and(|f| f.open);
            if b.window_ui.get(&window_id).is_some_and(|ui| ui.panel.open) {
                b.close_panel(&window_id);
            } else if let (true, Some(id)) = (find_open, &tab_id) {
                b.set_find(id, |find| find.open = false);
            } else if let Some(id) = &tab_id {
                b.close_tab(id);
            }
        }
        "closeWindow" => b.close_window(&window_id),
        "stop" => shell.page_command(&window_id, "stop"),
        "reload" => shell.page_command(&window_id, "reload"),
        "forceReload" => shell.page_command(&window_id, "reloadIgnoringCache"),
        "back" => shell.page_command(&window_id, "back"),
        "forward" => shell.page_command(&window_id, "forward"),
        "print" => shell.page_command(&window_id, "print"),
        "devTools" | "toggleDevTools" => shell.page_command(&window_id, "devTools"),
        "zoomIn" if page.is_some() => shell.page_zoom(&window_id, 1),
        "zoomOut" if page.is_some() => shell.page_zoom(&window_id, -1),
        "zoomReset" if page.is_some() => shell.page_zoom(&window_id, 0),
        "nextTab" => b.cycle(&window_id, 1),
        "previousTab" => b.cycle(&window_id, -1),
        "selectTab" | "selectLastTab" => {
            let rows = b.numbered_tabs(&window_id);
            let at = if command == "selectLastTab" {
                rows.last()
            } else {
                arg.and_then(|n| n.parse::<usize>().ok())
                    .and_then(|n| rows.get(n.wrapping_sub(1)))
            };
            if let Some(id) = at.cloned() {
                b.activate(&id, Some(&window_id));
            }
        }
        "moveTabDown" | "moveTabUp" => {
            if let Some(t) = &tab {
                let section: Vec<String> = b
                    .view_tab_ids(&window_id, Some(&t.space_id))
                    .into_iter()
                    .filter(|id| b.tabs.get(id).is_some_and(|o| o.pinned == t.pinned))
                    .collect();
                let at = section.iter().position(|id| *id == t.id).unwrap_or(0) as isize
                    + if command == "moveTabDown" { 1 } else { -1 };
                if at >= 0 && (at as usize) < section.len() {
                    b.move_tab(&t.id, at as usize);
                }
            }
        }
        "togglePin" => {
            if let Some(t) = &tab {
                b.toggle_pin(&t.id);
            }
        }
        "togglePinRow" => {
            if let Some(t) = &tab {
                b.pin_rows(std::slice::from_ref(&t.id), !t.is_row());
            }
        }
        "duplicateTab" => {
            if let Some(t) = &tab {
                b.duplicate_tab(&t.id);
            }
        }
        "toggleSidebar" => b.toggle_sidebar(&window_id),
        "toggleTabLayout" => b.toggle_tab_layout(&window_id),
        "viewSource" => {
            if let Some(t) =
                page.filter(|t| t.url.starts_with("http") || t.url.starts_with("file:"))
            {
                b.new_tab(
                    &window_id,
                    NewTab {
                        url: Some(format!("view-source:{}", t.url)),
                        opener_id: Some(t.id.clone()),
                        space_id: Some(t.space_id.clone()),
                        ..Default::default()
                    },
                );
            }
        }
        "mergeAllWindows" => b.merge_all_windows(&window_id),
        "switchSpace" => {
            if let Some(space) = arg {
                b.switch_space(&window_id, space);
            }
        }
        "nextSpace" | "previousSpace" => {
            if let Some(space) =
                space_after(b, &window_id, if command == "nextSpace" { 1 } else { -1 })
            {
                b.switch_space(&window_id, &space);
            }
        }
        "moveTabToSpace" => {
            if let (Some(t), Some(space)) = (&tab, arg.filter(|a| *a != "new")) {
                b.move_tab_to_space(&t.id, space, Some(&window_id));
            }
        }
        "moveTabToWindow" => {
            if let (Some(t), Some(to)) = (&tab, arg) {
                let target = (to != "new").then_some(to);
                b.move_tabs_to_window(std::slice::from_ref(&t.id), target);
            }
        }
        _ => {}
    }
}

/// The space after (or before) the window's, round the list (lib/actions.ts cycleTarget).
fn space_after(b: &Browser, window_id: &str, delta: isize) -> Option<String> {
    let w = b.windows.get(window_id)?;
    if w.incognito || b.space_order.len() < 2 {
        return None;
    }
    let len = b.space_order.len() as isize;
    let at = b.space_order.iter().position(|id| *id == w.space_id)? as isize;
    b.space_order
        .get(((at + delta).rem_euclid(len)) as usize)
        .cloned()
}

/// Every bar command's state: the ones this build doesn't run are off, the rest follow the window and its tab.
pub fn states(b: &Browser) -> BTreeMap<String, MenuState> {
    let window = window_of(b);
    let tab = window
        .as_ref()
        .and_then(|w| b.active_tab_id(w, None))
        .and_then(|id| b.tabs.get(&id));
    let live = tab.and_then(|t| b.live.get(&t.id));
    let page = tab.is_some_and(|t| !t.url.is_empty());
    let main = window
        .as_ref()
        .and_then(|w| b.windows.get(w))
        .is_some_and(|w| !w.incognito && !w.is_small());
    crate::menu_bar::command_ids(b)
        .into_iter()
        .map(|id| {
            let (command, _) = split(&id);
            let enabled = runs(command)
                && match command {
                    "back" => live.is_some_and(|l| l.can_go_back),
                    "forward" => live.is_some_and(|l| l.can_go_forward),
                    "stop" => live.is_some_and(|l| l.is_loading),
                    "reload" | "forceReload" | "zoomIn" | "zoomOut" | "zoomReset" | "print"
                    | "viewSource" => page,
                    "closeTab" | "togglePin" | "togglePinRow" | "duplicateTab" | "moveTabDown"
                    | "moveTabUp" | "moveTabToWindow" => tab.is_some(),
                    "moveTabToSpace" => tab.is_some() && main,
                    "nextSpace" | "previousSpace" | "switchSpace" => main,
                    "closeWindow" | "toggleSidebar" | "nextTab" | "previousTab" | "selectTab"
                    | "selectLastTab" | "mergeAllWindows" | "toggleTabLayout"
                    | "focusCommandBar" | "devTools" | "toggleDevTools" => window.is_some(),
                    "reopenClosedWindow" => !b.closed_windows.is_empty(),
                    _ => true,
                };
            (
                id,
                MenuState {
                    enabled: Some(enabled),
                    ..Default::default()
                },
            )
        })
        .collect()
}
