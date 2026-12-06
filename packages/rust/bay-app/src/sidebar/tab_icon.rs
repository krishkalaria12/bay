//! A tab's icon before Chrome has its page's (components/ui/primitives.tsx): Bay's mark on a new tab (NewTabIcon), the
//! host's initial on a tile, or a globe (FaviconFallback).

use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{AnyElement, SharedString, div, prelude::*, px, rgba};

/// assets/new-tab-bay.svg drawn at `size`: the app icon's sun over its horizon and a fainter line below, in white or
/// black at 40 %.
pub fn new_tab_mark(size: f32, dark: bool) -> AnyElement {
    // The SVG's 720-unit view box (from 152, 231) at `size`.
    let k = size / 720.;
    let ink = if dark {
        rgba(0xffffffff)
    } else {
        rgba(0x000000ff)
    };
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

/// The host's initial on a rounded tile, or a globe for an address without one (FaviconFallback).
pub fn fallback(url: &str, size: f32, theme: &Theme) -> AnyElement {
    let initial = bay_runtime::tab_icon::host_initial(url);
    if initial.is_empty() {
        return div()
            .size(px(size))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .child(
                Icon::new("globe")
                    .size(size - 3.)
                    .color(color(&theme.text_secondary)),
            )
            .into_any_element();
    }
    let tile = (size * 14. / 16.).round();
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
                .bg(color(if theme.dark {
                    "rgba(247,245,255,0.2)"
                } else {
                    "rgba(0,0,0,0.13)"
                }))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px((tile * 0.64).round()))
                .line_height(px(tile))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(color(&theme.text_secondary))
                .child(SharedString::from(initial)),
        )
        .into_any_element()
}
