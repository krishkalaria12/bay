//! Display preferences and in-process inspection of GPUI's real AccessKit trees.

use std::cell::Cell;

use crate::platform::services;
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
    cx.refresh_windows();
}

pub fn start(cx: &mut App) {
    let (to, mut changes) = mpsc::unbounded();
    let initial_to = to.clone();
    services::subscribe("accessibility", move |_, value| {
        let _ = to.unbounded_send(value);
    });
    let initial = services::ask("accessibility.start", &json!({}));
    if !initial.is_null() {
        publish(&initial, cx);
    } else {
        services::call("accessibility.start", &json!({}), move |value| {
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
            let value = services::ask("accessibility.start", &json!({}));
            if !value.is_null() {
                publish(&value, cx);
            } else {
                let async_cx = cx.to_async();
                services::call("accessibility.start", &json!({}), move |value| {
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
            json!({"window": format!("{:?}",handle.window_id()), "active":window.is_a11y_active(), "tree":tree,"audit":audit})
        }) {
            windows.push(value);
        }
    }
    json!({"reduceMotion":cx.reduce_motion(),"increaseContrast":increase_contrast(),"windows":windows})
}

/// A visible keyboard focus outline for page controls outside native Settings forms.
pub fn focus_ring(
    dark: bool,
) -> impl Fn(gpui::Bounds<gpui::Pixels>, &mut gpui::Window, &mut App) + 'static {
    move |bounds, window, _| {
        let mut ring = gpui::outline(
            bounds.dilate(gpui::px(3.)),
            gpui::rgba(if dark { 0x8ab4ffff } else { 0x005fccff }),
            gpui::BorderStyle::Solid,
        );
        ring.border_widths = gpui::px(2.).into();
        ring.corner_radii = gpui::px(5.).into();
        window.paint_quad(ring);
    }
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
