//! Display preferences and in-process inspection of GPUI's real AccessKit trees.

use std::cell::Cell;

use crate::services::{self, Event, Verb};
use futures::{StreamExt, channel::mpsc};
use gpui::App;
use serde_json::{Value, json};

thread_local! {
    static CONTRAST: Cell<bool> = const { Cell::new(false) };
    static OVERRIDE: Cell<bool> = const { Cell::new(false) };
}

pub fn increase_contrast() -> bool {
    CONTRAST.with(Cell::get)
}

fn publish(value: &Value, cx: &mut App) {
    if let Some(reduced) = value["reduceMotion"].as_bool() {
        cx.set_reduce_motion(reduced);
    }
    if let Some(contrast) = value["increaseContrast"].as_bool() {
        CONTRAST.with(|current| current.set(contrast));
    }
    if let Some(reduced) = value["reduceTransparency"].as_bool() {
        bay_widgets::ui::set_reduce_transparency(reduced);
    }
    cx.refresh_windows();
}

pub fn start(cx: &mut App) {
    let (to, mut changes) = mpsc::unbounded();
    let initial_to = to.clone();
    services::subscribe(Event::AccessibilityChanged, move |value| {
        let _ = to.unbounded_send(value);
    });
    let initial = services::ask(Verb::AccessibilityStart, &json!({}));
    if !initial.is_null() {
        publish(&initial, cx);
    } else {
        services::call(Verb::AccessibilityStart, &json!({}), move |value| {
            if !value.is_null() {
                let _ = initial_to.unbounded_send(value);
            }
        });
    }
    cx.spawn(async move |cx| {
        while let Some(value) = changes.next().await {
            if !OVERRIDE.with(Cell::get) {
                cx.update(|cx| publish(&value, cx));
            }
        }
    })
    .detach();
}

/// Only the scratch background instance can enable inspection or override display preferences.
pub fn dev(command: &Value, cx: &mut App) -> Value {
    if std::env::var("BAY_BACKGROUND").as_deref() != Ok("1") {
        return json!({"error":"accessibility inspection requires a background test instance"});
    }
    match command["do"].as_str() {
        Some("preferences") => {
            OVERRIDE.with(|overridden| overridden.set(true));
            publish(command, cx);
        }
        Some("resetPreferences") => {
            OVERRIDE.with(|overridden| overridden.set(false));
            let value = services::ask(Verb::AccessibilityStart, &json!({}));
            if !value.is_null() {
                publish(&value, cx);
            } else {
                let async_cx = cx.to_async();
                services::call(Verb::AccessibilityStart, &json!({}), move |value| {
                    if !value.is_null() && !OVERRIDE.with(Cell::get) {
                        async_cx.update(|cx| publish(&value, cx));
                    }
                });
            }
        }
        _ => {}
    }
    let mut windows = Vec::new();
    for handle in cx.windows() {
        if let Ok(value) = handle.update(cx, |_, window, _| {
            if let Some(enabled) = command["enabled"].as_bool() {
                window.set_a11y_inspection_enabled(enabled);
            }
            let tree = window
                .debug_a11y_tree_json()
                .and_then(|text| serde_json::from_str::<Value>(&text).ok());
            let audit = tree.as_ref().map(bay_widgets::a11y::audit);
            let layout = tree.as_ref().map(bay_widgets::layout_audit::audit);
            json!({"window": format!("{:?}",handle.window_id()), "active":window.is_a11y_active(), "tree":tree,"audit":audit,"layout":layout})
        }) {
            windows.push(value);
        }
    }
    json!({"reduceMotion":cx.reduce_motion(),"increaseContrast":increase_contrast(),"reduceTransparency":bay_widgets::ui::reduce_transparency(),"windows":windows})
}

/// Traverses chrome controls after a focused child has declined an unmodified Tab.
pub fn tab_navigation(event: &gpui::KeyDownEvent, window: &mut gpui::Window, cx: &mut App) {
    let modifiers = event.keystroke.modifiers;
    if event.keystroke.key == "tab"
        && !modifiers.platform
        && !modifiers.control
        && !modifiers.alt
        && !modifiers.function
    {
        if modifiers.shift {
            window.focus_prev(cx);
        } else {
            window.focus_next(cx);
        }
        cx.stop_propagation();
    }
}
