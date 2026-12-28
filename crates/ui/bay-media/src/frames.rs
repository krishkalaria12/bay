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

pub fn forget_closed(window: impl Fn(&str) -> bool, tab: impl Fn(&str) -> bool) {
    FRAMES.with_borrow_mut(|frames| {
        frames.retain(|key, _| {
            if let Some(w) = key.strip_prefix("more:") {
                return window(w);
            }
            if let Some(t) = key.strip_prefix("seek-mini:") {
                return tab(t);
            }
            key.strip_prefix("seek-side:")
                .and_then(|k| k.split_once(':'))
                .is_some_and(|(w, t)| window(w) && tab(t))
        })
    });
}
