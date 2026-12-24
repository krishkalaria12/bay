//! A tab's icon where Chrome has none for its page (components/ui/primitives.tsx): Bay's mark on a new tab
//! (NewTabIcon), the symbol of one of Bay's own pages, the host's initial on a tile, or a globe (FaviconFallback).

use bay_runtime::site::address::own_page;
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{AnyElement, SharedString, div, prelude::*, px};

/// assets/new-tab-bay.svg drawn at `size`: the app icon's sun over its horizon and a fainter line below, in white or
/// black at 40 %.
pub fn new_tab_mark(size: f32, dark: bool) -> AnyElement {
    // The SVG's 720-unit view box (from 152, 231) at `size`.
    let k = size / 720.;
    let ink = if dark { gpui::white() } else { gpui::black() };
    let stroke = 84. * k;
    let line = |x1: f32, x2: f32, y: f32| {
        div()
            .absolute()
            .left(px((x1 - 152.) * k - stroke / 2.))
            .top(px((y - 231.) * k - stroke / 2.))
            .w(px((x2 - x1) * k + stroke))
            .h(px(stroke))
            .rounded(px(stroke / 2.))
            .bg(ink)
    };
    let radius = 290. * k;
    div()
        .relative()
        .size(px(size))
        .flex_none()
        .opacity(if dark { 0.4 } else { 0.42 })
        .child(
            div()
                .absolute()
                .left(px((222. - 152.) * k))
                .top(px((590. - 231.) * k - radius))
                .w(px(2. * radius))
                .h(px(radius))
                .rounded_tl(px(radius))
                .rounded_tr(px(radius))
                .bg(ink),
        )
        .child(line(202., 822., 712.))
        .child(line(352., 672., 840.).opacity(0.55))
        .into_any_element()
}

/// How strong the tile behind a letter is, of the letter's own color.
const TILE_FILL: f32 = 0.2;

/// The symbol of the app's own page, else the host's initial on a rounded tile, or a globe for an address without one
/// (FaviconFallback).
pub fn fallback(url: &str, size: f32, theme: &Theme) -> AnyElement {
    let own = own_page(url).map(|page| page.symbol);
    let initial = bay_runtime::tab_icon::host_initial(url);
    if own.is_some() || initial.is_empty() {
        return div()
            .size(px(size))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .child(
                Icon::new(own.unwrap_or("globe"))
                    .size(size - 2.)
                    .color(color(&theme.icon)),
            )
            .into_any_element();
    }
    let tile = (size * 14. / 16.).round();
    let letter = color(&theme.icon);
    let fill = gpui::Rgba {
        a: letter.a * TILE_FILL,
        ..letter
    };
    div()
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .size(px(tile))
                .rounded(px(tile * 0.32))
                .bg(fill)
                .flex()
                .items_center()
                .justify_center()
                .text_size(px((tile * 0.64).round()))
                .line_height(px(tile))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(letter)
                .child(SharedString::from(initial)),
        )
        .into_any_element()
}

/// Never fetch a page or start a live folder refresh to decorate a tab.
pub(super) fn pull_request(
    tab: &bay_state::model::Tab,
) -> Option<bay_runtime::pull_request::Status> {
    if tab.custom_icon.is_some() || !tab.url.contains("/pull/") {
        return None;
    }
    crate::live::read(|live| {
        bay_runtime::pull_request::status(live, &tab.space_id, &tab.url, crate::live::now())
    })
}

pub(super) fn pull_request_icon(
    status: bay_runtime::pull_request::Status,
    size: f32,
    dark: bool,
) -> AnyElement {
    use bay_runtime::pull_request::Status;
    let colors = crate::live::block::live_colors(dark);
    let (symbol, tint, label) = match status {
        Status::Draft => ("circle.dotted", colors.draft, "Draft pull request"),
        Status::Open => ("arrow.triangle.pull", colors.success, "Open pull request"),
        Status::Merged => (
            "checkmark.circle.fill",
            colors.merged,
            "Merged pull request",
        ),
        Status::Closed => ("xmark.circle.fill", colors.failure, "Closed pull request"),
    };
    div()
        .id("pull-request-status")
        .role(gpui::Role::Image)
        .aria_label(label)
        .child(Icon::new(symbol).size(size).weight(600).color(tint))
        .into_any_element()
}
