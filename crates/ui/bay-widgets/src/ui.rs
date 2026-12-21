//! Concise GPUI layout, text, and icon-box helpers shared across desktop UI crates.

use gpui::{Div, Hsla, ParentElement, Rgba, SharedString, Styled, div, px};

use crate::Icon;

/// Horizontal flex row with vertically centred items (`flex().flex_row().items_center()`).
#[inline]
pub fn h_stack() -> Div {
    div().flex().flex_row().items_center()
}

/// Horizontal flex row with vertically centred items and a gap in points.
#[inline]
pub fn h_gap(gap: f32) -> Div {
    h_stack().gap(px(gap))
}

/// Vertical flex column (`flex().flex_col()`).
#[inline]
pub fn v_stack() -> Div {
    div().flex().flex_col()
}

/// Vertical flex column with a gap in points.
#[inline]
pub fn v_gap(gap: f32) -> Div {
    v_stack().gap(px(gap))
}

/// Flex box centring its children on both axes (`flex().items_center().justify_center()`).
#[inline]
pub fn centered() -> Div {
    div().flex().items_center().justify_center()
}

/// Flexible spacer (`div().flex_1()`).
#[inline]
pub fn spacer() -> Div {
    div().flex_1()
}

/// A text node at `size` points in `color`, avoiding `SharedString::from(...)` boilerplate.
#[inline]
pub fn txt(text: impl Into<SharedString>, size: f32, color: impl Into<Hsla>) -> Div {
    div()
        .text_size(px(size))
        .text_color(color.into())
        .child(text.into())
}

/// A fixed-size square box centring an `Icon`.
#[inline]
pub fn icon_box(
    icon: impl AsRef<str>,
    icon_size: f32,
    box_size: f32,
    color: impl Into<Rgba>,
) -> Div {
    centered()
        .flex_none()
        .size(px(box_size))
        .child(Icon::new(icon).size(icon_size).color(color.into()))
}
