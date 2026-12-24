//! Background-only window geometry and transition probes.

use std::cell::RefCell;
use std::collections::VecDeque;

use gpui::{App, Entity};
use serde_json::{Value, json};

use crate::app::Shell;

thread_local! {
    static TRACE: RefCell<Option<VecDeque<Value>>> = const { RefCell::new(None) };
}

pub fn describe() -> Value {
    TRACE.with_borrow(|trace| json!({"frames": trace}))
}

/// Keeps the probe `frame` makes, only while a trace is on (the harness's `trace`): otherwise it isn't built.
pub fn record(frame: impl FnOnce() -> Value) {
    TRACE.with_borrow_mut(|trace| {
        if let Some(trace) = trace {
            if trace.len() == 256 {
                trace.pop_front();
            }
            trace.push_back(frame());
        }
    });
}

pub fn dev(command: &Value, shell: &Entity<Shell>, cx: &mut App) {
    if command["do"] == "trace" {
        TRACE.set(Some(VecDeque::new()));
    }
    let id = command["window"].as_str().unwrap_or("w1");
    let target = shell.read(cx).window_view(id, cx);
    if let Some((handle, view)) = target {
        let _ = handle.update(cx, |_, window, cx| {
            if command["do"] == "targetPointer"
                && std::env::var("BAY_BACKGROUND").as_deref() == Ok("1")
            {
                let position = gpui::point(
                    gpui::px(command["x"].as_f64().unwrap_or(0.) as f32),
                    gpui::px(command["y"].as_f64().unwrap_or(0.) as f32),
                );
                let modifiers = gpui::Modifiers::default();
                if command["event"] == "wheel" {
                    let gesture_phase = match command["phase"].as_str() {
                        Some("began") => gpui::ScrollPhase::Began,
                        Some("changed") => gpui::ScrollPhase::Changed,
                        Some("ended") => gpui::ScrollPhase::Ended,
                        Some("cancelled") => gpui::ScrollPhase::Cancelled,
                        _ => gpui::ScrollPhase::None,
                    };
                    let dx = command["dx"].as_f64().unwrap_or(0.) as f32;
                    let dy = command["dy"].as_f64().unwrap_or(0.) as f32;
                    let delta = if command["lines"].as_bool().unwrap_or(false) {
                        gpui::ScrollDelta::Lines(gpui::point(dx, dy))
                    } else {
                        gpui::ScrollDelta::Pixels(gpui::point(gpui::px(dx), gpui::px(dy)))
                    };
                    for _ in 0..command["repeat"].as_u64().unwrap_or(1).clamp(1, 8) {
                        window.dispatch_event(
                            gpui::PlatformInput::Scroll(gpui::ScrollEvent {
                                position,
                                modifiers,
                                delta,
                                gesture_phase,
                                ..Default::default()
                            }),
                            cx,
                        );
                    }
                    return;
                }
                let event = if command["event"] == "up" {
                    gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                        position,
                        modifiers,
                        button: gpui::MouseButton::Left,
                        click_count: 1,
                    })
                } else {
                    gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                        position,
                        modifiers,
                        pressed_button: Some(gpui::MouseButton::Left),
                    })
                };
                window.dispatch_event(event, cx);
                return;
            }
            let _ = view.update(cx, |view, cx| view.parity_dev(command, window, cx));
        });
    }
}
