//! Sheet control frames for background checks using view-local events.

use gpui::{AnyElement, canvas, div, prelude::*};
use serde_json::{Map, Value, json};
use std::cell::RefCell;

thread_local! {
    static FRAMES: RefCell<Map<String, Value>> = RefCell::default();
}

pub(super) fn clear() {
    FRAMES.with_borrow_mut(Map::clear);
}

pub(super) fn track(id: &'static str, element: impl IntoElement) -> AnyElement {
    if std::env::var_os("BAY_BACKGROUND").is_none() {
        return element.into_any_element();
    }
    let frame = canvas(
        move |bounds, _, _| {
            FRAMES.with_borrow_mut(|frames| {
                frames.insert(
                    id.into(),
                    json!([
                        f32::from(bounds.origin.x),
                        f32::from(bounds.origin.y),
                        f32::from(bounds.size.width),
                        f32::from(bounds.size.height)
                    ]),
                );
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0();
    div()
        .relative()
        .child(element)
        .child(frame)
        .into_any_element()
}

pub(super) fn frames() -> Value {
    FRAMES.with_borrow(|frames| Value::Object(frames.clone()))
}
