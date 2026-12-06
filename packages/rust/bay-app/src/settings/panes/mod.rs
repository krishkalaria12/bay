//! The settings' panes (components/settings/panes), one file each: a list of sections over grouped rows.

mod advanced;
mod advanced_rows;
mod app_icon;
mod appearance;
mod autofill;
mod calendar;
mod coding_agents;
pub(super) mod data;
mod engine_icons;
mod engines;
mod extensions;
mod general;
mod general_rows;
mod kit;
mod links;
mod live_folders;
mod pane_state;
mod parts;
mod passwords;
mod plugins;
mod privacy;
mod search;
mod sheet_keys;
mod shortcuts;
mod spaces;
mod sync;
mod tabs;

use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px, relative,
};

use super::SettingsWindow;
use super::controls::not_yet;

pub use app_icon::restore as restore_app_icon;
pub use live_folders::open_sheet as open_live_sheet;
pub use pane_state::PaneState;
pub use privacy::open_dns_sheet;
pub use sheet_keys::on_key as sheet_key;
pub use spaces::drag_events as space_drag_events;
pub use sync::check_sheet as check_sync_sheet;
pub use sync::open_sheet as open_sync_sheet;

pub fn pane(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    if !crate::platform::capabilities::settings_pane(&view.nav.pane) {
        return vec![not_yet(theme, "gearshape", "Unavailable on this platform")];
    }
    match view.nav.pane.as_str() {
        "general" => general::general(view, theme, cx),
        "tabs" => tabs::tabs(view, theme, cx),
        "search" => search::search(view, theme, cx),
        "appearance" => appearance::appearance(view, theme, cx),
        "advanced" => advanced::advanced(view, theme, cx),
        "spaces" => match view.nav.space_id.clone() {
            Some(space) => spaces::space_details(view, &space, theme, cx),
            None => spaces::spaces(view, theme, cx),
        },
        "privacy" => privacy::pane(view, theme, cx),
        "passwords" => passwords::pane(view, theme, cx),
        "autofill" => autofill::pane(view, theme, cx),
        "extensions" => extensions::pane(view, theme, cx),
        "engines" => engines::pane(view, theme, cx),
        "sync" => sync::pane(view, theme, cx),
        "shortcuts" => shortcuts::pane(view, theme, cx),
        "links" => links::pane(view, theme, cx),
        "liveFolders" => live_folders::pane(view, theme, cx),
        "plugins" => plugins::pane(view, theme, cx),
        "calendar" => calendar::pane(view, theme, cx),
        other => {
            let item = bay_runtime::settings_nav::item_of(other);
            vec![not_yet(theme, item.icon, item.title)]
        }
    }
}

/// A picture of a choice with its title under it, ringed when chosen (ModeChoice, MaterialChoice and the rest).
pub(super) fn choice_card(
    id: String,
    theme: &Theme,
    picture: gpui::Div,
    title: &str,
    selected: bool,
    chosen: impl Fn(&mut gpui::App) + 'static,
) -> AnyElement {
    let form = form_colors(theme.dark);
    let accent = color(form.accent);
    div()
        .id(SharedString::from(id))
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(7.))
        .role(gpui::Role::RadioButton)
        .aria_label(SharedString::from(title.to_owned()))
        .focusable()
        .tab_stop(true)
        .keyboard_click_on_key_down()
        .on_focus_visible_paint(crate::settings::focus_ring::painter(theme.dark))
        .aria_toggled(if selected {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        })
        .on_click(move |_, _, cx| chosen(cx))
        .child(
            picture
                .w_full()
                .h(px(84.))
                .rounded(px(9.))
                .overflow_hidden()
                .border(px(if selected { 2.5 } else { 1. }))
                .border_color(if selected {
                    accent
                } else {
                    color(form.group_border)
                }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .when(selected, |d| {
                    d.child(
                        div()
                            .size(px(14.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(Icon::new("checkmark.circle.fill").size(12.).color(accent)),
                    )
                })
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(color(if selected {
                            &theme.text_primary
                        } else {
                            &theme.text_secondary
                        }))
                        .child(SharedString::from(title.to_owned())),
                ),
        )
        .into_any_element()
}

/// A small window: a sidebar of bars beside a page (MiniWindow), light or dark.
pub(super) fn mini_window(dark: bool, accent_row: Option<usize>, accent: gpui::Rgba) -> gpui::Div {
    let bar = color(if dark {
        "rgba(255,255,255,0.22)"
    } else {
        "rgba(0,0,0,0.16)"
    });
    let page = color(if dark { "#2C2C2F" } else { "#FFFFFF" });
    div()
        .flex_1()
        .h_full()
        .p(px(6.))
        .flex()
        .gap(px(5.))
        .bg(color(if dark { "#1E1E21" } else { "#EBEBED" }))
        .child(
            div()
                .w(relative(0.28))
                .pt(px(8.))
                .flex()
                .flex_col()
                .gap(px(3.))
                .children((0..3).map(|i| {
                    div()
                        .h(px(5.))
                        .rounded(px(2.5))
                        .bg(if Some(i) == accent_row { accent } else { bar })
                })),
        )
        .child(div().flex_1().rounded(px(4.)).bg(page))
}

/// A site's favicon (Favicon), from the default profile's icons; a globe until it's known.
pub(super) fn site_icon(
    shell: &gpui::Entity<crate::app::Shell>,
    url: &str,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    site_icon_size(shell, url, 16., theme, cx)
}

pub(super) fn site_icon_size(
    shell: &gpui::Entity<crate::app::Shell>,
    url: &str,
    size: f32,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    match shell
        .update(cx, |shell, _| shell.engine.favicon("", url, None))
        .or_else(|| crate::engine::bundled::site_icon(url, theme.dark))
    {
        Some(image) => gpui::img(image)
            .size(px(size))
            .rounded(px(if size > 18. { 4. } else { 3. }))
            .into_any_element(),
        None => favicon_fallback(url, size, theme),
    }
}

/// A site's icon before its page's is known (FaviconFallback): the host's initial on a tile, else a globe.
fn favicon_fallback(url: &str, size: f32, theme: &Theme) -> AnyElement {
    let Some(initial) = bay_runtime::settings_panes::host_initial(url) else {
        return div()
            .size(px(size))
            .flex()
            .items_center()
            .justify_center()
            .child(
                Icon::new("globe")
                    .size(size - 3.)
                    .color(color(&theme.text_secondary)),
            )
            .into_any_element();
    };
    let tile = (size * 14. / 16.).round();
    div()
        .size(px(size))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .size(px(tile))
                .rounded(px(tile * 0.32))
                .flex()
                .items_center()
                .justify_center()
                .bg(color(if theme.dark {
                    "rgba(247,245,255,0.2)"
                } else {
                    "rgba(0,0,0,0.13)"
                }))
                .text_size(px((tile * 0.64).round()))
                .line_height(px(tile))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(color(&theme.text_secondary))
                .child(SharedString::from(initial)),
        )
        .into_any_element()
}

/// The sheet one of the later panes has open over the window (a link rule's editor, a plugin's details), if any.
pub fn pane_sheet(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    engines::sheet(view, theme, cx)
        .or_else(|| links::rule_sheet(view, theme, cx))
        .or_else(|| sync::sync_sheet(view, theme, cx))
        .or_else(|| plugins::plugin_sheet(view, theme, cx))
        .or_else(|| live_folders::connect_sheet(view, theme, cx))
        .or_else(|| coding_agents::spaces_sheet(view, theme, cx))
        .or_else(|| crate::extensions::overlays::settings_dialog(theme, cx))
}
