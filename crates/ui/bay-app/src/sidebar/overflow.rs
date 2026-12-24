//! The New Tab row's ⌄ menu (sidebar/contextMenus.ts openOverflowMenu): Search Tabs, the open tabs, synced devices,
//! what was closed, cleaned or deleted lately, Clean Up, Tidy, and muting or closing every tab.

use std::cell::Cell;
use std::time::{Duration, Instant};

use bay_runtime::settings_panes::plural;
use bay_runtime::sidebar_overflow::{Entry, deleted_groups, recently_cleaned, recently_closed};
use bay_state::Browser;
use bay_state::model::Tab;
use bay_widgets::MenuItem;
use gpui::{AnyWindowHandle, App, Entity};
use serde_json::json;

use super::tab_title;
use crate::app::{Shell, update_store};
use crate::platform::menus::MenuParent;

const FAVICON_WAIT: Duration = Duration::from_millis(150);
const FAVICON_POLL: Duration = Duration::from_millis(15);

thread_local! {
    /// Latest overflow menu open request, so a newer click supersedes a pending favicon wait.
    static OPEN_SEQ: Cell<u64> = const { Cell::new(0) };
}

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

fn open_tab_item(tab: &Tab, checked: bool, image: Option<String>) -> MenuItem {
    let item = MenuItem::action(format!("tab:{}", tab.id), tab_title(tab)).checked(checked);
    match image {
        Some(url) => item.image(url),
        None => item,
    }
}

fn open_tabs_items(
    b: &Browser,
    window_id: &str,
    dark: bool,
    mut engine_icon: impl FnMut(&str, &str, Option<&str>) -> Option<crate::engine::Favicon>,
) -> Option<(Vec<MenuItem>, usize)> {
    let w = b.windows.get(window_id)?;
    let view = b.view_tab_ids(window_id, None);
    let active = w.active_tab_ids.get(&w.space_id).cloned();
    let mut favicons = 0;
    let open = view
        .iter()
        .filter_map(|id| b.tabs.get(id))
        .map(|t| {
            let profile = b.engine_profile(&t.space_id);
            let image = engine_icon(&profile, &t.url, t.favicon.as_deref())
                .or_else(|| crate::engine::bundled::site_icon(&t.url, dark))
                .and_then(|icon| crate::engine::menu_image_url(&icon));
            if image.is_some() {
                favicons += 1;
            }
            open_tab_item(t, active.as_deref() == Some(t.id.as_str()), image)
        })
        .collect();
    Some((open, favicons))
}

struct OverflowMenu {
    items: Vec<MenuItem>,
    muted: bool,
    daily: bool,
    open_tabs: usize,
    open_favicons: usize,
}

fn still_applies(shell: &Shell, window_id: &str, origin: AnyWindowHandle, space: &str) -> bool {
    shell.window_handle(window_id) == Some(origin)
        && shell
            .store
            .windows
            .get(window_id)
            .is_some_and(|w| w.space_id == space)
}

struct PendingFavicon {
    profile: String,
    url: String,
    icon: Option<String>,
}

fn prime_favicons(shell: &mut Shell, window_id: &str) -> Option<(String, Vec<PendingFavicon>)> {
    let b = &shell.store;
    let engine = &mut shell.engine;
    let w = b.windows.get(window_id)?;
    let space = w.space_id.clone();
    let mut missed = Vec::new();
    for id in b.view_tab_ids(window_id, None) {
        let Some(t) = b.tabs.get(&id) else {
            continue;
        };
        let profile = b.engine_profile(&t.space_id);
        if engine
            .favicon(&profile, &t.url, t.favicon.as_deref())
            .is_none()
        {
            missed.push(PendingFavicon {
                profile,
                url: t.url.clone(),
                icon: t.favicon.clone(),
            });
        }
    }
    engine.flush();
    missed
        .retain(|item| engine.has_pending_favicon(&item.profile, &item.url, item.icon.as_deref()));
    Some((space, missed))
}

fn build_menu(
    shell: &mut Shell,
    window_id: &str,
    dark: bool,
    synced: Option<MenuItem>,
) -> Option<OverflowMenu> {
    let b = &shell.store;
    let engine = &mut shell.engine;
    let w = b.windows.get(window_id)?;
    let view = b.view_tab_ids(window_id, None);
    let muted = !view.is_empty()
        && view
            .iter()
            .all(|id| b.tabs.get(id).is_some_and(|t| t.muted));
    let (open, open_favicons) = open_tabs_items(b, window_id, dark, |profile, url, favicon| {
        engine.favicon(profile, url, favicon)
    })?;
    let open_tabs = open.len();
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
        MenuItem::submenu("Open Tabs", open)
            .symbol("square.stack")
            .enabled(open_tabs > 0),
    ];
    if let Some(synced) = synced {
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
        items.push(MenuItem::submenu("Recently Deleted Groups", entries(deleted)).symbol("trash"));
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
    Some(OverflowMenu {
        items,
        muted,
        daily,
        open_tabs,
        open_favicons,
    })
}

fn present(
    parent: MenuParent,
    origin: AnyWindowHandle,
    space: String,
    shell: &Entity<Shell>,
    window_id: &str,
    dark: bool,
    cx: &mut App,
) {
    let synced = crate::sync::menu::for_window(shell, window_id, cx);
    let Some(menu) = shell.update(cx, |shell, _| {
        if !still_applies(shell, window_id, origin, &space) {
            return None;
        }
        build_menu(shell, window_id, dark, synced)
    }) else {
        return;
    };
    if menu.open_tabs > 0 && crate::feature_metrics::counted(&shell.read(cx).store, window_id) {
        crate::diagnostics::add("open_tabs_menu_tabs", menu.open_tabs as u64);
        crate::diagnostics::add("open_tabs_menu_favicons", menu.open_favicons as u64);
    }
    let window_id = window_id.to_owned();
    let weak = shell.downgrade();
    parent.show(menu.items, cx, move |answer, cx| {
        let Ok(Some(choice)) = answer else { return };
        let Some(shell) = weak.upgrade() else { return };
        if !still_applies(shell.read(cx), &window_id, origin, &space) {
            return;
        }
        run(&shell, &window_id, &choice, menu.muted, menu.daily, cx);
    });
}

pub fn open(shell: &Entity<Shell>, window_id: &str, cx: &mut App) {
    let seq = OPEN_SEQ.with(|c| {
        let next = c.get().wrapping_add(1);
        c.set(next);
        next
    });
    let dark = crate::adaptive_dark::app_dark(&shell.read(cx).store, cx);
    let Some(parent) = shell.read(cx).menu_parent(window_id) else {
        return;
    };
    let Some(origin) = shell.read(cx).window_handle(window_id) else {
        return;
    };
    let Some((space, pending)) = shell.update(cx, |shell, _| prime_favicons(shell, window_id))
    else {
        return;
    };
    if pending.is_empty() {
        present(parent, origin, space, shell, window_id, dark, cx);
        return;
    }
    let window_id = window_id.to_owned();
    let weak = shell.downgrade();
    cx.spawn(async move |cx| {
        let deadline = Instant::now() + FAVICON_WAIT;
        loop {
            cx.background_executor().timer(FAVICON_POLL).await;
            if OPEN_SEQ.with(|c| c.get()) != seq {
                return;
            }
            let done = cx.update(|cx| {
                let shell = weak.upgrade()?;
                let shell = shell.read(cx);
                if !still_applies(shell, &window_id, origin, &space) {
                    return None;
                }
                let waiting = pending.iter().any(|item| {
                    shell
                        .engine
                        .has_pending_favicon(&item.profile, &item.url, item.icon.as_deref())
                });
                Some(!waiting)
            });
            match done {
                Some(true) => break,
                Some(false) => {
                    if Instant::now() >= deadline {
                        break;
                    }
                }
                None => return,
            }
        }
        if OPEN_SEQ.with(|c| c.get()) != seq {
            return;
        }
        let Some(shell) = weak.upgrade() else {
            return;
        };
        cx.update(|cx| present(parent, origin, space, &shell, &window_id, dark, cx));
    })
    .detach();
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
    if choice.starts_with("tab:")
        && crate::feature_metrics::counted(&shell.read(cx).store, window_id)
    {
        crate::diagnostics::hit("open_tabs_menu_selected");
    }
    update_store(shell, cx, |b| {
        if let Some(tab) = choice.strip_prefix("tab:") {
            b.activate(tab, Some(window_id));
        } else if let Some(entry) = choice.strip_prefix("restore:") {
            b.restore_closed(entry, Some(window_id));
        } else if let Some(entry) = choice.strip_prefix("cleaned:") {
            b.restore_cleaned(Some(entry), Some(window_id));
        } else {
            match choice {
                "search" => b.open_search_tabs(window_id),
                "restoreAll" => {
                    b.restore_cleaned(None, Some(window_id));
                }
                "clean" => {
                    b.clean_up_tabs(window_id, None, None);
                }
                "daily" => b.update_settings([(
                    "cleanUpInactiveTabsAfterHours".to_owned(),
                    if daily { json!(null) } else { json!(24) },
                )]),
                "mute" => {
                    let view = b.view_tab_ids(window_id, None);
                    b.set_muted(&view, !muted);
                }
                "closeAll" => {
                    let all: Vec<String> = b
                        .view_tab_ids(window_id, None)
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

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::Arc;

    use bay_state::store::{Clock, CreateWindow, NewTab, TabPatch};
    use gpui::{Image, ImageFormat};

    use super::*;

    const TINY_PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x64,
        0xF8, 0xCF, 0xC0, 0xF0, 0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0x00,
        0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    fn browser() -> (Browser, String) {
        let mut b = Browser::with_clock(
            bay_state::store::resolve_typed,
            Clock::Manual(Cell::new(1_764_000_000_000.0)),
        );
        let w = b.create_window(CreateWindow::default());
        (b, w)
    }

    #[test]
    fn open_tabs_include_site_favicons_and_preserve_active_checkmark() {
        let (mut b, w) = browser();
        let engine_tab = b
            .new_tab(
                &w,
                NewTab {
                    url: Some("https://example.com/docs".into()),
                    ..NewTab::default()
                },
            )
            .unwrap();
        b.update_tab(
            &engine_tab,
            TabPatch {
                title: Some("Example Docs".into()),
                custom_title: Some(Some("Renamed Docs".into())),
                favicon: Some(Some("https://example.com/favicon.ico".into())),
                ..Default::default()
            },
            None,
        );
        let bundled_tab = b
            .new_tab(
                &w,
                NewTab {
                    url: Some("https://github.com/krishkalaria12/bay".into()),
                    ..NewTab::default()
                },
            )
            .unwrap();
        b.update_tab(
            &bundled_tab,
            TabPatch {
                title: Some("Bay".into()),
                ..Default::default()
            },
            None,
        );
        let plain_tab = b
            .new_tab(
                &w,
                NewTab {
                    url: Some("https://no-icon.invalid/page".into()),
                    ..NewTab::default()
                },
            )
            .unwrap();
        b.update_tab(
            &plain_tab,
            TabPatch {
                title: Some("No Icon".into()),
                ..Default::default()
            },
            None,
        );
        b.activate(&engine_tab, Some(&w));

        let tiny = Arc::new(Image::from_bytes(ImageFormat::Png, TINY_PNG.to_vec()));
        let (items, favicons) = open_tabs_items(&b, &w, true, |_, url, icon| {
            (url == "https://example.com/docs" && icon == Some("https://example.com/favicon.ico"))
                .then(|| tiny.clone())
        })
        .expect("window exists");

        let find = |id: &str| {
            items
                .iter()
                .find(|item| item.id.as_deref() == Some(id))
                .expect("tab item")
        };
        let active = find(&format!("tab:{engine_tab}"));
        assert_eq!(active.title, "Renamed Docs");
        assert!(active.checked);
        assert!(
            active
                .image
                .as_deref()
                .is_some_and(|u| u.starts_with("data:image/png;base64,"))
        );

        let bundled = find(&format!("tab:{bundled_tab}"));
        assert_eq!(bundled.title, "Bay");
        assert!(!bundled.checked);
        assert!(
            bundled
                .image
                .as_deref()
                .is_some_and(|u| u.starts_with("data:image/png;base64,"))
        );

        let plain = find(&format!("tab:{plain_tab}"));
        assert_eq!(plain.title, "No Icon");
        assert!(!plain.checked);
        assert!(plain.image.is_none());
        assert!(plain.symbol.is_none());

        assert_eq!(favicons, 2);

        #[cfg(target_os = "macos")]
        {
            let described = bay_widgets::describe_menu(&[MenuItem::submenu("Open Tabs", items)]);
            let children = described[0]["children"].as_array().expect("submenu");
            let entry = |title: &str| {
                children
                    .iter()
                    .find(|item| item["title"] == title)
                    .expect("native entry")
            };
            assert_eq!(entry("Renamed Docs")["checked"], true);
            assert_eq!(entry("Renamed Docs")["image"], true);
            assert_eq!(entry("Bay")["checked"], false);
            assert_eq!(entry("Bay")["image"], true);
            assert_eq!(entry("No Icon")["checked"], false);
            assert_eq!(entry("No Icon")["image"], false);
        }
    }

    #[test]
    fn bundled_site_icon_respects_dark_appearance() {
        let (mut b, w) = browser();
        let tab = b
            .new_tab(
                &w,
                NewTab {
                    url: Some("https://github.com/krishkalaria12/bay".into()),
                    ..NewTab::default()
                },
            )
            .unwrap();
        let (light, _) = open_tabs_items(&b, &w, false, |_, _, _| None).unwrap();
        let (dark, _) = open_tabs_items(&b, &w, true, |_, _, _| None).unwrap();
        let light_img = light
            .iter()
            .find(|i| i.id.as_deref() == Some(&format!("tab:{tab}")))
            .and_then(|i| i.image.as_deref())
            .expect("light github icon");
        let dark_img = dark
            .iter()
            .find(|i| i.id.as_deref() == Some(&format!("tab:{tab}")))
            .and_then(|i| i.image.as_deref())
            .expect("dark github icon");
        assert_ne!(light_img, dark_img);
    }
}
