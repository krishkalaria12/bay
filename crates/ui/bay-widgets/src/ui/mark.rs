//! Small marks: the spinner, a shortcut's keys, and the letter that stands in for a site's icon.

use std::time::Duration;

use bay_runtime::bar_actions::keycap_tokens;
use bay_theme::design::{Roles, TextRole, corner, letter_shades, space};
use gpui::{
    App, Div, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div, px,
};

use super::{ink, round, typed};
use crate::Icon;

/// Something is going on: dots round a circle, one brightest, which moves on eight times a turn. Still with Reduce
/// Motion.
#[derive(IntoElement)]
pub struct Spinner {
    color: bay_theme::Rgba,
    size: f32,
}

impl Spinner {
    const DOTS: u8 = 8;
    const STEP: f64 = 0.1;

    pub fn new(color: bay_theme::Rgba) -> Self {
        Self { color, size: 14. }
    }

    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for Spinner {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let lit = if cx.reduce_motion() {
            0
        } else {
            crate::frames::redraw_after(Duration::from_secs_f64(Self::STEP), window, cx);
            (crate::clock::now() / Self::STEP) as u64 % u64::from(Self::DOTS)
        };
        let dot = (self.size / 5.).max(2.);
        let radius = round(self.size - dot);
        let color = self.color;
        div()
            .relative()
            .flex_none()
            .size(px(self.size))
            .children((0..Self::DOTS).map(move |i| {
                let turn = f32::from(i) / f32::from(Self::DOTS);
                let (sin, cos) = (turn * std::f32::consts::TAU).sin_cos();
                let behind = (lit as f32 / f32::from(Self::DOTS) - turn).rem_euclid(1.);
                div()
                    .absolute()
                    .left(px(radius + radius * sin))
                    .top(px(radius - radius * cos))
                    .size(px(dot))
                    .rounded(px(round(dot)))
                    .bg(ink(bay_theme::Rgba {
                        a: color.a * (1. - 0.8 * behind),
                        ..color
                    }))
            }))
    }
}

/// A shortcut as keys ("⌘T"), one cap to a key.
pub fn key_hint(roles: &Roles, hint: &str) -> Div {
    let r = *roles;
    div()
        .flex()
        .flex_none()
        .gap(px(space::HAIR))
        .children(keycap_tokens(hint).into_iter().map(move |key| {
            typed(div(), TextRole::Badge)
                .h(px(18.))
                .min_w(px(18.))
                .px(px(space::TIGHT))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(corner::MARK))
                .bg(ink(r.hovered))
                .text_color(ink(r.text_second))
                .child(SharedString::from(key.to_owned()))
        }))
}

/// A site with no icon: its first letter in a tile, or a globe with none.
pub fn letter_tile(roles: &Roles, letter: &str, size: f32) -> Div {
    let tile = div()
        .flex_none()
        .size(px(size))
        .flex()
        .items_center()
        .justify_center();
    if letter.is_empty() {
        return tile.child(Icon::new("globe").size(size * 0.8).color(ink(roles.icon)));
    }
    let [ground, shade] =
        letter_shades(letter, roles.dark).unwrap_or([roles.control_pressed, roles.text_second]);
    tile.rounded(px(size * 0.25))
        .bg(ink(ground))
        .text_size(px(size * 0.6))
        .line_height(px(size))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(ink(shade))
        .child(SharedString::from(letter.to_owned()))
}
