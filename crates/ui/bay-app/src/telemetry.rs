//! The diagnostics client (telemetry/client.ts): local consent and a bounded queue, sent by the native transport.
//! Tests stay local; opt-out cancels requests and removes both the identity and queued records immediately.

use std::cell::RefCell;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::platform::services;
use bay_runtime::telemetry::{Client, Event, QUEUE_DOC, STATE_DOC};
pub use bay_runtime::telemetry::{SHARING_SUMMARY, SHARING_TITLE};
use gpui::App;
use serde_json::{Value, json};

struct Telemetry {
    client: Client,
    resource: Value,
    launched_at: f64,
    counts_at: f64,
    last_pane: Option<String>,
    request: Option<(u64, crate::platform::net::RequestToken)>,
    error: Option<String>,
}

thread_local! {
    static CLIENT: RefCell<Option<Telemetry>> = const { RefCell::new(None) };
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0., |d| d.as_millis() as f64)
}

fn dir() -> Option<bay_state::DataDir> {
    crate::app::data_dir()
}

fn identity() -> String {
    services::ask("telemetry.id", &json!({}))
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

fn isolated() -> bool {
    !crate::app::DATA_DIR_CHOSEN.load(std::sync::atomic::Ordering::Relaxed)
        || std::env::var("BAY_BACKGROUND").as_deref() == Ok("1")
}

fn persist() {
    let docs = CLIENT.with_borrow(|c| {
        c.as_ref()
            .map(|c| (c.client.documents(), c.client.saved.sharing))
    });
    let Some(((state, queue), sharing)) = docs else {
        return;
    };
    let Some(dir) = dir() else { return };
    // Consent is written first: an interrupted opt-out must never replay the old queue next launch.
    if let Err(error) = bay_runtime::telemetry::write_consent(&dir, &state, sharing) {
        CLIENT.with_borrow_mut(|client| {
            if let Some(client) = client.as_mut() {
                client.client.set_sharing(false, String::new(), now());
                client.error = Some("The sharing choice couldn't be saved. Sharing has stopped for this session. Check the data folder and available disk space before restarting Bay.".to_owned());
            }
        });
        cancel_request();
        let off = CLIENT.with_borrow(|client| client.as_ref().map(|c| c.client.documents()));
        if let Some((off, empty)) = off {
            let _ = bay_runtime::telemetry::write_consent(&dir, &off, false);
            let _ = dir.write(QUEUE_DOC, &empty);
        }
        eprintln!("bay: telemetry consent couldn't be saved: {error}");
        return;
    }
    CLIENT.with_borrow_mut(|client| {
        if let Some(client) = client.as_mut() {
            client.error = None;
        }
    });
    if let Err(error) = dir.write(QUEUE_DOC, &queue) {
        eprintln!("bay: telemetry queue couldn't be saved: {error}");
    }
}

pub fn error() -> Option<String> {
    CLIENT.with_borrow(|client| client.as_ref().and_then(|c| c.error.clone()))
}

pub fn start() {
    if CLIENT.with_borrow(Option::is_some) {
        return;
    }
    let dir = dir();
    let state = dir.as_ref().and_then(|d| d.read(STATE_DOC).ok().flatten());
    let queue = dir.as_ref().and_then(|d| d.read(QUEUE_DOC).ok().flatten());
    let mut client = Client::read(state.as_deref(), queue.as_deref());
    let previous = if client.saved.session_open {
        "unclean"
    } else if client.saved.last_version.is_some() {
        "clean"
    } else {
        "first"
    };
    let mut resource = services::ask("telemetry.info", &json!({}));
    if let Some(resource) = resource.as_object_mut() {
        resource.insert(
            "$environment".into(),
            json!(if isolated() {
                "test"
            } else if cfg!(debug_assertions) {
                "dev"
            } else {
                "production"
            }),
        );
    }
    let now = now();
    if client.saved.sharing {
        client.capture(Event::Launched { previous }, identity(), now);
    }
    client.saved.session_open = client.saved.sharing;
    client.saved.last_version = resource
        .get("$app_version")
        .and_then(Value::as_str)
        .map(str::to_owned);
    // An unchanged opt-out has no launch event or open session to persist.
    // Still rewrite stale identity/queue data or a changed app version.
    let needs_write = client.saved.sharing || {
        let (saved, empty) = client.documents();
        state.as_ref() != Some(&saved) || queue.as_ref() != Some(&empty)
    };
    CLIENT.set(Some(Telemetry {
        client,
        resource,
        launched_at: now,
        counts_at: now,
        last_pane: None,
        request: None,
        error: None,
    }));
    if needs_write {
        persist();
    }
}

pub fn sharing() -> bool {
    CLIENT.with_borrow(|client| client.as_ref().is_some_and(|c| c.client.saved.sharing))
}

pub fn ask_done() -> bool {
    CLIENT.with_borrow(|client| {
        client.as_ref().is_some_and(|c| {
            c.client.saved.ask_done_at.is_some() || c.client.saved.decided_at.is_some()
        })
    })
}

pub fn set_sharing(on: bool, cx: &mut App) {
    start();
    let id = if on { identity() } else { String::new() };
    CLIENT.with_borrow_mut(|client| {
        if let Some(client) = client.as_mut() {
            client.client.set_sharing(on, id, now());
        }
    });
    cancel_request();
    persist();
    cx.refresh_windows();
}

pub fn dismiss_ask(cx: &mut App) {
    start();
    CLIENT.with_borrow_mut(|client| {
        if let Some(client) = client.as_mut() {
            client.client.saved.ask_done_at.get_or_insert_with(now);
        }
    });
    persist();
    cx.refresh_windows();
}

pub fn settings(section: &str) {
    let changed = CLIENT.with_borrow_mut(|client| {
        client.as_mut().is_some_and(|c| {
            if c.last_pane.as_deref() == Some(section) {
                return false;
            }
            c.last_pane = Some(section.to_owned());
            true
        })
    });
    if changed {
        capture(Event::Settings { section });
    }
}

fn capture(event: Event<'_>) {
    if !sharing() {
        return;
    }
    let id = identity();
    CLIENT.with_borrow_mut(|client| {
        if let Some(client) = client.as_mut() {
            client.client.capture(event, id, now());
        }
    });
    persist();
}

pub fn tick(b: &bay_state::Browser) {
    if !sharing() {
        return;
    }
    let now = now();
    let counts = CLIENT.with_borrow_mut(|client| {
        client.as_mut().is_some_and(|client| {
            if now < client.counts_at {
                return false;
            }
            client.counts_at = now + 60. * 60_000.;
            true
        })
    });
    if counts {
        capture(Event::Counts {
            tabs: b.tabs.len(),
            windows: b.windows.len(),
            spaces: b.spaces.len(),
        });
    }
    let override_url = std::env::var("BAY_TELEMETRY_URL").ok();
    let Some(url) = bay_runtime::telemetry::collector(
        cfg!(debug_assertions),
        isolated(),
        std::env::var("BAY_TELEMETRY").as_deref() == Ok("1"),
        override_url.as_deref(),
    ) else {
        return;
    };
    let delivery = CLIENT.with_borrow_mut(|client| {
        let client = client.as_mut()?;
        client.client.prepare(now, &client.resource)
    });
    let Some(delivery) = delivery else { return };
    let args = json!({"url": url, "method": "POST", "headers": [["Content-Type", "application/json"]], "body": delivery.body.to_string(), "redirects": false, "maxResponseBytes": 65_536});
    let generation = delivery.generation;
    let token = crate::platform::net::request_cancellable(&args.to_string(), move |answer| {
        let answer = answer
            .and_then(|answer| serde_json::from_str::<Value>(&answer).ok())
            .unwrap_or_default();
        let status = answer
            .get("status")
            .and_then(Value::as_u64)
            .and_then(|s| u16::try_from(s).ok())
            .unwrap_or(0);
        CLIENT.with_borrow_mut(|client| {
            if let Some(client) = client.as_mut() {
                if client
                    .request
                    .is_some_and(|(generation, _)| generation == delivery.generation)
                {
                    client.request = None;
                }
                client.client.completed(&delivery, status, self::now());
            }
        });
        persist();
    });
    CLIENT.with_borrow_mut(|client| {
        if let Some(client) = client.as_mut() {
            client.request = Some((generation, token));
        }
    });
}

pub fn prepare_quit() {
    let minutes = CLIENT.with_borrow(|client| {
        client.as_ref().map_or(0, |c| {
            ((now() - c.launched_at) / 60_000.).max(0.).round() as u64
        })
    });
    capture(Event::Ended { minutes });
    CLIENT.with_borrow_mut(|client| {
        if let Some(client) = client.as_mut() {
            client.client.saved.session_open = false;
        }
    });
    cancel_request();
    persist();
}

pub fn describe() -> Value {
    json!({"sharing": sharing(), "askDone": ask_done(), "title": SHARING_TITLE, "summary": SHARING_SUMMARY, "error": error()})
}

pub fn resume_after_quit() {
    CLIENT.with_borrow_mut(|client| {
        if let Some(client) = client.as_mut() {
            client.client.saved.session_open = client.client.saved.sharing;
        }
    });
    persist();
}

/// The scratch harness can exercise consent without reaching a real collector.
pub fn dev(request: &Value, cx: &mut App) {
    match request.get("do").and_then(Value::as_str) {
        Some("share") => set_sharing(
            request.get("on").and_then(Value::as_bool).unwrap_or(false),
            cx,
        ),
        Some("dismiss") => dismiss_ask(cx),
        _ => {}
    }
}

fn cancel_request() {
    let token =
        CLIENT.with_borrow_mut(|client| client.as_mut().and_then(|client| client.request.take()));
    if let Some((_, token)) = token {
        crate::platform::net::cancel_request(token);
    }
}
