//! Opt-in timing for the GPUI/React Native comparison in scripts/gpui/bench.mjs.

use std::collections::{HashMap, HashSet};
use std::fs::OpenOptions;
use std::io::Write;
use std::sync::OnceLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use gpui::{App, AppContext, Entity, Global, Window};
use serde_json::{Value, json};

use crate::app::Shell;

struct Pending {
    token: String,
    start: Instant,
    operation_ms: f64,
    expected_text: Option<String>,
    view: gpui::WeakEntity<crate::window::BrowserWindow>,
}

#[derive(Default)]
struct Evidence {
    windows: HashSet<String>,
    pending: HashMap<String, Pending>,
    results: HashMap<String, Value>,
    draws: Vec<f64>,
}
impl Global for Evidence {}

fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var_os("BAY_BENCH").is_some() && std::env::var_os("BAY_DATA_DIR").is_some()
    })
}

fn record(value: &Value) {
    let Some(data) = std::env::var_os("BAY_DATA_DIR") else {
        return;
    };
    if let Ok(mut file) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(std::path::PathBuf::from(data).join("bench-gpui.jsonl"))
    {
        let _ = writeln!(file, "{value}");
    }
}

/// Install once per browser window, before its first draw is submitted.
pub fn rendered(id: &str, window: &Window, cx: &mut App) {
    if !enabled()
        || !cx
            .default_global::<Evidence>()
            .windows
            .insert(id.to_owned())
    {
        return;
    }
    let id = id.to_owned();
    let mut first = true;
    window
        .on_frame_presented(move |timing, _, cx| {
            let draw_ms = timing.draw_end.duration_since(timing.draw_start).as_secs_f64() * 1000.;
            let state = cx.default_global::<Evidence>();
            if state.draws.len() < 20_000 {
                state.draws.push(draw_ms);
            }
            if first {
                first = false;
                record(&json!({
                    "kind":"firstSubmitted", "window":id,
                    "at":SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64() * 1000.,
                    "drawMs":draw_ms,
                }));
            }
            if let Some(pending) = state.pending.remove(&id) {
                let typed = pending.view.upgrade().map(|view| {
                    view.read(cx).dev_overlay_state(cx)["palette"]["typed"].clone()
                });
                if let Some(expected) = &pending.expected_text
                    && typed.as_ref().and_then(Value::as_str) != Some(expected.as_str())
                {
                    record(&json!({"token":pending.token,"error":"address bar text did not match", "expected":expected,"typed":typed}));
                    return;
                }
                let value = json!({
                    "token":pending.token, "kind":"operation", "window":id,
                    "operationMs":pending.operation_ms,
                    "submittedMs":timing.submitted_at.saturating_duration_since(pending.start).as_secs_f64() * 1000.,
                    "drawMs":draw_ms,
                    "typed":typed,
                });
                record(&value);
                cx.default_global::<Evidence>().results.insert(pending.token, value);
            }
        })
        .detach();
}

/// Commands run after the harness releases its store borrow; file-poll latency is excluded.
pub fn dev(shell: &Entity<Shell>, command: &Value, cx: &mut App) -> Value {
    if !enabled() {
        return json!({"error":"requires BAY_BENCH and BAY_DATA_DIR"});
    }
    if command["do"] == "read" {
        let state = cx.default_global::<Evidence>();
        return json!({"results":state.results,"drawMs":state.draws});
    }
    let command = command.clone();
    let token = command["token"].as_str().unwrap_or_default().to_owned();
    if token.is_empty() {
        return json!({"error":"token is required"});
    }
    // Keys typed on a timer, each timed as `type` is (`<token>-<n>`), without a harness request (and its store change)
    // per key.
    if command["do"] == "typeEvery" {
        let keys: Vec<String> = command["keys"]
            .as_array()
            .map(|keys| {
                keys.iter()
                    .filter_map(|k| k.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let every = std::time::Duration::from_millis(command["everyMs"].as_u64().unwrap_or(100));
        let window = command["window"].clone();
        let shell = shell.clone();
        cx.spawn(async move |cx| {
            for (i, key) in keys.into_iter().enumerate() {
                cx.background_executor().timer(every).await;
                let step =
                    json!({"do":"type","key":key,"token":format!("{token}-{i}"),"window":window});
                cx.update(|cx| dev(&shell, &step, cx));
            }
        })
        .detach();
        return json!({"queued":true});
    }
    let shell = shell.clone();
    cx.defer(move |cx| {
        let window_id = command["window"].as_str().unwrap_or("w1").to_owned();
        let target = shell.read(cx).window_view(&window_id, cx);
        let Some((handle, view)) = target else {
            record(&json!({"token":token,"error":"no browser window"}));
            return;
        };
        let start = Instant::now();
        match command["do"].as_str() {
            Some("switch") => {
                let Some(tab) = command["tab"].as_str() else {
                    record(&json!({"token":token,"error":"tab is required"}));
                    return;
                };
                crate::app::update_store(&shell, cx, |store| store.activate(tab, Some(&window_id)));
            }
            Some("type") => {
                let key = command["key"].as_str().unwrap_or("a");
                let Ok(key) = gpui::Keystroke::parse_with_os(key, gpui::OperatingSystem::Mac)
                else {
                    record(&json!({"token":token,"error":"invalid key"}));
                    return;
                };
                let _ = cx.update_window(handle, |_, window, cx| {
                    window.dispatch_keystroke(key, cx);
                });
            }
            _ => {
                record(&json!({"token":token,"error":"unknown bench operation"}));
                return;
            }
        }
        let operation_ms = start.elapsed().as_secs_f64() * 1000.;
        cx.default_global::<Evidence>().pending.insert(
            window_id,
            Pending {
                token,
                start,
                operation_ms,
                expected_text: command["expectedText"].as_str().map(str::to_owned),
                view,
            },
        );
        let _ = cx.update_window(handle, |_, window, _| window.refresh());
    });
    json!({"queued":true})
}
