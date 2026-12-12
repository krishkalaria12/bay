//! Rendered motion samples for explicitly enabled background fixture checks.

use std::cell::RefCell;

use gpui::{Div, Stateful, canvas, prelude::*};
use serde_json::{Value, json};

thread_local! {
    static TRACE: RefCell<Option<(f64, Vec<Value>)>> = const { RefCell::new(None) };
    static FRAMES: RefCell<serde_json::Map<String, Value>> = RefCell::default();
}

pub fn enable(on: bool) {
    if std::env::var_os("BAY_BACKGROUND").is_some() {
        TRACE.with_borrow_mut(|trace| *trace = on.then(|| (crate::clock::now(), Vec::new())));
    }
}

pub fn sample(channel: &str, value: f32) {
    TRACE.with_borrow_mut(|trace| {
        if let Some((start, frames)) = trace
            && frames.len() < 4096
        {
            frames.push(json!({"at":crate::clock::now() - *start,"channel":channel,"value":value}));
        }
    });
}

pub fn describe() -> Value {
    TRACE.with_borrow(|trace| {
        trace
            .as_ref()
            .map_or(Value::Null, |(_, frames)| json!(frames))
    })
}

pub fn track(id: impl Into<String>, element: Stateful<Div>) -> Stateful<Div> {
    if std::env::var_os("BAY_BACKGROUND").is_none() {
        return element;
    }
    let id = id.into();
    element.relative().child(
        canvas(
            move |bounds, _, _| {
                FRAMES.with_borrow_mut(|frames| {
                    frames.insert(
                        id.clone(),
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

pub fn frames() -> Value {
    FRAMES.with_borrow(|frames| Value::Object(frames.clone()))
}
