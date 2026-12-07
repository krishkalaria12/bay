//! The sidebar's Library button (components/library/LibraryButton.tsx): shows the Library, or puts it away from the
//! sidebar; its menu opens it either way and picks where it opens; a bar under it shows downloads in progress. Resting
//! on it shows the newest media and finished downloads over it (recent.rs).

use bay_theme::Theme;
use bay_widgets::{Icon, MenuItem, color};
use gpui::{
    App, Div, Entity, InteractiveElement, MouseButton, ParentElement, SharedString, Stateful,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px, relative,
};

use super::recent;
use crate::app::{Shell, update_store};

/// The button, 28 points square, for the sidebar's foot to place.
pub fn library_button(
    shell: &Entity<Shell>,
    window_id: &str,
    theme: &Theme,
    cx: &mut App,
) -> Stateful<Div> {
    let preview = recent::preview(shell, window_id, theme, cx);
    let (private, running, fraction, all_paused) = {
        let b = &shell.read(cx).store;
        let private = !bay_runtime::library::lists::public_window(b, window_id);
        let running: Vec<_> = b
            .downloads_in(window_id)
            .into_iter()
            .filter(|d| d.state == "downloading")
            .collect();
        let total: f64 = running
            .iter()
            .map(|d| d.total.map_or(0., |n| n.0.max(0.)))
            .sum();
        let received: f64 = running
            .iter()
            .map(|d| d.received.map_or(0., |n| n.0.max(0.)))
            .sum();
        let fraction = if total > 0. {
            (received / total).min(1.)
        } else {
            0.2
        };
        let paused = running.iter().all(|d| d.paused == Some(true));
        (private, running.len(), fraction, paused)
    };
    let tooltip: SharedString = if running > 0 {
        format!("Library · {running} downloading").into()
    } else {
        "Library".into()
    };
    let (click_shell, click_w) = (shell.clone(), window_id.to_owned());
    let (menu_shell, menu_w) = (shell.clone(), window_id.to_owned());
    let hover_w = window_id.to_owned();
    let open = preview.is_some();
    div()
        .id("sidebar-library")
        .relative()
        .size(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7.))
        .role(gpui::Role::Button)
        .focusable()
        .tab_stop(true)
        .keyboard_click_on_key_down()
        .on_focus_visible_paint(crate::a11y::focus_ring(theme.dark))
        .aria_label("Library")
        .when(!open, |d| d.tooltip(bay_widgets::tooltip(tooltip)))
        .on_hover(move |hovered, _, cx| {
            if private {
                return;
            }
            if *hovered {
                recent::enter(&hover_w, cx);
            } else {
                recent::leave(&hover_w, cx);
            }
        })
        .hover(|b| b.bg(color(&theme.toolbar_hover)))
        .child(
            Icon::new("books.vertical")
                .size(15.)
                .color(color(&theme.icon)),
        )
        .on_click(move |_, _, cx| {
            recent::close(&click_w, cx);
            super::toggle_library(&click_shell, &click_w, cx);
        })
        .on_mouse_down(MouseButton::Right, move |_, _, cx| {
            cx.stop_propagation();
            recent::close(&menu_w, cx);
            if private {
                super::open_library(&menu_shell, Some(&menu_w), None, cx);
            } else {
                preferences(&menu_shell, &menu_w, cx);
            }
        })
        .when(running > 0, |d| {
            d.child(
                div()
                    .absolute()
                    .bottom(px(2.))
                    .left(px(5.))
                    .right(px(5.))
                    .h(px(2.))
                    .rounded(px(1.))
                    .bg(color(&theme.row_hover))
                    .child(
                        div()
                            .h_full()
                            .w(relative(fraction.max(0.08) as f32))
                            .rounded(px(1.))
                            .bg(color(if all_paused {
                                &theme.text_tertiary
                            } else {
                                &theme.accent
                            })),
                    ),
            )
        })
        .children(preview)
}

/// The button's menu (LibraryButton preferences): what its preview shows, open it here or as a page, and where it opens.
fn preferences(shell: &Entity<Shell>, window_id: &str, cx: &mut App) {
    let in_page = shell.read(cx).store.settings.str("libraryIn") == Some("page");
    let types = recent::types(window_id, cx);
    let items = [
        MenuItem::action("media", "Show Recent Media").checked(types.media),
        MenuItem::action("downloads", "Show Recent Downloads").checked(types.downloads),
        MenuItem::separator(),
        MenuItem::action("library", "Open Library"),
        MenuItem::action("libraryPage", "Open Library as Page"),
        MenuItem::submenu(
            "Open Library In",
            vec![
                MenuItem::action("in:sidebar", "Sidebar").checked(!in_page),
                MenuItem::action("in:page", "Page").checked(in_page),
            ],
        ),
    ];
    let Some(origin) = crate::platform::menus::MenuParent::for_browser(shell.read(cx), window_id)
    else {
        return;
    };
    let weak = shell.downgrade();
    let (window_id,) = (window_id.to_owned(),);
    origin.show(items.into(), cx, move |answer, cx| {
        let Ok(choice) = answer else { return };
        let Some(shell) = weak.upgrade() else { return };
        let shell = &shell;
        let window_id = window_id.as_str();
        if !shell.read(cx).store.windows.contains_key(window_id) {
            return;
        };

        match choice.as_deref() {
            Some("media") => recent::set_types(
                window_id,
                recent::Types {
                    media: !types.media,
                    ..types
                },
                cx,
            ),
            Some("downloads") => recent::set_types(
                window_id,
                recent::Types {
                    downloads: !types.downloads,
                    ..types
                },
                cx,
            ),
            Some("library") => super::open_library(shell, Some(window_id), None, cx),
            Some("libraryPage") => super::open_library_page(shell, Some(window_id), None, cx),
            Some(choice @ ("in:sidebar" | "in:page")) => {
                let value = if choice == "in:page" {
                    "page"
                } else {
                    "sidebar"
                };
                update_store(shell, cx, |b| {
                    b.update_settings([("libraryIn".to_owned(), serde_json::json!(value))])
                });
            }
            _ => {}
        }
    });
}
