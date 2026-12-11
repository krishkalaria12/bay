//! Sheet control frames for background checks using view-local events.

use gpui::{Div, Stateful, canvas, prelude::*};
use serde_json::{Map, Value, json};
use std::cell::RefCell;

thread_local! {
    static FRAMES: RefCell<Map<String, Value>> = RefCell::default();
}

pub(super) fn clear() {
    FRAMES.with_borrow_mut(Map::clear);
}

pub(super) fn track(id: &'static str, element: Stateful<Div>) -> Stateful<Div> {
    if std::env::var_os("BAY_BACKGROUND").is_none() {
        return element;
    }
    element.relative().child(
        canvas(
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
        .inset_0(),
    )
}

pub(super) fn frames() -> Value {
    FRAMES.with_borrow(|frames| Value::Object(frames.clone()))
}
