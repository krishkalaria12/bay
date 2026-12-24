//! The frames of the parts a pointer maps onto (a seek bar's, the +N button's), kept as they were last laid out.

use std::cell::RefCell;
use std::collections::HashMap;

use gpui::{IntoElement, Styled};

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
