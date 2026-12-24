//! The parts of the command bar's rows, and a site's icon.

use bay_runtime::command_bar::presentation::highlights;
use bay_runtime::site::address::own_page;
use bay_theme::design::{Roles, TextRole, corner, space};
use bay_widgets::Icon;
use bay_widgets::ui::{icon_tile, ink, letter_tile, text};
use gpui::{AnyElement, FontWeight, ImageSource, SharedString, div, img, prelude::*, px};

/// A site's icon: its picture, else the symbol of one of Bay's own pages, else its host's first letter in a tile, else a
/// globe.
pub fn site_icon(
    image: Option<impl Into<ImageSource>>,
    url: &str,
    size: f32,
    roles: &Roles,
) -> AnyElement {
    match image {
        Some(image) => img(image)
            .flex_none()
            .size(px(size))
            .rounded(px(corner::MARK))
            .into_any_element(),
        None => {
            if let Some(page) = own_page(url) {
                return Icon::new(page.symbol)
                    .size(size - space::HAIR)
                    .color(ink(roles.icon))
                    .into_any_element();
            }
            let letter = bay_runtime::tab_icon::host_initial(url);
            letter_tile(roles, &letter, size).into_any_element()
        }
    }
}

/// A tab's icon: its own symbol or emoji, else its site's, else nothing for a tab with no page yet.
pub fn tab_icon(
    custom: Option<&str>,
    image: Option<impl Into<ImageSource>>,
    url: &str,
    size: f32,
    roles: &Roles,
) -> AnyElement {
    if let Some(custom) = custom {
        return own_icon(custom, size, roles);
    }
    if url.is_empty() && image.is_none() {
        return div().size(px(size)).flex_none().into_any_element();
    }
    site_icon(image, url, size, roles)
}

/// The symbol or emoji a tab was given.
fn own_icon(custom: &str, size: f32, roles: &Roles) -> AnyElement {
    let Some(symbol) = custom.strip_prefix("symbol:") else {
        return div()
            .flex_none()
            .text_size(px(size))
            .text_color(ink(roles.text))
            .child(SharedString::from(custom.to_owned()))
            .into_any_element();
    };
    let color = bay_runtime::symbol_colors::icon_color(Some(custom), roles.dark)
        .map_or_else(|| ink(roles.text), gpui::rgb);
    Icon::new(symbol)
        .size(size - space::HAIR)
        .weight(600)
        .color(color)
        .into_any_element()
}

/// A calculation's answer: its sign in a tile, and the sum over the answer.
pub fn calculation(roles: &Roles, expression: &str, value: &str) -> AnyElement {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(space::ROW))
        .child(icon_tile(roles, "equal"))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(space::HAIR))
                .child(text(TextRole::Support, roles.text_second, expression.to_owned()).truncate())
                .child(text(TextRole::PageTitle, roles.text, value.to_owned()).truncate()),
        )
        .into_any_element()
}

/// A row's words with the part that matches `typed` stronger; in a search, the part that adds to it.
pub fn styled(text: String, typed: &str, search: bool) -> gpui::StyledText {
    let ranges = highlights(&text, typed, search);
    gpui::StyledText::new(text).with_highlights(ranges.into_iter().map(|range| {
        (
            range,
            gpui::HighlightStyle {
                font_weight: Some(FontWeight::SEMIBOLD),
                ..Default::default()
            },
        )
    }))
}
