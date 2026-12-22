//! What Settings' sections and pages show: headings over grouped rows.

mod advanced;
mod app_icon;
mod appearance;
mod apps;
mod autofill;
mod calendar;
pub mod data;
mod engine_icons;
mod engines;
mod extensions;
mod general;
mod general_rows;
pub mod kit;
mod links;
mod pane_state;
mod passwords;
mod preferences;
mod privacy;
mod search;
pub mod sheet_keys;
mod shortcuts;
mod spaces;
mod tabs;

use bay_runtime::settings_nav::Page;
use bay_theme::design::{Roles, corner, space};
use bay_widgets::color;
use bay_widgets::ui::{Notice, RadioCard, ink, letter_tile};
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, SharedString, Styled, Window, div, px,
    relative,
};

use super::{Host, SettingsWindow};

pub use app_icon::restore as restore_app_icon;
pub use pane_state::PaneState;
pub use privacy::open_dns_sheet;
pub use sheet_keys::on_key as sheet_key;
pub use spaces::drag_events as space_drag_events;

/// In place of a pane this desktop doesn't have.
fn missing(icon: &'static str, title: &'static str, roles: &Roles) -> AnyElement {
    Notice::empty(icon, title, roles).into_any_element()
}

pub fn pane(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    if !bay_platform::capabilities::settings_pane(&view.nav.pane) {
        return vec![missing("gearshape", "Not available on this system", roles)];
    }
    if let Some(pane) = view.host.clone().pane(view, roles, cx) {
        return pane;
    }
    match view.nav.pane.as_str() {
        "general" => general::general(view, roles, cx),
        "askBefore" => general::ask_before(view, roles, cx),
        "appearance" => appearance::appearance(view, roles, cx),
        "tabs" => tabs::tabs(view, roles, cx),
        "previews" => tabs::previews(view, roles, cx),
        "links" => links::pane(view, roles, cx),
        "cleanUp" => tabs::clean_up(view, roles, cx),
        "search" => search::search(view, roles, cx),
        "searchEngine" => search::engines(view, roles, cx),
        "siteShortcuts" => search::site_shortcuts(view, roles, cx),
        "shortcuts" => shortcuts::pane(view, roles, cx),
        "spaces" => match view.nav.space_id.clone() {
            Some(space) => spaces::space_details(view, &space, roles, cx),
            None => spaces::spaces(view, roles, cx),
        },
        "privacy" => privacy::pane(view, roles, cx),
        "passwords" => passwords::pane(view, roles, cx),
        "autofill" => autofill::pane(view, roles, cx),
        "filters" => privacy::filters(view, roles, cx),
        "sitePermissions" => privacy::sites(view, roles, cx),
        "appLinks" => privacy::app_links(view, roles, cx),
        "apps" => apps::pane(view, roles, cx),
        "extensions" => extensions::pane(view, roles, cx),
        "calendar" => calendar::pane(view, roles, cx),
        "advanced" => advanced::advanced(view, roles, cx),
        "siteRules" => engines::site_rules(view, roles, cx),
        "streaming" => engines::streaming(view, roles, cx),
        other => {
            let page = Page::of(other);
            vec![missing(page.look().icon, page.title, roles)]
        }
    }
}

/// A picture of a choice with its title under it, ticked when chosen.
pub(super) fn choice_card(
    id: String,
    roles: &Roles,
    picture: gpui::Div,
    title: &str,
    selected: bool,
    chosen: impl Fn(&mut gpui::App) + 'static,
) -> AnyElement {
    RadioCard::new(SharedString::from(id), title.to_owned(), selected, roles)
        .picture(
            picture
                .w_full()
                .h(px(84.))
                .rounded(px(corner::CONTROL))
                .overflow_hidden()
                .border(px(1.))
                .border_color(ink(roles.group_edge)),
        )
        .on_click(move |_, _, cx| chosen(cx))
        .into_any_element()
}

/// Choices side by side, each as wide as the others.
pub(super) fn choice_cards(cards: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .gap(px(space::ROW))
        .children(cards)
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

/// A site's favicon, from the default profile's icons; its first letter or a globe until it's known.
pub fn site_icon(
    host: &Host,
    url: &str,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    site_icon_size(host, url, 16., roles, cx)
}

pub fn site_icon_size(
    host: &Host,
    url: &str,
    size: f32,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    match host.site_icon(url, roles.dark, cx) {
        Some(image) => gpui::img(image)
            .size(px(size))
            .rounded(px(corner::MARK))
            .into_any_element(),
        None => {
            let letter = bay_runtime::settings_panes::host_initial(url).unwrap_or_default();
            letter_tile(roles, &letter, size).into_any_element()
        }
    }
}

/// The sheet one of the later panes has open over the window (a link rule's editor, a plugin's details), if any.
pub fn pane_sheet(
    view: &mut SettingsWindow,
    roles: &Roles,
    window: &Window,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    engines::sheet(view, roles, cx)
        .or_else(|| links::rule_sheet(view, roles, cx))
        .or_else(|| view.host.clone().sheet(view, roles, cx))
        .or_else(|| view.host.extension_dialog(&view.theme(window, cx), cx))
}
