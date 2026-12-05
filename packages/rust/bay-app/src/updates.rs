//! The existing Swift AppUpdater, shared by General's controls and the pending-update row.

use bay_engine::macos::{AppEvent, swift};
pub use bay_runtime::updates::{Action, State};
use futures::{StreamExt, channel::mpsc};
use gpui::{App, Entity, Global};
use serde_json::{Value, json};

use crate::app::{Inbound, Shell};

#[derive(Default)]
struct Updates(State);
impl Global for Updates {}

pub fn state(cx: &App) -> State {
    cx.try_global::<Updates>()
        .map(|s| s.0.clone())
        .unwrap_or_default()
}

fn publish(value: Value, cx: &mut App) {
    let next = serde_json::from_value(value).unwrap_or_default();
    if state(cx) != next {
        cx.set_global(Updates(next));
        cx.refresh_windows();
    }
}

pub fn refresh(cx: &mut App) {
    publish(swift::ask("updater.state", &json!({})), cx);
}

pub fn action(action: Action, cx: &mut App) {
    let args = match action {
        Action::Check => json!({"action": "check"}),
        Action::InstallPending => json!({"action": "installPending"}),
        Action::AutomaticChecks(on) => json!({"action": "automaticChecks", "on": on}),
        Action::AutomaticDownloads(on) => json!({"action": "automaticDownloads", "on": on}),
        Action::Channel(channel) => json!({"action": "channel", "channel": channel}),
    };
    publish(swift::ask("updater.action", &args), cx);
}

pub fn start(shell: &Entity<Shell>, cx: &mut App) {
    let queue = shell.read(cx).queue();
    let (to, mut changes) = mpsc::unbounded();
    swift::subscribe("updater", move |name, payload| {
        if name == "updater.openUrls" {
            let urls = payload["urls"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect();
            let _ = queue.unbounded_send(Inbound::App(AppEvent::OpenUrls {
                urls,
                source_app: None,
            }));
        } else if name == "updater.changed" {
            let _ = to.unbounded_send(payload);
        }
    });
    publish(swift::ask("updater.start", &json!({})), cx);
    cx.spawn(async move |cx| {
        while let Some(value) = changes.next().await {
            cx.update(|cx| publish(value, cx));
        }
    })
    .detach();
}

pub fn last_check_text(last_check: Option<f64>) -> String {
    last_check
        .and_then(|date| {
            swift::ask("updater.lastCheck", &json!({"date":date}))
                .as_str()
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "Not checked yet.".to_owned())
}

/// Only the background fixture harness can replace updater state or inspect action logs.
pub fn dev(command: &Value, cx: &mut App) -> Value {
    if std::env::var("BAY_BACKGROUND").as_deref() != Ok("1") {
        return json!({"error":"updater fixtures require a background test instance"});
    }
    match command["do"].as_str() {
        Some("fixture") => {
            publish(
                swift::ask("updater.fixture", &json!({"state":command["state"]})),
                cx,
            );
        }
        Some("action") => {
            publish(swift::ask("updater.action", command), cx);
        }
        _ => refresh(cx),
    }
    json!({"state":state(cx),"actions":swift::ask("updater.actions", &json!({}))})
}
