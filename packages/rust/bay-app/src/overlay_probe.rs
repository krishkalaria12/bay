//! State and frame-clock evidence for background-only overlay replays.

use std::time::Duration;

use gpui::{App, Entity, Global};
use serde_json::{Value, json};

use crate::app::Shell;

#[derive(Default)]
struct Evidence {
    snapshot: Value,
    trace: Vec<Value>,
    generation: u64,
}
impl Global for Evidence {}

fn snapshot(shell: &Entity<Shell>, id: &str, cx: &mut App) -> Value {
    let view = shell
        .read(cx)
        .window_view(id, cx)
        .and_then(|(_, view)| view.upgrade());
    json!({
        "at": crate::motion::now(), "reducedMotion": cx.reduce_motion(),
        "window": view.map(|view| view.read(cx).dev_overlay_state(cx)),
        "peek": crate::peek::describe(cx), "toast": crate::toast::describe(cx),
        "newMenu": crate::sidebar::new_menu::dev(shell, &json!({"window": id}), cx),
    })
}

/// `snapshot` samples after the shell's lease ends; `trace` records 400 ms at 16 ms intervals.
/// `reduceMotion` changes this test process alone. Read with a later request without `do`.
pub fn dev(shell: &Entity<Shell>, command: &Value, cx: &mut App) -> Value {
    if std::env::var_os("BAY_BACKGROUND").is_none() {
        return json!({"error":"background replay only"});
    }
    let id = command["window"].as_str().unwrap_or("w1").to_owned();
    match command["do"].as_str() {
        Some("reduceMotion") => cx.set_reduce_motion(command["value"] == true),
        Some("snapshot") => {
            let shell = shell.clone();
            cx.defer(move |cx| {
                let value = snapshot(&shell, &id, cx);
                cx.default_global::<Evidence>().snapshot = value;
            });
        }
        Some("trace") | Some("newMenuTrace") => {
            let menu_trace = command["do"] == "newMenuTrace";
            let close_at = command["closeAt"].as_u64();
            let shell = shell.clone();
            let state = cx.default_global::<Evidence>();
            state.generation += 1;
            state.trace.clear();
            let generation = state.generation;
            cx.spawn(async move |cx| {
                for frame in 0..=25 {
                    let keep = cx.update(|cx| {
                        if cx.default_global::<Evidence>().generation != generation {
                            return false;
                        }
                        if menu_trace && (frame == 0 || close_at == Some(frame)) {
                            crate::sidebar::new_menu::toggle(&shell, &id, cx);
                        }
                        let value = snapshot(&shell, &id, cx);
                        cx.default_global::<Evidence>().trace.push(value);
                        true
                    });
                    if !keep {
                        break;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(16))
                        .await;
                }
            })
            .detach();
        }
        _ => {}
    }
    let state = cx.default_global::<Evidence>();
    json!({"snapshot":state.snapshot,"trace":state.trace})
}
