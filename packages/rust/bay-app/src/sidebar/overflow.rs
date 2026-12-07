//! The New Tab row's ⌄ menu (sidebar/contextMenus.ts openOverflowMenu): Search Tabs, the open tabs, synced devices,
//! what was closed, cleaned or deleted lately, Clean Up, Tidy, and muting or closing every tab.

use bay_runtime::sidebar_overflow::{
    Entry, deleted_groups, plural, recently_cleaned, recently_closed,
};
use bay_widgets::MenuItem;
use gpui::{App, Entity};
use serde_json::json;

use super::tab_title;
use crate::app::{Shell, update_store};

fn entries(list: Vec<Entry>) -> Vec<MenuItem> {
    list.into_iter()
        .map(|e| {
            let item = MenuItem::action(e.id, e.title);
            match e.symbol {
                Some(symbol) => item.symbol(symbol),
                None => item,
            }
        })
        .collect()
}

fn empty() -> MenuItem {
    MenuItem::action("none", "Empty").enabled(false)
}

pub fn open(shell: &Entity<Shell>, window_id: &str, cx: &mut App) {
    let items = {
        let b = &shell.read(cx).store;
        let Some(w) = b.windows.get(window_id) else {
            return;
        };
        let view = b.view_tab_ids(window_id, None);
        let muted = !view.is_empty()
            && view
                .iter()
                .all(|id| b.tabs.get(id).is_some_and(|t| t.muted));
        let active = w.active_tab_ids.get(&w.space_id).cloned();
        let open: Vec<MenuItem> = view
            .iter()
            .filter_map(|id| b.tabs.get(id))
            .map(|t| {
                MenuItem::action(format!("tab:{}", t.id), tab_title(t))
                    .checked(active.as_deref() == Some(t.id.as_str()))
            })
            .collect();
        let closed = recently_closed(b, &w.space_id);
        let (cleaned, cleaned_count) = recently_cleaned(b, window_id);
        let deleted = deleted_groups(b);
        let daily = b
            .settings
            .value("cleanUpInactiveTabsAfterHours")
            .is_some_and(|v| !v.is_null());
        let mut items = vec![
            MenuItem::action("search", "Search Tabs…")
                .symbol("magnifyingglass")
                .shortcut("a", &["shift", "command"]),
            MenuItem::separator(),
            MenuItem::submenu("Open Tabs", open.clone())
                .symbol("square.stack")
                .enabled(!open.is_empty()),
        ];
        if let Some(synced) = crate::sync::menu::for_window(shell, window_id, cx) {
            items.push(synced);
        }
        let closed_on = !closed.is_empty();
        let closed = entries(closed);
        items.push(
            MenuItem::submenu(
                "Recently Closed",
                if closed.is_empty() {
                    vec![empty()]
                } else {
                    closed
                },
            )
            .symbol("clock.arrow.circlepath")
            .enabled(closed_on),
        );
        let cleaned_on = !cleaned.is_empty();
        let mut cleaned = entries(cleaned);
        if cleaned.is_empty() {
            cleaned.push(empty());
        } else {
            cleaned.push(MenuItem::separator());
            cleaned.push(MenuItem::action(
                "restoreAll",
                format!("Restore {}", plural(cleaned_count, "Tab")),
            ));
        }
        items.push(
            MenuItem::submenu("Recently Cleaned", cleaned)
                .symbol("wand.and.stars")
                .enabled(cleaned_on),
        );
        if !deleted.is_empty() {
            items.push(
                MenuItem::submenu("Recently Deleted Groups", entries(deleted)).symbol("trash"),
            );
        }
        items.extend([
            MenuItem::separator(),
            MenuItem::action("clean", "Clean Up Tabs")
                .symbol("wand.and.stars")
                .shortcut("k", &["option", "command"]),
            MenuItem::action("daily", "Clean Up Daily").checked(daily),
            MenuItem::action("tidy", "Tidy Tabs").symbol("rectangle.stack"),
            MenuItem::separator(),
            MenuItem::action(
                "mute",
                if muted {
                    "Unmute All Tabs"
                } else {
                    "Mute All Tabs"
                },
            )
            .symbol(if muted {
                "speaker.wave.2"
            } else {
                "speaker.slash"
            }),
            MenuItem::action("closeAll", "Close All Tabs")
                .symbol("xmark")
                .shortcut("k", &["shift", "command"]),
        ]);
        (items, muted, daily)
    };
    let (items, muted, daily) = items;
    let Some(parent) = crate::platform::menus::MenuParent::for_browser(shell.read(cx), window_id)
    else {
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
        run(&shell, &window_id, &choice, muted, daily, cx);
    });
}

fn run(
    shell: &Entity<Shell>,
    window_id: &str,
    choice: &str,
    muted: bool,
    daily: bool,
    cx: &mut App,
) {
    if crate::sync::menu::open(shell, window_id, choice, cx) {
        return;
    }
    if choice == "tidy" {
        return crate::tidy::tidy_tabs(window_id, cx);
    }
    let w = window_id.to_owned();
    update_store(shell, cx, |b| {
        if let Some(tab) = choice.strip_prefix("tab:") {
            b.activate(tab, Some(&w));
        } else if let Some(entry) = choice.strip_prefix("restore:") {
            b.restore_closed(entry, Some(&w));
        } else if let Some(entry) = choice.strip_prefix("cleaned:") {
            b.restore_cleaned(Some(entry), Some(&w));
        } else {
            match choice {
                "search" => b.open_search_tabs(&w),
                "restoreAll" => {
                    b.restore_cleaned(None, Some(&w));
                }
                "clean" => {
                    b.clean_up_tabs(&w, None, None);
                }
                "daily" => b.update_settings([(
                    "cleanUpInactiveTabsAfterHours".to_owned(),
                    if daily { json!(null) } else { json!(24) },
                )]),
                "mute" => {
                    let view = b.view_tab_ids(&w, None);
                    b.set_muted(&view, !muted);
                }
                "closeAll" => {
                    let all: Vec<String> = b
                        .view_tab_ids(&w, None)
                        .into_iter()
                        .filter(|id| !b.in_pinned_container(id))
                        .collect();
                    b.close_tabs(&all);
                }
                _ => {}
            }
        }
    });
}
