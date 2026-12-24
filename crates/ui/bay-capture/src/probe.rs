//! Layout frames for background capture checks, without system input.

use gpui::{AnyElement, Bounds, Pixels, canvas, div, prelude::*};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

pub(super) struct Controls {
    enabled: bool,
    frames: Rc<RefCell<BTreeMap<String, Bounds<Pixels>>>>,
}

impl Default for Controls {
    fn default() -> Self {
        Self {
            enabled: std::env::var_os("BAY_BACKGROUND").is_some(),
            frames: Rc::default(),
        }
    }
}

impl Controls {
    /// Notes where `element` is drawn, as `name`.
    pub fn track(&self, name: impl Into<String>, element: impl IntoElement) -> AnyElement {
        if !self.enabled {
            return element.into_any_element();
        }
        let (frames, name) = (self.frames.clone(), name.into());
        div()
            .relative()
            .flex_none()
            .child(element)
            .child(
                canvas(
                    move |bounds, _, _| {
                        frames.borrow_mut().insert(name.clone(), bounds);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .into_any_element()
    }

    pub fn describe(&self) -> Value {
        self.frames
            .borrow()
            .iter()
            .map(|(id, b)| {
                (
                    id.clone(),
                    json!([
                        f32::from(b.origin.x),
                        f32::from(b.origin.y),
                        f32::from(b.size.width),
                        f32::from(b.size.height)
                    ]),
                )
            })
            .collect::<serde_json::Map<_, _>>()
            .into()
    }
}
