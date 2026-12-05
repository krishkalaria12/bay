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

pub fn record(frame: Value) {
    TRACE.with_borrow_mut(|trace| {
        if let Some(trace) = trace {
            if trace.len() == 256 {
                trace.pop_front();
            }
            trace.push_back(frame);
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
            let _ = view.update(cx, |view, cx| view.parity_dev(command, window, cx));
        });
    }
}
