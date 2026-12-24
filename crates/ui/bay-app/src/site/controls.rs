//! Site Controls (components/site/SiteControls.tsx, sidebar/SidebarSiteControls.tsx): the panel from the address's
//! controls button. Its first view has the page's tiles (Share, Copy Clean Link, Capture, Bookmark, Zoom and Site
//! Settings), the extensions and This site (the ad blocker, Developer Mode, Boosts); its details have the site with
//! its zoom, permissions and Show Full URL. The footer's badge shows the connection and its certificate; More opens
//! the menu of the rest.

use bay_runtime::extensions::{ActionState, Extension};
use bay_runtime::media::state::{auto_pip_at, auto_pip_on, set_auto_pip_for_site};
use bay_runtime::site::controls::{
    self as model, MoreItem, PERMISSIONS, Tone, blocker_detail, boost_site, certificate_rows,
    connection, more_items, origin_of, permission_label, security_badge, sidebar_geometry,
    site_boosts, tile_width,
};
use bay_runtime::site::{Popover, TabSite};
use bay_state::store::NewTab;
use bay_theme::Theme;
use bay_widgets::{Icon, MenuItem, color};
use gpui::{
    AnimationExt, AnyElement, App, Context, Entity, FontWeight, MouseButton, SharedString, div,
    img, prelude::*, px,
};

use super::popover::{
    heading, row, separator, surface_with_arrow, tile, tile_icon, toggle, value_button,
};
use super::{PopoverSide, copy_text, state};
use crate::app::{Shell, update_store};
use crate::toast::{Toast, show};
use crate::window::BrowserWindow;

const WIDTH: f32 = 306.;
const MAX_HEIGHT: f32 = 580.;
const WEB_STORE: &str = "https://chromewebstore.google.com/category/extensions";

/// A popover over `tab_id`'s page; a click round it closes it (Popover's modal backdrop).
fn over(tab_id: &str, card: impl gpui::IntoElement) -> AnyElement {
    let tab = tab_id.to_owned();
    div()
        .absolute()
        .inset_0()
        .child(
            div()
                .id("site-popover-backdrop")
                .absolute()
                .inset_0()
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    super::close(&tab, cx);
                }),
        )
        .child(card)
        .into_any_element()
}

/// The popover's card over the page, growing in from its top corner (the right one when `right`) over 170 ms.
fn appear(tab_id: &str, key: String, card: gpui::Div, right: bool) -> AnyElement {
    over(
        tab_id,
        card.with_animation(
            SharedString::from(key),
            gpui::Animation::new(std::time::Duration::from_millis(170))
                .with_easing(|t| 1. - (1. - t).powi(3)),
            move |d, t| {
                d.opacity(t)
                    .scale(0.94 + 0.06 * t)
                    .transform_origin(gpui::point(if right { 1. } else { 0. }, 0.))
                    .mt(px(-4. * (1. - t)))
            },
        ),
    )
}

/// A popover in the pane, under the toolbar: at its end, or at the address's start without one.
pub fn placed(tab_id: &str, side: PopoverSide, body: AnyElement) -> AnyElement {
    let card = div()
        .absolute()
        .top(px(2.))
        .map(|d| match side.right {
            Some(right) => d.right(px(right)),
            None => d.left(px(side.left)),
        })
        .child(body);
    appear(
        tab_id,
        format!("site-popover:{tab_id}"),
        card,
        side.right.is_some(),
    )
}

/// Site Controls in the page's pane.
pub fn in_page(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    site: &TabSite,
    side: PopoverSide,
    page_height: f32,
    cx: &mut Context<BrowserWindow>,
) -> Option<AnyElement> {
    let max = MAX_HEIGHT.min((page_height - 10.).max(120.));
    let body = panel(view, theme, tab_id, site, WIDTH, max, None, cx)?;
    Some(placed(tab_id, side, body))
}

/// Site Controls under the sidebar's address field, its arrow at the field's controls button, over the window.
pub fn sidebar_controls(
    view: &BrowserWindow,
    theme: &Theme,
    sidebar_left: f32,
    sidebar_width: f32,
    viewport: (f32, f32),
    cx: &mut Context<BrowserWindow>,
) -> Option<AnyElement> {
    let tab_id = {
        let b = &view.shell.read(cx).store;
        b.active_tab_id(&view.id, None)?
    };
    let site = super::tab(&tab_id, cx);
    if site.popover != Some(Popover::SiteControls) {
        return None;
    }
    let (field_left, field_top, field_width, field_height) =
        crate::site::address::sidebar_field_frame(
            sidebar_left,
            sidebar_width,
            crate::sidebar::field_height(&view.shell.read(cx).store),
        );
    let (left, top, width, arrow_at, max) = sidebar_geometry(
        field_left,
        field_top,
        field_width,
        field_height,
        viewport.0,
        viewport.1,
    );
    let body = panel(
        view,
        theme,
        &tab_id,
        &site,
        width,
        max,
        Some(model::arrow_left(width, arrow_at)),
        cx,
    )?;
    let card = div().absolute().left(px(left)).top(px(top)).child(body);
    Some(appear(
        &tab_id,
        format!("sidebar-site-popover:{tab_id}"),
        card,
        false,
    ))
}

fn favicon(
    view: &BrowserWindow,
    tab_id: &str,
    theme: &Theme,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let (profile, url, icon) = {
        let b = &view.shell.read(cx).store;
        match b.tabs.get(tab_id) {
            Some(t) => (
                b.engine_profile(&t.space_id),
                t.url.clone(),
                t.favicon.clone(),
            ),
            None => return div().size(px(20.)).into_any_element(),
        }
    };
    let image = view.shell.update(cx, |shell, _| {
        shell.engine.favicon(&profile, &url, icon.as_deref())
    });
    crate::command_bar::tab_icon(None, image, &url, 20., theme)
}

/// The panel itself.
#[allow(clippy::too_many_arguments)]
fn panel(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    site: &TabSite,
    width: f32,
    max_height: f32,
    arrow_at: Option<f32>,
    cx: &mut Context<BrowserWindow>,
) -> Option<AnyElement> {
    let shell = view.shell.clone();
    let (tab, now, show_full_url, bookmarked, blocked) = {
        let s = shell.read(cx);
        let b = &s.store;
        let tab = b.tabs.get(tab_id)?.clone();
        let space = bay_runtime::bookmarks_page::bookmark_space_id(b, &tab.window_id);
        (
            tab.clone(),
            b.now(),
            b.settings
                .value("showFullUrl")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            b.bookmarks.is_bookmarked(&space, &tab.url),
            s.page_facts(tab_id).blocked_count,
        )
    };
    let origin = origin_of(&tab.url);
    let host = model::host_of(origin.as_deref());
    let mut scroll = div()
        .id("site-controls-scroll")
        .flex()
        .flex_col()
        .max_h(px((max_height - 55.).max(0.)))
        .overflow_y_scroll()
        .pt(px(10.))
        .pb(px(5.));
    if site.repair_open {
        scroll = scroll.child(super::repair::panel(&shell, theme, tab_id, site, cx)?);
    } else if !site.details_open {
        scroll = scroll
            .child(tiles(
                &shell,
                theme,
                tab_id,
                origin.is_some(),
                site.copied(now),
                bookmarked,
            ))
            .children(
                if shell.read(cx).store.tab_engine(tab_id) == bay_state::store::WEBKIT {
                    vec![crate::page_engines::view::protected_media(
                        &shell, theme, tab_id, &tab.url,
                    )]
                } else {
                    extensions(&shell, theme, tab_id, width, cx)
                },
            )
            .children(
                origin
                    .as_ref()
                    .map(|_| this_site(&shell, theme, tab_id, &tab.url, site, blocked, cx)),
            );
    }
    if let Some(cleared) = &site.cleared {
        scroll = scroll.child(
            div()
                .px(px(14.))
                .pt(px(5.))
                .text_size(px(11.))
                .line_height(px(13.))
                .text_color(color(&theme.text_secondary))
                .child(SharedString::from(cleared.clone())),
        );
    }
    if site.certificate_open {
        scroll = scroll.child(connection_row(theme, tab_id, site));
        if let Some(security) = site.security.as_ref().filter(|s| s.certificate.is_some()) {
            scroll = scroll.child(certificate(theme, security));
        }
    }
    if site.details_open {
        scroll = scroll.child(details(
            view,
            theme,
            tab_id,
            &tab,
            site,
            origin.as_deref(),
            &host,
            show_full_url,
            cx,
        ));
    }
    let (badge_icon, badge_text, warn) = security_badge(site.security.as_ref());
    let footer = {
        let (s2, t1, t2) = (shell.clone(), tab_id.to_owned(), tab_id.to_owned());
        div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(10.))
            .pb(px(10.))
            .child(
                div()
                    .id("site-security")
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(11.))
                    .h(px(30.))
                    .rounded(px(10.))
                    .bg(color(&theme.toolbar_hover))
                    .aria_label("Connection security details")
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        let t = state(cx).tabs.tab(&t1);
                        t.certificate_open = !t.certificate_open;
                        cx.refresh_windows();
                    })
                    .child(Icon::new(badge_icon).size(12.).color(color(if warn {
                        "#FF6B63"
                    } else {
                        &theme.text_primary
                    })))
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(15.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(color(&theme.text_primary))
                            .child(badge_text),
                    ),
            )
            .child(
                div()
                    .id("site-more")
                    .w(px(32.))
                    .h(px(30.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .hover(|s| s.bg(color(&theme.toolbar_hover)))
                    .aria_label("More site controls")
                    .tooltip(bay_widgets::tooltip("More Site Controls"))
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        more(&s2, &t2, window, cx);
                    })
                    .child(
                        Icon::new("ellipsis")
                            .size(17.)
                            .color(color(&theme.text_secondary)),
                    ),
            )
    };
    let card = surface_with_arrow(theme, width, arrow_at)
        .relative()
        .child(scroll)
        .child(separator(theme))
        .child(footer);
    Some(card.into_any_element())
}

/// The first view's tiles.
fn tiles(
    shell: &Entity<Shell>,
    theme: &Theme,
    tab_id: &str,
    web: bool,
    copied: bool,
    bookmarked: bool,
) -> AnyElement {
    let action = |id: &'static str, icon: &'static str, title: &str, disabled: bool| {
        let (shell, tab) = (shell.clone(), tab_id.to_owned());
        tile(id, theme, title, None, disabled)
            .child(tile_icon(theme, icon))
            .when(!disabled, |d| {
                d.on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    run_tile(&shell, &tab, id, cx);
                })
            })
    };
    div()
        .flex()
        .gap(px(7.))
        .px(px(10.))
        .child(action("share", "square.and.arrow.up", "Share Page", !web))
        .child(action(
            "copy",
            if copied { "checkmark" } else { "link" },
            if copied {
                "Copied Clean Link"
            } else {
                "Copy Clean Link"
            },
            false,
        ))
        .child(action(
            "capture",
            "camera.viewfinder",
            bay_widgets::tokens::hint("Capture (⇧⌘2)", "Capture (Ctrl+Shift+S)"),
            false,
        ))
        .child(action(
            "bookmark",
            if bookmarked { "star.fill" } else { "star" },
            if bookmarked {
                "Remove Bookmark"
            } else {
                "Bookmark Page"
            },
            false,
        ))
        .child(action(
            "details",
            "plus.magnifyingglass",
            "Zoom and Site Settings",
            false,
        ))
        .into_any_element()
}

/// An extension's tile (ExtensionTile): its action's icon and badge on this tab, and a click as on its toolbar button.
fn extension_tile(
    ext: &Extension,
    browser_id: i64,
    theme: &Theme,
    tab_id: &str,
    window_id: &str,
    width: f32,
    cx: &App,
) -> AnyElement {
    let (look, tab_state) = crate::extensions::toolbar::look(ext, browser_id, cx);
    let (tab, window, id) = (tab_id.to_owned(), window_id.to_owned(), ext.id.clone());
    tile(
        SharedString::from(format!("site-extension-{}", ext.id)),
        theme,
        &look.title,
        Some(width),
        false,
    )
    .child(crate::extensions::toolbar::anchor_probe(
        crate::extensions::tile_key(window_id, &ext.id),
    ))
    .child(
        match look.icon.as_deref().and_then(crate::extensions::icon) {
            Some(image) => img(image)
                .size(px(22.))
                .when(look.dimmed, |i| i.opacity(0.45))
                .into_any_element(),
            None => tile_icon(theme, "puzzlepiece.extension").into_any_element(),
        },
    )
    .children(look.badge.map(|badge| {
        div()
            .absolute()
            .bottom(px(3.))
            .right(px(3.))
            .px(px(3.))
            .rounded(px(3.))
            .bg(crate::extensions::toolbar::hex(&badge.fill))
            .text_size(px(8.))
            .line_height(px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(crate::extensions::toolbar::hex(&badge.text_color))
            .whitespace_nowrap()
            .child(SharedString::from(badge.text))
    }))
    .on_click(move |_, _, cx| {
        cx.stop_propagation();
        press_extension(&tab, &window, &id, tab_state.clone(), cx);
    })
    .into_any_element()
}

/// An extension's tile pressed: the panel closes and its action runs, its popup where the tile was.
pub fn press_extension(
    tab_id: &str,
    window_id: &str,
    id: &str,
    tab_state: Option<ActionState>,
    cx: &mut App,
) {
    let anchor = crate::extensions::tile_anchor(window_id, id);
    super::close(tab_id, cx);
    crate::extensions::activate(window_id, id, anchor, tab_state, cx);
}

/// The Extensions section: its heading with Manage, the window's extensions, and Add Extension.
fn extensions(
    shell: &Entity<Shell>,
    theme: &Theme,
    tab_id: &str,
    width: f32,
    cx: &App,
) -> Vec<AnyElement> {
    let tiles: Vec<AnyElement> = {
        let s = shell.read(cx);
        let browser_id = s.page_facts(tab_id).browser_id;
        s.store
            .tabs
            .get(tab_id)
            .map(|tab| {
                crate::extensions::window_extensions(cx, &s.store, &tab.window_id)
                    .iter()
                    .map(|ext| {
                        let (w, t) = (&tab.window_id, tile_width(width));
                        extension_tile(ext, browser_id, theme, tab_id, w, t, cx)
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let (s1, s2) = (shell.clone(), shell.clone());
    let (t1, t2) = (tab_id.to_owned(), tab_id.to_owned());
    vec![
        div()
            .px(px(14.))
            .pt(px(17.))
            .pb(px(9.))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(13.))
                    .line_height(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color(&theme.text_primary))
                    .child("Extensions"),
            )
            .child(
                div()
                    .id("site-extensions-manage")
                    .text_size(px(12.))
                    .line_height(px(15.))
                    .text_color(color(&theme.text_secondary))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        run_more(&s1, &t1, "manage", cx);
                    })
                    .child("Manage"),
            )
            .into_any_element(),
        div()
            .flex()
            .flex_wrap()
            .gap(px(7.))
            .px(px(10.))
            .children(tiles)
            .child(
                tile(
                    "site-add-extension",
                    theme,
                    "Add Extension",
                    Some(tile_width(width)),
                    false,
                )
                .child(tile_icon(theme, "plus"))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    run_more(&s2, &t2, "store", cx);
                }),
            )
            .into_any_element(),
    ]
}

/// This site: the ad blocker, Developer Mode and the site's Boosts.
fn this_site(
    shell: &Entity<Shell>,
    theme: &Theme,
    tab_id: &str,
    url: &str,
    site: &TabSite,
    blocked: u32,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let webkit = shell.read(cx).store.tab_engine(tab_id) == bay_state::store::WEBKIT;
    let detail = blocker_detail(site.blocker, if webkit { 0 } else { blocked });
    let blocker_toggle = site.blocker.filter(|b| b.enabled).map(|b| {
        let (shell, tab) = (shell.clone(), tab_id.to_owned());
        toggle("site-blocker", !b.allowed, theme)
            .aria_label("Block ads and trackers")
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                super::set_blocking(&shell, &tab, b.allowed, cx);
            })
            .into_any_element()
    });
    let repair_tab = tab_id.to_owned();
    let developer = super::developer::enabled(shell.read(cx), tab_id);
    let (developer_shell, developer_tab) = (shell.clone(), tab_id.to_owned());
    let mut col = div()
        .flex()
        .flex_col()
        .child(heading(theme, "This site", 17.))
        .child(
            row("site-repair", "Repair this site")
                .icon("arrow.clockwise")
                .acts(true)
                .build(theme)
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    let site = state(cx).tabs.tab(&repair_tab);
                    site.repair_open = true;
                    site.certificate_open = false;
                    site.cleared = None;
                    cx.refresh_windows();
                }),
        )
        .child(
            row("site-blocker-row", "Block ads and trackers")
                .icon("shield.lefthalf.filled")
                .detail(Some(&detail))
                .accessory(blocker_toggle)
                .build(theme),
        )
        .child(
            row("site-developer", "Developer Mode")
                .icon("chevron.left.forwardslash.chevron.right")
                .accessory(Some(
                    toggle("site-developer-toggle", developer, theme)
                        .aria_label("Developer Mode")
                        .on_click(move |_, _, cx| {
                            super::developer::toggle(&developer_shell, &developer_tab, cx)
                        })
                        .into_any_element(),
                ))
                .build(theme),
        );
    col = col.children(adaptive_dark_row(shell, theme, tab_id, cx));
    col = col.children(crate::page_engines::view::engine_row(
        shell, theme, tab_id, cx,
    ));
    col = col.children(boosts(shell, theme, tab_id, url, cx));
    col.into_any_element()
}

/// Adaptive Dark Mode for the site, while Bay is dark and the page can adapt: one click turns it the other way.
fn adaptive_dark_row(
    shell: &Entity<Shell>,
    theme: &Theme,
    tab_id: &str,
    cx: &mut Context<BrowserWindow>,
) -> Option<AnyElement> {
    let b = &shell.read(cx).store;
    if !crate::adaptive_dark::offered(b, tab_id, crate::adaptive_dark::app_dark(b, cx)) {
        return None;
    }
    let on = crate::adaptive_dark::chosen(b, tab_id);
    let (shell, tab) = (shell.clone(), tab_id.to_owned());
    let switch = toggle("site-adaptive-dark-toggle", on, theme)
        .aria_label("Adaptive Dark Mode")
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            shell.update(cx, |shell, cx| {
                crate::adaptive_dark::toggle_site(shell, &tab, cx);
                shell.changed(cx);
            });
        })
        .into_any_element();
    Some(
        row("site-adaptive-dark", "Adaptive Dark Mode")
            .icon("circle.lefthalf.filled")
            .accessory(Some(switch))
            .build(theme)
            .into_any_element(),
    )
}

/// The site's Boosts, each switched here, and New Boost (BoostRows).
fn boosts(
    shell: &Entity<Shell>,
    theme: &Theme,
    tab_id: &str,
    url: &str,
    cx: &App,
) -> Vec<AnyElement> {
    let Some(host) = boost_site(url) else {
        return Vec::new();
    };
    if crate::app::data_dir().is_none() {
        return Vec::new();
    }
    let Some(library) = cx.try_global::<crate::library::LibraryState>() else {
        return Vec::new();
    };
    let window_id = shell
        .read(cx)
        .store
        .windows
        .values()
        .find(|w| shell.read(cx).store.active_tab_id(&w.id, None).as_deref() == Some(tab_id))
        .map(|w| w.id.clone());
    let Some(window_id) = window_id else {
        return Vec::new();
    };
    let on = library.boosts.on();
    let list = site_boosts(library.boosts.rows(), &host);
    let mut out = vec![heading(theme, "Boosts", 13.).into_any_element()];
    for b in &list {
        let lit = b.enabled && on;
        let (shell, id) = (shell.clone(), b.id.clone());
        let (edit_shell, edit_id, edit_window) = (shell.clone(), id.clone(), window_id.clone());
        out.push(
            row(SharedString::from(format!("site-boost-{}", b.id)), &b.name)
                .icon(if lit {
                    "paintbrush.pointed.fill"
                } else {
                    "paintbrush.pointed"
                })
                .detail((!on).then_some("Boosts are off"))
                .accessory(Some(
                    toggle(
                        SharedString::from(format!("site-boost-on-{}", b.id)),
                        lit,
                        theme,
                    )
                    .aria_label(SharedString::from(b.name.clone()))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        set_boost(&shell, &id, !lit, cx);
                    })
                    .into_any_element(),
                ))
                .build(theme)
                .on_click(move |_, _, cx| {
                    if crate::feature_metrics::counted(&edit_shell.read(cx).store, &edit_window) {
                        crate::diagnostics::hit("boosts_opened");
                    }
                    crate::boosts::open(
                        &crate::library_host::host(&edit_shell),
                        &edit_window,
                        Some(&edit_id),
                        false,
                        cx,
                    )
                })
                .into_any_element(),
        );
    }
    let (shell, window_id) = (shell.clone(), window_id.clone());
    out.push(
        row(
            "site-boost-new",
            if list.is_empty() {
                "Boost This Site"
            } else {
                "New Boost"
            },
        )
        .icon("plus")
        .build(theme)
        .on_click(move |_, _, cx| {
            if crate::feature_metrics::counted(&shell.read(cx).store, &window_id) {
                crate::diagnostics::hit("boosts_opened");
            }
            crate::boosts::open(
                &crate::library_host::host(&shell),
                &window_id,
                None,
                true,
                cx,
            )
        })
        .into_any_element(),
    );
    out
}

/// A Boost switched (updateBoost), turning Boosts on when they were off.
pub fn set_boost(shell: &Entity<Shell>, id: &str, on: bool, cx: &mut App) {
    let now = shell.read(cx).store.now();
    crate::library::start(cx);
    crate::library::change_boosts(cx, |doc| {
        if on && !doc.on() {
            doc.set_on(true);
        }
        doc.set_enabled(id, on, now)
    });
}

/// The connection row (ConnectionRow), which folds the certificate away.
fn connection_row(theme: &Theme, tab_id: &str, site: &TabSite) -> AnyElement {
    let c = connection(site.security.as_ref());
    let has_cert = site
        .security
        .as_ref()
        .is_some_and(|s| s.certificate.is_some());
    let tone = match c.tone {
        Tone::Danger => Some(color("#FF6B63")),
        Tone::Warning => Some(color("#F2B33D")),
        Tone::Plain => None,
    };
    let chevron = has_cert.then(|| {
        Icon::new(if site.certificate_open {
            "chevron.up"
        } else {
            "chevron.down"
        })
        .size(10.)
        .color(color(&theme.text_secondary))
        .into_any_element()
    });
    let tab = tab_id.to_owned();
    row("site-connection", c.title)
        .icon(c.icon)
        .tint(tone)
        .detail(c.detail.as_deref())
        .accessory(chevron)
        .acts(has_cert)
        .build(theme)
        .when(has_cert, |d| {
            d.on_click(move |_, _, cx| {
                cx.stop_propagation();
                state(cx).tabs.tab(&tab).certificate_open = false;
                cx.refresh_windows();
            })
        })
        .into_any_element()
}

/// The certificate's details (CertificateDetails).
fn certificate(theme: &Theme, security: &model::SecurityInfo) -> AnyElement {
    div()
        .mx(px(13.))
        .mt(px(2.))
        .mb(px(4.))
        .p(px(9.))
        .rounded(px(8.))
        .bg(color(if theme.dark {
            "rgba(255,255,255,0.05)"
        } else {
            "rgba(0,0,0,0.04)"
        }))
        .flex()
        .flex_col()
        .gap(px(3.))
        .children(certificate_rows(security).into_iter().map(|(k, v)| {
            div()
                .flex()
                .gap(px(8.))
                .text_size(px(11.))
                .line_height(px(13.))
                .child(
                    div()
                        .w(px(82.))
                        .flex_none()
                        .text_color(color(&theme.text_secondary))
                        .child(k),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .line_clamp(2)
                        .text_color(color(&theme.text_primary))
                        .child(SharedString::from(v)),
                )
        }))
        .into_any_element()
}

/// The details: back to the first view, the site, its zoom, its permissions and Show Full URL.
#[allow(clippy::too_many_arguments)]
fn details(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    tab: &bay_state::model::Tab,
    site: &TabSite,
    origin: Option<&str>,
    host: &str,
    show_full_url: bool,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let shell = view.shell.clone();
    let back = {
        let t = tab_id.to_owned();
        row("site-back", "Site controls")
            .icon("chevron.left")
            .acts(true)
            .build(theme)
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                state(cx).tabs.tab(&t).details_open = false;
                cx.refresh_windows();
            })
    };
    let name = if host.is_empty() {
        crate::sidebar::tab_title(tab)
    } else {
        bay_core::input::idn::display_host(host)
    };
    let identity = div()
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(13.))
        .pt(px(6.))
        .pb(px(8.))
        .child(
            div()
                .size(px(20.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(favicon(view, tab_id, theme, cx)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color(&theme.text_primary))
                        .truncate()
                        .child(SharedString::from(name)),
                )
                .when(!tab.title.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(px(11.))
                            .line_height(px(13.))
                            .text_color(color(&theme.text_secondary))
                            .truncate()
                            .child(SharedString::from(tab.title.clone())),
                    )
                }),
        );
    let zoom_row = row("site-zoom", "Zoom")
        .icon("plus.magnifyingglass")
        .accessory(Some(super::zoom::stepper(
            &shell, theme, tab_id, tab.zoom.0, true,
        )))
        .build(theme);
    let mut col = div()
        .flex()
        .flex_col()
        .child(back)
        .child(identity)
        .child(zoom_row)
        .child(separator(theme));
    col = col.children(media_rows(
        &shell,
        theme,
        tab_id,
        &tab.url,
        origin.is_some(),
        cx,
    ));
    if origin.is_some() {
        col = col.children(crate::translate::view::rows(
            &crate::translate_host::host(&shell),
            theme,
            tab_id,
            cx,
        ));
        let settings = origin.and_then(|o| site.settings_of(o));
        let webkit = shell.read(cx).store.tab_engine(tab_id) == bay_state::store::WEBKIT;
        for p in PERMISSIONS {
            if webkit && !matches!(p.kind, "camera" | "microphone") {
                continue;
            }
            let (shell, tab) = (shell.clone(), tab_id.to_owned());
            let current = settings.map(|s| s.value(p.kind).to_owned());
            let button =
                value_button(
                    SharedString::from(format!("site-permission-{}", p.kind)),
                    theme,
                    permission_label(settings, p.kind),
                )
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    // Not read yet, or a private window's, which the engine doesn't give.
                    let Some(current) = &current else {
                        return;
                    };
                    let items: Vec<MenuItem> = p
                        .choices
                        .iter()
                        .map(|v| {
                            MenuItem::action(*v, model::choice_title(p.kind, v))
                                .checked(current == v)
                        })
                        .collect();
                    let Some((original_window, original_url)) = shell
                        .read(cx)
                        .store
                        .tabs
                        .get(&tab)
                        .map(|t| (t.window_id.clone(), t.url.clone()))
                    else {
                        return;
                    };
                    let (weak, tab) = (shell.downgrade(), tab.clone());
                    crate::platform::menus::show(window, items, cx, move |answer, cx| {
                        let Ok(Some(choice)) = answer else { return };
                        let Some(shell) = weak.upgrade() else { return };
                        if shell.read(cx).store.tabs.get(&tab).is_some_and(|t| {
                            t.window_id == original_window && t.url == original_url
                        }) {
                            super::set_permission(&shell, &tab, p.kind, &choice, cx);
                        }
                    });
                });
            col = col.child(
                row(
                    SharedString::from(format!("site-permission-row-{}", p.kind)),
                    p.title,
                )
                .icon(p.icon)
                .accessory(Some(button.into_any_element()))
                .build(theme),
            );
        }
    }
    let full_url = {
        let shell = shell.clone();
        toggle("site-full-url", show_full_url, theme)
            .aria_label("Show Full URL")
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                update_store(&shell, cx, |b| {
                    b.update_settings([(
                        "showFullUrl".to_owned(),
                        serde_json::json!(!show_full_url),
                    )])
                });
            })
    };
    col.child(
        row("site-show-full-url", "Show Full URL")
            .icon("text.alignleft")
            .accessory(Some(full_url.into_any_element()))
            .build(theme),
    )
    .into_any_element()
}

/// The page's video (Picture in Picture, and whether it opens by itself on this site) and Cast….
fn media_rows(
    shell: &Entity<Shell>,
    theme: &Theme,
    tab_id: &str,
    url: &str,
    web: bool,
    cx: &App,
) -> Vec<AnyElement> {
    let (video, open, everywhere, auto) = {
        let s = shell.read(cx);
        let media = &s.media.state;
        (
            media.has_video(tab_id),
            media.pip_open.contains_key(tab_id),
            auto_pip_on(&s.store),
            auto_pip_at(&s.store, url),
        )
    };
    let mut out = Vec::new();
    if video {
        let (shell, tab) = (shell.clone(), tab_id.to_owned());
        out.push(
            row(
                "site-pip",
                if open {
                    "Exit Picture in Picture"
                } else {
                    "Picture in Picture"
                },
            )
            .icon(if open { "pip.exit" } else { "pip.enter" })
            .acts(true)
            .build(theme)
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                run_media(&shell, &tab, "pip", cx);
            })
            .into_any_element(),
        );
    }
    if video && web && everywhere {
        let (shell, tab) = (shell.clone(), tab_id.to_owned());
        let switch = toggle("site-auto-pip", auto, theme)
            .aria_label("Automatic Picture in Picture")
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                run_media(&shell, &tab, "autoPip", cx);
            });
        out.push(
            row("site-auto-pip-row", "Automatic Picture in Picture")
                .icon("pip")
                .accessory(Some(switch.into_any_element()))
                .build(theme)
                .into_any_element(),
        );
    }
    if web {
        let (shell, tab) = (shell.clone(), tab_id.to_owned());
        out.push(
            row("site-cast", "Cast…")
                .icon("tv.and.mediabox")
                .acts(true)
                .build(theme)
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    run_media(&shell, &tab, "cast", cx);
                })
                .into_any_element(),
        );
    }
    if !out.is_empty() {
        out.push(separator(theme).into_any_element());
    }
    out
}

/// One of the media rows pressed: "pip", "autoPip" (the site's switch) or "cast".
pub fn run_media(shell: &Entity<Shell>, tab_id: &str, id: &str, cx: &mut App) {
    let Some(tab) = shell.read(cx).store.tabs.get(tab_id).cloned() else {
        return;
    };
    match id {
        "autoPip" => update_store(shell, cx, |b| {
            let on = auto_pip_at(b, &tab.url);
            set_auto_pip_for_site(b, tab_id, !on);
        }),
        "pip" | "cast" => {
            super::close(tab_id, cx);
            shell.update(cx, |shell, cx| {
                if id == "pip" {
                    shell.with_media(|media| crate::media::toggle_pip(media, tab_id));
                } else {
                    shell
                        .with_media(|media| crate::media::toggle_cast(media, Some(&tab.window_id)));
                }
                shell.changed(cx);
            });
        }
        _ => {}
    }
    cx.refresh_windows();
}

/// A tile pressed: "share", "copy" (Copy Clean Link), "capture", "bookmark" or "details".
pub fn run_tile(shell: &Entity<Shell>, tab_id: &str, id: &str, cx: &mut App) {
    let Some(tab) = shell.read(cx).store.tabs.get(tab_id).cloned() else {
        return;
    };
    match id {
        "copy" => {
            copy_text(&bay_core::input::clean::clean_url(&tab.url), cx);
            let now = shell.read(cx).store.now();
            state(cx).tabs.tab(tab_id).copied_until = now + 1400.;
            super::redraw_after(shell, 1400., cx);
        }
        "share" => {
            super::close(tab_id, cx);
            super::share_page(shell, tab_id, cx);
        }
        "capture" => {
            super::close(tab_id, cx);
            shell.update(cx, |s, cx| {
                crate::capture::command(s, "capture", tab_id, cx)
            });
        }
        "bookmark" => update_store(shell, cx, |b| {
            let space = bay_runtime::bookmarks_page::bookmark_space_id(b, &tab.window_id);
            b.toggle_bookmark(&space, &tab.url, &tab.title, tab.favicon.clone());
        }),
        "details" => {
            let t = state(cx).tabs.tab(tab_id);
            t.repair_open = false;
            t.details_open = !t.details_open;
        }
        _ => {}
    }
    cx.refresh_windows();
}

/// The More menu, as a native menu.
fn more(shell: &Entity<Shell>, tab_id: &str, window: &gpui::Window, cx: &mut App) {
    let Some(url) = shell.read(cx).store.tabs.get(tab_id).map(|t| t.url.clone()) else {
        return;
    };
    let origin = origin_of(&url);
    let host = model::host_of(origin.as_deref());
    let details = super::tab(tab_id, cx).details_open;
    let mut items: Vec<MenuItem> = more_items(origin.as_ref().map(|_| host.as_str()), details)
        .into_iter()
        .map(|i| match i {
            MoreItem::Separator => MenuItem::separator(),
            MoreItem::Item {
                id,
                title,
                symbol,
                checked,
                enabled,
            } => {
                let item = MenuItem::action(id, title)
                    .checked(checked)
                    .enabled(enabled);
                match symbol {
                    Some(s) => item.symbol(s),
                    None => item,
                }
            }
        })
        .collect();
    if origin.is_some()
        && crate::translate::available()
        && crate::translate::state(tab_id).offered()
    {
        let title =
            if crate::translate::state(tab_id).status != bay_runtime::translate::Status::Idle {
                "Show Original".to_owned()
            } else {
                format!(
                    "Translate to {}",
                    crate::translate::language_name(&crate::translate::default_target())
                )
            };
        items.insert(
            1.min(items.len()),
            MenuItem::action("translate", title).symbol("translate"),
        );
    }
    let Some(tab_state) = shell.read(cx).store.tabs.get(tab_id) else {
        return;
    };
    // Parent on the clicked window; the stale check stays the tab's owner and URL.
    let (window_id, original_url) = (tab_state.window_id.clone(), tab_state.url.clone());
    let origin = crate::platform::menus::MenuParent::capture(window);
    let (weak, tab_id) = (shell.downgrade(), tab_id.to_owned());
    origin.show(items, cx, move |answer, cx| {
        let Ok(choice) = answer else { return };
        let Some(shell) = weak.upgrade() else { return };
        if !shell
            .read(cx)
            .store
            .tabs
            .get(&tab_id)
            .is_some_and(|t| t.window_id == window_id && t.url == original_url)
        {
            return;
        };
        let (shell, tab_id) = (&shell, tab_id.as_str());
        if let Some(choice) = choice {
            run_more(shell, tab_id, &choice, cx);
        }
    });
}

/// A More menu item chosen.
pub fn run_more(shell: &Entity<Shell>, tab_id: &str, id: &str, cx: &mut App) {
    let Some(tab) = shell.read(cx).store.tabs.get(tab_id).cloned() else {
        return;
    };
    match id {
        "translate" => {
            if shell.read(cx).nonprivate_tab(tab_id).is_some() {
                crate::diagnostics::hit("translate_opened");
            }
            crate::translate::toggle(&crate::translate_host::host(shell), tab_id, cx)
        }
        "clear" => super::clear_data(shell, tab_id, false, cx),
        "markdown" => {
            let title = tab
                .custom_title
                .clone()
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| tab.title.clone());
            copy_text(
                &bay_runtime::command_bar::markdown_link(&title, &tab.url),
                cx,
            );
            show(
                cx,
                &tab.window_id,
                Toast::new("link", "Copied Markdown Link"),
            );
        }
        "captureFullPage" | "capturePortrait" => {
            super::close(tab_id, cx);
            shell.update(cx, |s, cx| crate::capture::command(s, id, tab_id, cx));
        }
        "manage" => {
            super::close(tab_id, cx);
            shell.update(cx, |shell, cx| {
                crate::commands::run(shell, "openSettings|extensions", cx);
                shell.changed(cx);
            });
        }
        "store" => {
            super::close(tab_id, cx);
            let w = tab.window_id.clone();
            update_store(shell, cx, |b| {
                b.new_tab(
                    &w,
                    NewTab {
                        url: Some(WEB_STORE.to_owned()),
                        ..Default::default()
                    },
                );
            });
        }
        "unpacked" => {
            super::close(tab_id, cx);
            let profile = bay_runtime::extensions::extension_profile(
                &shell.read(cx).store,
                Some(&tab.window_id),
            );
            crate::extensions::load_unpacked(&tab.window_id, &profile, None, cx);
        }
        "settings" => {
            let t = state(cx).tabs.tab(tab_id);
            t.repair_open = false;
            t.details_open = !t.details_open;
        }
        _ => {}
    }
    cx.refresh_windows();
}
