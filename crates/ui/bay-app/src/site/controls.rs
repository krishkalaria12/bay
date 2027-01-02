//! Site Controls: the panel from the address's
//! controls button. Its first view has the page's tiles (Share, Copy Clean Link, Capture, Bookmark, Zoom and Site
//! Settings), the extensions and This site (the ad blocker, Developer Mode, Boosts); its details have the site with
//! its zoom, permissions and Show Full URL. The footer's badge shows the connection and its certificate; More opens
//! the menu of the rest.

use bay_runtime::extensions::{ActionState, Extension};
use bay_runtime::media::state::{auto_pip_at, auto_pip_on, set_auto_pip_for_site};
use bay_runtime::site::controls::{
    self as model, GAP, MoreItem, PERMISSIONS, Tone, blocker_detail, boost_site, certificate_rows,
    connection, more_items, origin_of, permission_label, security_badge, sidebar_geometry,
    site_boosts, tile_width,
};
use bay_runtime::site::{Popover as Shown, TabSite};
use bay_state::store::NewTab;
use bay_theme::Theme;
use bay_theme::design::{Ground, Roles, TextRole, corner, space};
use bay_widgets::ui::{
    Button, ButtonKind, ButtonSize, IconButton, MenuRow, Popover, Select, Side, SurfaceLook,
    Switch, Tile, ink, panel_heading, separator, text, well,
};
use bay_widgets::{Icon, MenuItem};
use gpui::{AnyElement, App, Context, Entity, SharedString, div, img, prelude::*, px};

use super::{PopoverSide, copy_text, state};
use crate::app::{Shell, update_store};
use crate::toast::{Toast, show};
use crate::window::BrowserWindow;

const WIDTH: f32 = 306.;
const MAX_HEIGHT: f32 = 580.;
/// An extension's badge, over its small picture.
const BADGE: f32 = 8.;
const WEB_STORE: &str = "https://chromewebstore.google.com/category/extensions";

/// The footer's line and row, which stay while the rest scrolls.
const FOOTER: f32 = MenuRow::HEIGHT + 2. * space::TIGHT + 1. + GAP;

/// One of the tab's popovers in the pane, under the toolbar: at its end, or at the address's start without one.
pub fn under_toolbar(
    id: &'static str,
    name: &'static str,
    look: &SurfaceLook,
    tab_id: &str,
    side: PopoverSide,
) -> Popover {
    let side = side.right.map_or(Side::Left(side.left), Side::Right);
    let tab = tab_id.to_owned();
    Popover::new(id, name, look, side, space::HAIR).on_dismiss(move |_, cx| super::close(&tab, cx))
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
    let look = view.tools_look(theme);
    let max = MAX_HEIGHT.min((page_height - space::ITEM).max(120.));
    let body = panel(view, theme, &look.roles, tab_id, site, (WIDTH, max), cx)?;
    let popover = under_toolbar("site-controls", "Site Controls", &look, tab_id, side)
        .width(WIDTH)
        .child(body);
    Some(popover.into_any_element())
}

/// Site Controls under the sidebar's address field, over the window.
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
    if site.popover != Some(Shown::SiteControls) {
        return None;
    }
    let (field_left, field_top, _, field_height) = crate::site::address::sidebar_field_frame(
        sidebar_left,
        sidebar_width,
        crate::sidebar::field_height(&view.shell.read(cx).store),
    );
    let (left, top, width, max) =
        sidebar_geometry(field_left, field_top + field_height, WIDTH, viewport);
    let look = view.tools_look(theme);
    let body = panel(view, theme, &look.roles, &tab_id, &site, (width, max), cx)?;
    let popover = Popover::new(
        "sidebar-site-controls",
        "Site Controls",
        &look,
        Side::Left(left),
        top,
    )
    .width(width)
    .behind(Some(theme.roles(Ground::Window).ground[0]))
    .on_dismiss(move |_, cx| super::close(&tab_id, cx))
    .child(body);
    Some(popover.into_any_element())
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
    crate::command_bar::tab_icon(None, image, &url, 20., &theme.roles(Ground::Panel))
}

/// What's on the panel, `width` wide and `max_height` high at most.
fn panel(
    view: &BrowserWindow,
    theme: &Theme,
    r: &Roles,
    tab_id: &str,
    site: &TabSite,
    (width, max_height): (f32, f32),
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
        // Inside the scrolling box, so it doesn't cut off a tile's focus outline.
        .p(px(GAP))
        .pb_0()
        .flex()
        .flex_col()
        .min_h_0()
        .max_h(px((max_height - FOOTER).max(0.)))
        .overflow_y_scroll();
    if site.repair_open {
        scroll = scroll.child(super::repair::panel(&shell, r, tab_id, site, cx)?);
    } else if !site.details_open {
        scroll = scroll
            .child(tiles(
                &shell,
                r,
                tab_id,
                origin.is_some(),
                site.copied(now),
                bookmarked,
            ))
            .children(
                if shell.read(cx).store.tab_engine(tab_id) == bay_state::store::WEBKIT {
                    vec![crate::page_engines::view::protected_media(
                        &shell, r, tab_id, &tab.url,
                    )]
                } else {
                    extensions(&shell, r, tab_id, width, cx)
                },
            )
            .children(
                origin
                    .as_ref()
                    .map(|_| this_site(&shell, r, tab_id, &tab.url, site, blocked, cx)),
            );
    }
    if let Some(cleared) = &site.cleared {
        scroll = scroll.child(
            text(TextRole::Support, r.text_second, cleared.clone())
                .px(px(space::SMALL))
                .py(px(space::TIGHT)),
        );
    }
    if site.details_open {
        scroll = scroll.child(details(
            view,
            theme,
            r,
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
        let (shell, badge_tab, more_tab) = (shell.clone(), tab_id.to_owned(), tab_id.to_owned());
        let security = MenuRow::new("site-security", badge_text, r)
            .symbol(badge_icon, if warn { r.problem } else { r.icon })
            .role(gpui::Role::Button)
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                let t = state(cx).tabs.tab(&badge_tab);
                t.certificate_open = !t.certificate_open;
                window.refresh();
            });
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(space::TIGHT))
            .child(div().flex_1().min_w_0().child(security))
            .child(
                IconButton::new("site-more", "ellipsis", "More Site Controls", r).on_click(
                    move |_, window, cx| {
                        cx.stop_propagation();
                        more(&shell, &more_tab, window, cx);
                    },
                ),
            )
    };
    let line = || separator(r).mx(px(GAP + space::SMALL));
    // Right over the footer's row that opens it, however far the rest is scrolled.
    let connection = site.certificate_open.then(|| {
        let security = site.security.as_ref().filter(|s| s.certificate.is_some());
        div()
            .id("site-connection-details")
            .flex_none()
            .max_h(px(max_height / 2.))
            .overflow_y_scroll()
            .px(px(GAP))
            .child(connection_row(r, tab_id, site))
            .children(security.map(|security| certificate(r, security)))
    });
    Some(
        div()
            .max_h(px(max_height))
            .flex()
            .flex_col()
            .child(scroll)
            .children(connection.is_some().then(line))
            .children(connection)
            .child(line())
            .child(footer.px(px(GAP)).pb(px(GAP)))
            .into_any_element(),
    )
}

/// The first view's tiles.
fn tiles(
    shell: &Entity<Shell>,
    r: &Roles,
    tab_id: &str,
    web: bool,
    copied: bool,
    bookmarked: bool,
) -> AnyElement {
    let action = |id: &'static str, icon: &'static str, title: &'static str| {
        let (shell, tab) = (shell.clone(), tab_id.to_owned());
        Tile::new(id, icon, title, r).on_click(move |_, _, cx| {
            cx.stop_propagation();
            run_tile(&shell, &tab, id, cx);
        })
    };
    let (copy_icon, copy_title) = if copied {
        ("checkmark", "Copied Clean Link")
    } else {
        ("link", "Copy Clean Link")
    };
    let (star, bookmark_title) = if bookmarked {
        ("star.fill", "Remove Bookmark")
    } else {
        ("star", "Bookmark This Page")
    };
    div()
        .flex_none()
        .flex()
        .gap(px(GAP))
        .child(action("share", "square.and.arrow.up", "Share Page").disabled(!web))
        .child(action("copy", copy_icon, copy_title))
        .child(action(
            "capture",
            "camera.viewfinder",
            bay_widgets::tokens::hint("Capture (⇧⌘2)", "Capture (Ctrl+Shift+S)"),
        ))
        .child(action("bookmark", star, bookmark_title).on(bookmarked))
        .child(action(
            "details",
            "plus.magnifyingglass",
            "Zoom and Site Settings",
        ))
        .into_any_element()
}

/// An extension's tile (ExtensionTile): its action's icon and badge on this tab, and a click as on its toolbar button.
fn extension_tile(
    ext: &Extension,
    browser_id: i64,
    r: &Roles,
    tab_id: &str,
    window_id: &str,
    width: f32,
    cx: &App,
) -> AnyElement {
    let (look, tab_state) = crate::extensions::toolbar::look(ext, browser_id, cx);
    let (tab, window, id) = (tab_id.to_owned(), window_id.to_owned(), ext.id.clone());
    let icon = match look.icon.as_deref().and_then(crate::extensions::icon) {
        Some(image) => img(image)
            .size(px(22.))
            .when(look.dimmed, |i| i.opacity(0.45))
            .into_any_element(),
        None => Icon::new("puzzlepiece.extension")
            .size(TextRole::Title.size())
            .color(ink(r.icon))
            .into_any_element(),
    };
    let badge = look.badge.map(|badge| {
        div()
            .absolute()
            .bottom(px(3.))
            .right(px(3.))
            .px(px(3.))
            .rounded(px(corner::MARK))
            .bg(crate::extensions::toolbar::hex(&badge.fill))
            .text_size(px(BADGE))
            .line_height(px(11.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(crate::extensions::toolbar::hex(&badge.text_color))
            .whitespace_nowrap()
            .child(SharedString::from(badge.text))
    });
    let face = div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(crate::extensions::toolbar::anchor_probe(
            crate::extensions::tile_key(window_id, &ext.id),
        ))
        .child(icon)
        .children(badge);
    Tile::showing(
        SharedString::from(format!("site-extension-{}", ext.id)),
        face,
        look.title.clone(),
        r,
    )
    .width(width)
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
    r: &Roles,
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
                        extension_tile(ext, browser_id, r, tab_id, w, t, cx)
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let (s1, s2) = (shell.clone(), shell.clone());
    let (t1, t2) = (tab_id.to_owned(), tab_id.to_owned());
    let manage = Button::new("site-extensions-manage", "Manage", r)
        .kind(ButtonKind::Plain)
        .size(ButtonSize::Small)
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            run_more(&s1, &t1, "manage", cx);
        });
    vec![
        // Its words end where the tiles do, not its padding.
        heading(
            r,
            "Extensions",
            Some(div().mr(px(-space::SMALL)).child(manage).into_any_element()),
        ),
        div()
            .flex_none()
            .flex()
            .flex_wrap()
            .gap(px(GAP))
            .children(tiles)
            .child(
                Tile::new("site-add-extension", "plus", "Add Extension", r)
                    .width(tile_width(width))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        run_more(&s2, &t2, "store", cx);
                    }),
            )
            .into_any_element(),
    ]
}

/// A section's heading, a little away from what's over it.
fn heading(r: &Roles, title: &'static str, action: Option<AnyElement>) -> AnyElement {
    panel_heading(r, title, action)
        .mt(px(GAP))
        .into_any_element()
}

/// This site: the ad blocker, Developer Mode and the site's Boosts.
fn this_site(
    shell: &Entity<Shell>,
    r: &Roles,
    tab_id: &str,
    url: &str,
    site: &TabSite,
    blocked: u32,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let webkit = shell.read(cx).store.tab_engine(tab_id) == bay_state::store::WEBKIT;
    let detail = blocker_detail(site.blocker, (!webkit).then_some(blocked));
    let blocker_switch = site.blocker.filter(|b| b.enabled).map(|b| {
        let (shell, tab) = (shell.clone(), tab_id.to_owned());
        Switch::new("site-blocker", "Block ads and trackers", !b.allowed, r).on_click(
            move |_, _, cx| {
                cx.stop_propagation();
                super::set_blocking(&shell, &tab, b.allowed, cx);
            },
        )
    });
    let blocker = MenuRow::new("site-blocker-row", "Block ads and trackers", r)
        .icon("shield.lefthalf.filled")
        .under(detail);
    let blocker = match blocker_switch {
        Some(switch) => blocker.control(switch),
        None => blocker.words(),
    };
    let blocker = if site.blocking_repair_action() == Some(true) {
        super::repair::resume_row(shell, tab_id, r, cx).unwrap_or(blocker)
    } else {
        blocker
    };
    let repair_tab = tab_id.to_owned();
    let developer = super::developer::enabled(shell.read(cx), tab_id);
    let (developer_shell, developer_tab) = (shell.clone(), tab_id.to_owned());
    div()
        .flex()
        .flex_col()
        .child(heading(r, "This site", None))
        .children(crate::page_engines::view::playback_help(
            shell, r, tab_id, cx,
        ))
        .child(
            MenuRow::new("site-repair", "Repair This Site", r)
                .icon("wrench.and.screwdriver")
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    let site = state(cx).tabs.tab(&repair_tab);
                    site.repair_open = true;
                    site.certificate_open = false;
                    site.cleared = None;
                    window.refresh();
                }),
        )
        .child(blocker)
        .child(
            MenuRow::new("site-developer", "Developer Mode", r)
                .icon("chevron.left.forwardslash.chevron.right")
                .control(
                    Switch::new("site-developer-toggle", "Developer Mode", developer, r).on_click(
                        move |_, _, cx| {
                            super::developer::toggle(&developer_shell, &developer_tab, cx)
                        },
                    ),
                ),
        )
        .children(adaptive_dark_row(shell, r, tab_id, cx))
        .children(crate::page_engines::view::engine_row(shell, r, tab_id, cx))
        .children(boosts(shell, r, tab_id, url, cx))
        .into_any_element()
}

/// Adaptive Dark Mode for the site, while Bay is dark and the page can adapt: one click turns it the other way.
fn adaptive_dark_row(
    shell: &Entity<Shell>,
    r: &Roles,
    tab_id: &str,
    cx: &mut Context<BrowserWindow>,
) -> Option<AnyElement> {
    let b = &shell.read(cx).store;
    if !crate::adaptive_dark::offered(b, tab_id, crate::adaptive_dark::app_dark(b, cx)) {
        return None;
    }
    let on = crate::adaptive_dark::chosen(b, tab_id);
    let (shell, tab) = (shell.clone(), tab_id.to_owned());
    let switch = Switch::new("site-adaptive-dark-toggle", "Adaptive Dark Mode", on, r).on_click(
        move |_, _, cx| {
            cx.stop_propagation();
            shell.update(cx, |shell, cx| {
                crate::adaptive_dark::toggle_site(shell, &tab, cx);
                shell.changed(cx);
            });
        },
    );
    Some(
        MenuRow::new("site-adaptive-dark", "Adaptive Dark Mode", r)
            .icon("circle.lefthalf.filled")
            .control(switch)
            .into_any_element(),
    )
}

/// The site's Boosts, each switched here, and New Boost (BoostRows).
fn boosts(shell: &Entity<Shell>, r: &Roles, tab_id: &str, url: &str, cx: &App) -> Vec<AnyElement> {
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
    let mut out = vec![heading(r, "Boosts", None)];
    for b in &list {
        let lit = b.enabled && on;
        let (shell, id) = (shell.clone(), b.id.clone());
        let (edit_shell, edit_id, edit_window) = (shell.clone(), id.clone(), window_id.clone());
        let switch = Switch::new(
            SharedString::from(format!("site-boost-on-{}", b.id)),
            b.name.clone(),
            lit,
            r,
        )
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            set_boost(&shell, &id, !lit, cx);
        });
        let row_id = SharedString::from(format!("site-boost-{}", b.id));
        out.push(
            MenuRow::new(row_id, b.name.clone(), r)
                .icon(if lit {
                    "paintbrush.pointed.fill"
                } else {
                    "paintbrush.pointed"
                })
                .when(!on, |row| row.under("Boosts are off"))
                .control(switch)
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
        MenuRow::new(
            "site-boost-new",
            if list.is_empty() {
                "Boost This Site"
            } else {
                "New Boost"
            },
            r,
        )
        .icon("plus")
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

/// The connection's row, which folds its certificate away.
fn connection_row(r: &Roles, tab_id: &str, site: &TabSite) -> AnyElement {
    let c = connection(site.security.as_ref());
    let has_cert = site
        .security
        .as_ref()
        .is_some_and(|s| s.certificate.is_some());
    let row = MenuRow::new("site-connection", c.title, r)
        .symbol(
            c.icon,
            match c.tone {
                Tone::Danger | Tone::Warning => r.problem,
                Tone::Plain => r.icon,
            },
        )
        .when_some(c.detail, MenuRow::under);
    if !has_cert {
        return row.words().into_any_element();
    }
    let tab = tab_id.to_owned();
    row.control(
        Icon::new("chevron.up")
            .size(TextRole::Badge.size())
            .color(ink(r.icon)),
    )
    .on_click(move |_, window, cx| {
        cx.stop_propagation();
        state(cx).tabs.tab(&tab).certificate_open = false;
        window.refresh();
    })
    .into_any_element()
}

/// The certificate's details.
fn certificate(r: &Roles, security: &model::SecurityInfo) -> AnyElement {
    let line = |(name, value): (&'static str, String)| {
        div()
            .flex()
            .gap(px(space::SMALL))
            .child(
                text(TextRole::Support, r.text_second, name)
                    .w(px(82.))
                    .flex_none(),
            )
            .child(
                text(TextRole::Support, r.text, value)
                    .flex_1()
                    .min_w_0()
                    .line_clamp(2),
            )
    };
    well(r)
        .flex_none()
        .m(px(space::TIGHT))
        .p(px(space::SMALL))
        .gap(px(space::HAIR))
        .children(certificate_rows(security).into_iter().map(line))
        .into_any_element()
}

/// The details: back to the first view, the site, its zoom, its permissions and Show Full URL.
#[allow(clippy::too_many_arguments)]
fn details(
    view: &BrowserWindow,
    theme: &Theme,
    r: &Roles,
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
        MenuRow::new("site-back", "Site Controls", r)
            .icon("chevron.left")
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                state(cx).tabs.tab(&t).details_open = false;
                window.refresh();
            })
    };
    let name = if host.is_empty() {
        crate::sidebar::tab_title(tab)
    } else {
        bay_core::input::idn::display_host(host)
    };
    let identity = div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(space::ITEM))
        .px(px(space::SMALL))
        .py(px(space::LABEL))
        .child(favicon(view, tab_id, theme, cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(text(TextRole::Section, r.text, name).truncate())
                .when(!tab.title.is_empty(), |d| {
                    d.child(text(TextRole::Support, r.text_second, tab.title.clone()).truncate())
                }),
        );
    let zoom_row = MenuRow::new("site-zoom", "Zoom", r)
        .icon("plus.magnifyingglass")
        .control(super::zoom::stepper(&shell, r, tab_id, tab.zoom.0, true));
    let mut col = div()
        .flex()
        .flex_col()
        .child(back)
        .child(identity)
        .child(zoom_row)
        .child(separator(r));
    col = col.children(media_rows(
        &shell,
        r,
        tab_id,
        &tab.url,
        origin.is_some(),
        cx,
    ));
    if origin.is_some() {
        col = col.children(crate::translate::view::rows(
            &crate::translate_host::host(&shell),
            r,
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
            let current = settings.map(|s| model::setting_value(s, p.kind).to_owned());
            let choices = p
                .choices
                .iter()
                .map(|v| model::choice_title(p.kind, v).into());
            let button =
                Select::new(
                    SharedString::from(format!("site-permission-{}", p.kind)),
                    p.title,
                    permission_label(settings, p.kind),
                    r,
                )
                .choices(choices)
                .size(ButtonSize::Small)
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
            let row_id = SharedString::from(format!("site-permission-row-{}", p.kind));
            col = col.child(
                MenuRow::new(row_id, p.title, r)
                    .icon(p.icon)
                    .control(button),
            );
        }
    }
    let full_url = {
        let shell = shell.clone();
        Switch::new("site-full-url", "Show full URL", show_full_url, r).on_click(move |_, _, cx| {
            cx.stop_propagation();
            update_store(&shell, cx, |b| {
                b.update_settings([("showFullUrl".to_owned(), serde_json::json!(!show_full_url))])
            });
        })
    };
    col.child(
        MenuRow::new("site-show-full-url", "Show full URL", r)
            .icon("text.alignleft")
            .control(full_url),
    )
    .into_any_element()
}

/// The page's video (Picture in Picture, and whether it opens by itself on this site) and Cast….
fn media_rows(
    shell: &Entity<Shell>,
    r: &Roles,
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
            MenuRow::new(
                "site-pip",
                if open {
                    "Exit Picture in Picture"
                } else {
                    "Picture in Picture"
                },
                r,
            )
            .icon(if open { "pip.exit" } else { "pip.enter" })
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                run_media(&shell, &tab, "pip", cx);
            })
            .into_any_element(),
        );
    }
    if video && web && everywhere {
        let (shell, tab) = (shell.clone(), tab_id.to_owned());
        let switch = Switch::new("site-auto-pip", "Automatic Picture in Picture", auto, r)
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                run_media(&shell, &tab, "autoPip", cx);
            });
        out.push(
            MenuRow::new("site-auto-pip-row", "Automatic Picture in Picture", r)
                .icon("pip")
                .control(switch)
                .into_any_element(),
        );
    }
    if web {
        let (shell, tab) = (shell.clone(), tab_id.to_owned());
        out.push(
            MenuRow::new("site-cast", "Cast…", r)
                .icon("tv.and.mediabox")
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    run_media(&shell, &tab, "cast", cx);
                })
                .into_any_element(),
        );
    }
    if !out.is_empty() {
        out.push(separator(r).into_any_element());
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
    crate::host::refresh_tab_window(shell, tab_id, cx);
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
            super::redraw_after(shell, tab_id, 1400., cx);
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
            b.toggle_bookmark(
                &space,
                &tab.url,
                super::page_title(&tab),
                tab.favicon.clone(),
            );
        }),
        "details" => {
            let t = state(cx).tabs.tab(tab_id);
            t.repair_open = false;
            t.details_open = !t.details_open;
        }
        _ => {}
    }
    crate::host::refresh_tab_window(shell, tab_id, cx);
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
            copy_text(
                &bay_runtime::command_bar::markdown_link(super::page_title(&tab), &tab.url),
                cx,
            );
            show(
                cx,
                &tab.window_id,
                Toast::new("link", "Copied URL as Markdown"),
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
    crate::host::refresh_tab_window(shell, tab_id, cx);
}
