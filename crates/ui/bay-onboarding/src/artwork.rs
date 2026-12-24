//! The pictures in setup: the intro's sweep and wordmark, Bay's night sky, and windows and paper in miniature.

use bay_theme::design::{Roles, corner};
use bay_widgets::color;
use bay_widgets::ui::{PictureInks, ink};
use gpui::{
    AnyElement, Div, IntoElement, Length, ParentElement, Styled, div, linear_color_stop,
    linear_gradient, point, prelude::FluentBuilder, px, relative,
};

use super::ui::space_color;

/// Bay's half of the import: its icon's night sky, and the light in it.
pub(super) const BAY_SKY: &str = "#2A2C4B";
pub(super) const BAY_GLOW: &str = "#E8714A";
pub(super) const WHITE: &str = "#FFFFFF";
/// The colors that sweep over the intro.
pub(super) const SWEEP: [&str; 6] = [
    "#0358F7", "#5092C7", "#E1E1FE", "#FFD400", "#FA3D1D", "#FD02F5",
];
/// How large the intro's “Bay” is.
pub(super) const WORDMARK: f32 = 64.;
/// The receipt's stamp once it's paid.
pub(super) const STAMP: &str = "#2F9E5B";
/// How large the postcard's postmark is lettered.
pub(super) const POSTMARK: f32 = 6.;

/// What the intro's sweep is over, and how strong it is there.
pub(super) fn sweep_ground(dark: bool) -> (&'static str, f32) {
    if dark {
        ("#000000", 0.9)
    } else {
        ("#FEFFFF", 0.6)
    }
}

/// A line of text in miniature.
pub(super) fn line(width: impl Into<Length> + Clone, color: gpui::Rgba) -> Div {
    div().h(px(6.)).w(width).rounded(px(3.)).bg(color)
}

/// The window buttons in a miniature window (PreviewTrafficLights).
pub(super) fn traffic_lights(size: f32, gap: f32) -> Div {
    div().flex().gap(px(gap)).children(
        ["#FF5F57", "#FEBC2E", "#28C840"].map(|c| div().size(px(size)).rounded_full().bg(color(c))),
    )
}

/// A soft light behind an icon.
pub(super) fn glow(tint: &str, size: f32, opacity: f32, top: f32) -> AnyElement {
    let c = color(tint);
    div()
        .absolute()
        .top(px(top + 12.))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(
            div()
                .size(px(size - 24.))
                .rounded_full()
                .bg(c)
                .opacity(opacity)
                .shadow(vec![gpui::BoxShadow {
                    color: c.into(),
                    offset: point(px(0.), px(0.)),
                    blur_radius: px(70.),
                    spread_radius: px(10.),
                    inset: false,
                }]),
        )
        .into_any_element()
}

/// The window in miniature: its space's colors top to bottom, its tabs where the layout puts them (WindowPreview).
pub(super) fn window_picture(
    roles: &Roles,
    space: Option<&bay_state::model::Space>,
    layout: &str,
) -> AnyElement {
    let theme = bay_theme::theme_for_rc(&bay_theme::space_theme_key(space, roles.dark, false));
    let bar = PictureInks::new(roles).bar;
    let line = |w: f32| line(relative(w), bar);
    let card = color(&theme.card);
    let sidebar = layout == "sidebar";
    let chrome = if sidebar {
        div()
            .w(px(70.))
            .pt(px(4.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(traffic_lights(7., 4.).mb(px(6.)))
            .child(div().h(px(16.)).w(relative(0.9)).rounded(px(5.)).bg(card))
            .children([0.8, 0.6, 0.7].map(line))
    } else {
        div()
            .h(px(18.))
            .flex()
            .items_center()
            .gap(px(6.))
            .child(traffic_lights(7., 4.).mr(px(6.)))
            .child(div().h(px(14.)).w(px(56.)).rounded(px(5.)).bg(card))
            .children((0..2).map(|_| self::line(px(44.), bar)))
    };
    div()
        .w(px(280.))
        .h(px(184.))
        .rounded(px(corner::CARD))
        .p(px(7.))
        .gap(px(6.))
        .border(px(1.))
        .border_color(ink(roles.group_edge))
        .overflow_hidden()
        .relative()
        .bg(color(&theme.window_tint[0]))
        .flex()
        .when(!sidebar, |d| d.flex_col())
        // The gradient ends 12 pt above the foot, and the top color shows below it.
        .when(theme.window_tint[0] != theme.window_tint[1], |d| {
            d.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(170.))
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(color(&theme.window_tint[0]), 0.),
                        linear_color_stop(color(&theme.window_tint[1]), 1.),
                    )),
            )
        })
        .child(chrome)
        .child(
            div()
                .flex_1()
                .rounded(px(7.))
                .bg(card)
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .w(relative(0.62))
                        .h(px(22.))
                        .rounded(px(7.))
                        .bg(ink(roles.ground[0]))
                        .border(px(1.))
                        .border_color(color(&format!("{}99", space_color(space)))),
                ),
        )
        .into_any_element()
}
