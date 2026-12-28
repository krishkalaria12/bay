//! The existing Swift AppUpdater, shared by General's controls and the pending-update row.

use crate::platform::services;
use bay_engine::host::AppEvent;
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

fn request(answer: impl Future<Output = Value> + 'static, cx: &mut App) {
    cx.spawn(async move |cx| {
        let value = answer.await;
        if !value.is_null() {
            cx.update(|cx| publish(value, cx));
        }
    })
    .detach();
}

#[cfg(feature = "harness")]
pub fn refresh(cx: &mut App) {
    request(services::answer("updater.state", json!({})), cx);
}

pub fn action(action: Action, parent: services::ServiceParent, cx: &mut App) {
    let manual = matches!(action, Action::Check | Action::InstallPending);
    let args = match action {
        Action::Check => {
            crate::diagnostics::hit("updates_checked");
            json!({"action": "check"})
        }
        Action::InstallPending => json!({"action": "installPending"}),
        Action::AutomaticChecks(on) => json!({"action": "automaticChecks", "on": on}),
        Action::AutomaticDownloads(on) => json!({"action": "automaticDownloads", "on": on}),
        Action::Channel(channel) => json!({"action": "channel", "channel": channel}),
    };
    if manual {
        request(parent.answer("updater.action", args), cx);
    } else {
        request(services::answer("updater.action", args), cx);
    }
}

pub fn start(shell: &Entity<Shell>, cx: &mut App) {
    let queue = shell.read(cx).queue();
    let (to, mut changes) = mpsc::unbounded();
    services::subscribe("updater", move |name, payload| {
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
    request(services::answer("updater.start", json!({})), cx);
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
            services::ask("updater.lastCheck", &json!({"date":date}))
                .as_str()
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "Not checked yet.".to_owned())
}

/// Only the background fixture harness can replace updater state or inspect action logs.
#[cfg(feature = "harness")]
pub fn dev(command: &Value, cx: &mut App) -> Value {
    if std::env::var("BAY_BACKGROUND").as_deref() != Ok("1") {
        return json!({"error":"updater fixtures require a background test instance"});
    }
    match command["do"].as_str() {
        Some("fixture") => {
            publish(
                services::ask("updater.fixture", &json!({"state":command["state"]})),
                cx,
            );
        }
        Some("action") => {
            let parent = services::ServiceParent::capture(cx, None);
            request(parent.answer("updater.action", command.clone()), cx);
        }
        _ => refresh(cx),
    }
    json!({"state":state(cx),"actions":services::ask("updater.actions", &json!({}))})
}
