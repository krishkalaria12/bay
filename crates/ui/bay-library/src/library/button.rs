//! The sidebar's Library button: shows the Library, or puts it away from the
//! sidebar; its menu opens it either way and picks where it opens; a bar under it shows downloads in progress. Resting
//! on it shows the newest media and finished downloads over it (recent.rs).

use bay_theme::Theme;
use bay_theme::design::{Ground, corner};
use bay_widgets::ui::{Ring, focus_ring, ink};
use bay_widgets::{Icon, MenuItem};
use gpui::{
    App, Div, InteractiveElement, MouseButton, ParentElement, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px, relative,
};

use super::recent;
use crate::Host;
use bay_host::HostExt;

/// The button, 28 points square, for the sidebar's foot to place; `bounce` sizes its glyph as it catches a download.
pub fn library_button(
    host: &Host,
    window_id: &str,
    theme: &Theme,
    bounce: f32,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let r = theme.roles(Ground::Window);
    let open = recent::is_open(window_id, cx);
    let preview = recent::preview(host, window_id, theme, window, cx);
    let browser = host.store(cx);
    let private = !bay_runtime::library::lists::public_window(browser, window_id);
    let progress = bay_runtime::library::lists::download_progress(browser.downloads_in(window_id));
    let running = progress.count;
    let tooltip: SharedString = if running > 0 {
        format!("Library · {running} downloading").into()
    } else {
        "Library".into()
    };
    let (click_host, click_w) = (host.clone(), window_id.to_owned());
    let (menu_host, menu_w) = (host.clone(), window_id.to_owned());
    let hover_w = window_id.to_owned();
    div()
        .id("sidebar-library")
        .relative()
        .size(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(corner::CONTROL))
        .role(gpui::Role::Button)
        .focusable()
        .tab_stop(true)
        .keyboard_click_on_key_down()
        .on_focus_visible_paint(focus_ring(Ring::Around(corner::CONTROL), &r))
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
        .hover(move |d| d.bg(ink(r.control)))
        .active(move |d| d.bg(ink(r.control_pressed)))
        // Squashed as it catches a download, then stretched tall as it springs back.
        .child(
            div()
                .when(bounce != 1., |d| {
                    d.scale_xy(1. + (1. - bounce) * 0.7, bounce)
                })
                .child(Icon::new("books.vertical").size(15.).color(ink(r.icon))),
        )
        .on_click(move |_, _, cx| {
            recent::close(&click_w, cx);
            super::toggle_library(&click_host, &click_w, cx);
        })
        .on_mouse_down(MouseButton::Right, move |_, _, cx| {
            cx.stop_propagation();
            recent::close(&menu_w, cx);
            if private {
                super::open_library(&menu_host, Some(&menu_w), None, cx);
            } else {
                preferences(&menu_host, &menu_w, cx);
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
                    .rounded_full()
                    .bg(ink(r.track))
                    .child(
                        div()
                            .h_full()
                            .w(relative(progress.fraction.max(0.08) as f32))
                            .rounded_full()
                            .bg(ink(if progress.all_paused {
                                r.text_faint
                            } else {
                                r.accent
                            })),
                    ),
            )
        })
        .children(preview)
}

/// The button's menu: what its preview shows, open it here or as a page, and where it opens.
fn preferences(host: &Host, window_id: &str, cx: &mut App) {
    let in_page = host.store(cx).settings.str("libraryIn") == Some("page");
    let types = recent::types(window_id, cx);
    let mut items = vec![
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
    if bay_platform::capabilities::CURRENT.mac_integration {
        let enabled = super::screenshots::enabled(cx);
        items.insert(
            2,
            MenuItem::action(
                "screenshots",
                if enabled {
                    "Show Recent Screenshots"
                } else {
                    "Show Recent Screenshots…"
                },
            )
            .checked(enabled),
        );
    }
    crate::window_menu(
        host,
        window_id,
        items,
        cx,
        move |host, window_id, choice, cx| match choice {
            Some("screenshots") => super::screenshots::toggle(host, window_id, cx),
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
            Some("library") => super::open_library(host, Some(window_id), None, cx),
            Some("libraryPage") => super::open_library_page(host, Some(window_id), None, cx),
            Some(choice @ ("in:sidebar" | "in:page")) => {
                let value = if choice == "in:page" {
                    "page"
                } else {
                    "sidebar"
                };
                host.edit(cx, |b| {
                    b.update_settings([("libraryIn".to_owned(), serde_json::json!(value))])
                });
            }
            _ => {}
        },
    );
}
