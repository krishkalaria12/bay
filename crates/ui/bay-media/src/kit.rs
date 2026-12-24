//! Media's small parts: the players' symbol button, and the frames of the parts a pointer maps onto (a seek bar's, the
//! +N button's), kept as they were last laid out.

use std::cell::RefCell;
use std::collections::HashMap;

use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{
    Div, InteractiveElement, IntoElement, ParentElement, SharedString, Stateful,
    StatefulInteractiveElement, Styled, div, px,
};

thread_local! {
    /// Frames in window points (x, y, width, height), by part key.
    static FRAMES: RefCell<HashMap<String, (f32, f32, f32, f32)>> = RefCell::new(HashMap::new());
}

/// The frame a part had when it was last laid out.
pub fn frame(key: &str) -> Option<(f32, f32, f32, f32)> {
    FRAMES.with_borrow(|f| f.get(key).copied())
}

/// An element that keeps its parent's frame under `key` (absolute over it, taking no clicks).
pub fn keep_frame(key: String) -> impl IntoElement {
    gpui::canvas(
        move |bounds, _, _| {
            let f = (
                f32::from(bounds.origin.x),
                f32::from(bounds.origin.y),
                f32::from(bounds.size.width),
                f32::from(bounds.size.height),
            );
            FRAMES.with_borrow_mut(|frames| frames.insert(key, f));
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

/// A symbol button: the toolbar's hover and press behind it.
pub fn icon_button(
    id: impl Into<SharedString>,
    symbol: &str,
    size: f32,
    side: f32,
    radius: f32,
    tooltip: &str,
    theme: &Theme,
) -> Stateful<Div> {
    div()
        .id(gpui::ElementId::Name(id.into()))
        .size(px(side))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(radius))
        .hover(|b| b.bg(color(&theme.toolbar_hover)))
        .active(|b| b.bg(color(&theme.toolbar_pressed)))
        .role(gpui::Role::Button)
        .aria_label(SharedString::from(tooltip.to_owned()))
        .tooltip(bay_widgets::tooltip(tooltip.to_owned()))
        .child(Icon::new(symbol).size(size).color(color(&theme.icon)))
}
