//! What the address field holds for the site (toolbar/Toolbar.tsx AddressField): the warning on a page that isn't
//! secure, the zoom button while the page isn't at 100%, and the Site Controls button (under the pointer in the
//! toolbar; always in the sidebar, beside Copy Link).

use bay_runtime::site::Popover;
use bay_runtime::site::controls::{Level, insecure_warning};
use bay_runtime::site::zoom::{indicator_icon, indicator_shown, label};
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{AnyElement, App, Context, Entity, MouseButton, SharedString, div, prelude::*, px};

use super::{copy_text, toggle};
use crate::app::Shell;
use crate::capture::toast::{Toast, show};
use crate::window::{BrowserWindow, layout};

/// The sidebar's address field's place in the window: left, top, width, height.
pub fn sidebar_field_frame(sidebar_left: f32, sidebar_width: f32) -> (f32, f32, f32, f32) {
    (
        sidebar_left + layout::SIDEBAR_INSET,
        crate::sidebar::FIELD_TOP,
        sidebar_width - 2. * layout::SIDEBAR_INSET,
        crate::sidebar::FIELD_HEIGHT,
    )
}

/// A small button in the field (ToolbarButton at 24 or 28 points).
fn field_button(
    id: impl Into<gpui::ElementId>,
    theme: &Theme,
    icon: &str,
    tip: &str,
    size: f32,
    box_size: f32,
    pressed: bool,
) -> gpui::Stateful<gpui::Div> {
    let hover = color(&theme.toolbar_hover);
    div()
        .id(id.into())
        .flex_none()
        .size(px(box_size))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(if box_size > 26. { 7. } else { 6. }))
        .when(pressed, |d| d.bg(color(&theme.toolbar_pressed)))
        .hover(move |s| s.bg(hover))
        .role(gpui::Role::Button)
        .aria_label(SharedString::from(tip.to_owned()))
        .tooltip(bay_widgets::tooltip(tip.to_owned()))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(Icon::new(icon).size(size).color(color(&theme.icon)))
}

/// The tab's zoom and whether its page warns.
fn facts(shell: &Entity<Shell>, tab_id: &str, cx: &App) -> (f64, Option<Level>, bool) {
    let zoom = shell
        .read(cx)
        .store
        .tabs
        .get(tab_id)
        .map_or(1., |t| t.zoom.0);
    let site = super::tab(tab_id, cx);
    (
        zoom,
        insecure_warning(site.security.as_ref()),
        site.popover == Some(Popover::SiteControls),
    )
}

fn warning(
    shell: &Entity<Shell>,
    theme: &Theme,
    tab_id: &str,
    level: Level,
    height: f32,
) -> AnyElement {
    let (shell, tab) = (shell.clone(), tab_id.to_owned());
    div()
        .id("address-insecure")
        .absolute()
        .left(px(7.))
        .top_0()
        .h(px(height))
        .w(px(18.))
        .flex()
        .items_center()
        .justify_center()
        .tooltip(bay_widgets::tooltip("Connection is not secure"))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            toggle(&shell, &tab, Popover::SiteControls, cx);
        })
        .child(
            Icon::new("lock.open.trianglebadge.exclamationmark.fill")
                .size(12.)
                .color(color(if level == Level::CertificateError {
                    "#FF5F57"
                } else {
                    &theme.text_secondary
                })),
        )
        .into_any_element()
}

fn zoom_button(shell: &Entity<Shell>, theme: &Theme, tab_id: &str, zoom: f64) -> AnyElement {
    let (shell, tab) = (shell.clone(), tab_id.to_owned());
    field_button(
        "address-zoom",
        theme,
        indicator_icon(zoom),
        &label(zoom),
        13.,
        24.,
        false,
    )
    .on_click(move |_, _, cx| {
        cx.stop_propagation();
        toggle(&shell, &tab, Popover::Zoom, cx);
    })
    .into_any_element()
}

/// The toolbar field's room for these at its start and end.
pub fn toolbar_padding(view: &BrowserWindow, tab_id: &str, cx: &App) -> (f32, f32) {
    let (zoom, warn, _) = facts(&view.shell, tab_id, cx);
    (
        if warn.is_some() { 28. } else { 10. },
        3. + 24. + if indicator_shown(zoom) { 24. } else { 0. },
    )
}

/// The toolbar field's site buttons: the warning at its start, the zoom button and (under the pointer) Site
/// Controls at its end. The field is the "toolbar-url" group.
pub fn toolbar_accessories(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    cx: &mut Context<BrowserWindow>,
) -> Vec<AnyElement> {
    let shell = &view.shell;
    let Some(url) = shell.read(cx).store.tabs.get(tab_id).map(|t| t.url.clone()) else {
        return Vec::new();
    };
    if url.is_empty() {
        return Vec::new();
    }
    let (zoom, warn, open) = facts(shell, tab_id, cx);
    let mut out: Vec<AnyElement> = warn
        .map(|level| warning(shell, theme, tab_id, level, 30.))
        .into_iter()
        .collect();
    let controls = {
        let (shell, tab) = (shell.clone(), tab_id.to_owned());
        field_button(
            "address-site-controls",
            theme,
            "slider.horizontal.3",
            "Site Controls",
            13.,
            24.,
            open,
        )
        .when(!open, |d| {
            d.invisible().group_hover("toolbar-url", |s| s.visible())
        })
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            toggle(&shell, &tab, Popover::SiteControls, cx);
        })
    };
    out.push(
        div()
            .absolute()
            .right(px(3.))
            .top_0()
            .bottom_0()
            .flex()
            .items_center()
            .when(indicator_shown(zoom), |d| {
                d.child(zoom_button(shell, theme, tab_id, zoom))
            })
            .child(controls)
            .into_any_element(),
    );
    out
}

/// Copy Link in the sidebar's field (copyPageUrl): the page's clean address.
fn copy_page_url(shell: &Entity<Shell>, tab_id: &str, cx: &mut App) {
    let Some(tab) = shell.read(cx).store.tabs.get(tab_id).cloned() else {
        return;
    };
    if tab.url.is_empty() {
        return;
    }
    let clean = bay_core::input::clean::clean_url(&tab.url);
    copy_text(&clean, cx);
    let title = if clean != tab.url {
        "Copied a clean link without trackers"
    } else {
        "Copied Current URL"
    };
    show(cx, &tab.window_id, Toast::new("link", title));
}

/// The sidebar field's site buttons and its room for them at the start and end: the warning, the zoom button, Copy
/// Link and Site Controls (SidebarAddressRow).
pub fn sidebar_field_accessories(
    view: &BrowserWindow,
    theme: &Theme,
    cx: &mut Context<BrowserWindow>,
) -> (Vec<AnyElement>, (f32, f32)) {
    let shell = &view.shell;
    let Some(tab_id) = shell.read(cx).store.active_tab_id(&view.id, None) else {
        return (Vec::new(), (10., 10.));
    };
    if shell
        .read(cx)
        .store
        .tabs
        .get(&tab_id)
        .is_none_or(|t| t.url.is_empty())
    {
        return (Vec::new(), (10., 10.));
    }
    let (zoom, warn, open) = facts(shell, &tab_id, cx);
    let height = crate::sidebar::FIELD_HEIGHT;
    let mut out: Vec<AnyElement> = warn
        .map(|level| warning(shell, theme, &tab_id, level, height))
        .into_iter()
        .collect();
    let copy = {
        let (shell, tab) = (shell.clone(), tab_id.clone());
        field_button(
            "sidebar-copy-link",
            theme,
            "link",
            "Copy Link",
            14.,
            26.,
            false,
        )
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            copy_page_url(&shell, &tab, cx);
        })
    };
    let controls = {
        let (shell, tab) = (shell.clone(), tab_id.clone());
        field_button(
            "sidebar-site-controls",
            theme,
            "slider.horizontal.3",
            "Site Controls",
            15.,
            28.,
            open,
        )
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            toggle(&shell, &tab, Popover::SiteControls, cx);
        })
    };
    let zoomed = indicator_shown(zoom);
    out.push(
        div()
            .absolute()
            .right(px(3.))
            .top_0()
            .bottom_0()
            .flex()
            .items_center()
            .when(zoomed, |d| {
                d.child(zoom_button(shell, theme, &tab_id, zoom))
            })
            .child(copy)
            .child(controls)
            .into_any_element(),
    );
    let right = 3. + 26. + 28. + if zoomed { 24. } else { 0. } + 2.;
    (out, (if warn.is_some() { 28. } else { 10. }, right))
}
