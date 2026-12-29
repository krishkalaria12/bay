//! Main-thread GPUI integration for the native `BayControl.sock` server.
//!
//! Runs the blocking stdlib socket server in `bay-runtime::control::ControlServer` and dispatches
//! every inbound request cleanly on GPUI's main thread without re-entrancy or Tokio dependencies.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bay_runtime::control::{
    ALL_EVENT_NAMES, CallerInfo, CallerKind, ControlError, ControlEvent, ControlPillState,
    ControlReply, ControlServer, Driving, EventBus, InboundRequest, LifecycleEvent, PillDisplay,
    StoreEventTracker, check_client_protocol, control_channel, control_socket_path, hello_payload,
    method_catalog_filtered_json, method_mutates, reply_err, reply_ok, sanitize_caller,
    shows_control_pill,
};
use gpui::{App, Task};
use serde_json::{Value, json};

use super::pill::PillView;
use super::{control_on, state, turn_control_off, with};

/// Live native control socket, caller map, and Control Pill state.
#[derive(Default)]
pub(super) struct SocketRuntime {
    data_dir: Option<PathBuf>,
    pub(super) server: Option<ControlServer>,
    callers: HashMap<u64, CallerInfo>,
    #[cfg(target_os = "macos")]
    pub(super) approvals: bay_runtime::control::approval::Approvals,
    pub(super) pill: ControlPillState,
    pub(super) pill_view: PillView,
    linger_scheduled: bool,
    pub(super) driving: Driving,
    /// Draws again when the next driven tab's marks start to fade.
    fade_wakeup: Option<Task<()>>,
    events: EventBus,
    tracker: StoreEventTracker,
}

impl SocketRuntime {
    pub(super) fn new(data_dir: Option<PathBuf>) -> Self {
        Self {
            data_dir,
            ..Self::default()
        }
    }

    pub(super) fn running(&self) -> bool {
        self.server.is_some()
    }

    #[cfg(feature = "harness")]
    pub(super) fn socket_path(&self) -> Option<PathBuf> {
        self.server.as_ref().map(|s| s.path().to_path_buf())
    }

    pub(super) fn pill_display(&mut self) -> Option<PillDisplay> {
        self.pill.display(now_secs())
    }

    pub(super) fn note_devtools_connections(&mut self, connections: u64) -> Option<f64> {
        let now = now_secs();
        self.pill.note_devtools_connections(connections, now);
        self.pill.linger_remaining(now)
    }

    /// Takes the tracker out to compare the store with it; `None` while nobody subscribes.
    pub(super) fn take_tracker(&mut self) -> Option<StoreEventTracker> {
        (!self.events.is_empty()).then(|| std::mem::take(&mut self.tracker))
    }

    pub(super) fn set_tracker(&mut self, tracker: StoreEventTracker) {
        self.tracker = tracker;
    }

    pub(super) fn publish_event(&mut self, event: &LifecycleEvent) {
        if self.events.is_empty() {
            return;
        }
        let Some(server) = self.server.as_ref() else {
            return;
        };
        for (conn_id, frame) in self.events.deliveries(event) {
            if !server.push_frame(conn_id, frame) {
                self.events.unsubscribe(conn_id);
            }
        }
    }

    pub(super) fn stop_all(&mut self) {
        if let Some(mut server) = self.server.take() {
            server.stop();
        }
        self.callers.clear();
        #[cfg(target_os = "macos")]
        {
            self.approvals = Default::default();
        }
        self.events.clear();
        self.pill.stop();
        self.driving.clear();
        self.fade_wakeup = None;
        self.linger_scheduled = false;
    }
}

pub(super) fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Synchronizes the native control socket server with the `cliControl` setting.
pub(super) fn sync(on: bool, cx: &mut App) {
    if !on {
        with(cx, |s| s.socket.stop_all());
        return;
    }
    let already_running = state(cx).is_some_and(|s| s.socket.running());
    if already_running {
        return;
    }
    let Some(data_dir) = state(cx).and_then(|s| s.socket.data_dir.clone()) else {
        return;
    };
    let path = control_socket_path(&data_dir);
    let (tx, rx) = control_channel();
    match ControlServer::start(path, tx) {
        Ok(server) => {
            with(cx, |s| s.socket.server = Some(server));
            cx.spawn(async move |cx| {
                while let Ok(event) = rx.recv().await {
                    cx.update(|cx| handle_event(event, cx));
                }
            })
            .detach();
        }
        Err(error) => {
            eprintln!("bay: couldn't start native control socket: {error}");
        }
    }
}

/// Immediately disables terminal control, tears down the native socket, and hides the Control Pill.
pub(super) fn stop_from_pill(public: bool, cx: &mut App) {
    let Some(shell) = state(cx).map(|s| s.shell.clone()) else {
        return;
    };
    if public {
        record_pill_action("stop", cx);
        crate::telemetry::record("control_stop_scope", json!({"outcome":"all"}));
    }
    with(cx, |s| s.socket.stop_all());
    turn_control_off(&shell, cx);
    #[cfg(target_os = "macos")]
    super::follow_engine(false, cx);
    cx.refresh_windows();
}

/// A stale button must never fall back to another connection or the global switch.
pub(super) fn disconnect_from_pill(id: u64, public: bool, cx: &mut App) {
    let disconnected = with(cx, |s| {
        s.socket.pill.sessions().contains_key(&id)
            && s.socket
                .server
                .as_ref()
                .is_some_and(|server| server.disconnect(id))
    }) == Some(true);
    if public {
        let outcome = if disconnected { "one" } else { "unavailable" };
        crate::telemetry::record("control_stop_scope", json!({"outcome":outcome}));
    }
    // Remove subscriptions and the row synchronously. The worker's later notification is harmless.
    handle_event(ControlEvent::Disconnected(id), cx);
}

/// Hides the Control Pill, until control is turned off and on again, without disabling control.
pub(super) fn dismiss_pill(public: bool, cx: &mut App) {
    if public {
        record_pill_action("dismiss", cx);
    }
    with(cx, |s| s.socket.pill.dismiss());
    cx.refresh_windows();
}

/// Mirrors DevTools connection counts into the Control Pill and schedules linger expiry if needed.
pub(super) fn note_devtools_connections(connections: u64, cx: &mut App) {
    let linger = with(cx, |s| s.socket.note_devtools_connections(connections)).flatten();
    if let Some(secs) = linger {
        schedule_linger_wakeup(secs, cx);
    }
}

/// The engine's report of the tab a DevTools connection works in, or of who runs it.
pub(super) fn note_driving(report: &Value, cx: &mut App) {
    let caller = match report.get("agent").and_then(Value::as_str) {
        Some(agent) => state(cx).and_then(|s| {
            let agent = s.agents.agents.iter().find(|known| known.id == agent)?;
            sanitize_caller(&json!({ "name": agent.name }))
        }),
        None => report.get("caller").and_then(read_caller),
    };
    let linger = with(cx, |s| {
        let now = now_secs();
        s.socket.driving.report(report, now);
        if let Some(caller) = caller {
            s.socket.pill.note_devtools_caller(caller, now);
        }
        s.socket.pill.linger_remaining(now)
    })
    .flatten();
    if let Some(secs) = linger {
        schedule_linger_wakeup(secs, cx);
    }
    schedule_fade_wakeup(cx);
    cx.refresh_windows();
}

fn schedule_fade_wakeup(cx: &mut App) {
    let wait = state(cx).and_then(|s| s.socket.driving.next_fade(now_secs()));
    let task = wait.map(|secs| {
        cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(Duration::from_secs_f64(secs))
                .await;
            cx.update(|cx| {
                schedule_fade_wakeup(cx);
                cx.refresh_windows();
            });
        })
    });
    with(cx, |s| s.socket.fade_wakeup = task);
}

/// Who a connection says it is. Bay running its own command isn't somebody else controlling it.
fn read_caller(caller: &Value) -> Option<CallerInfo> {
    let caller = sanitize_caller(caller)?;
    let own = std::env::current_exe().ok();
    let is_bay = matches!((&caller.app, &own), (Some(app), Some(own)) if own.starts_with(app));
    (!is_bay).then_some(caller)
}

fn schedule_linger_wakeup(secs: f64, cx: &mut App) {
    let should_schedule = with(cx, |s| {
        if s.socket.linger_scheduled {
            false
        } else {
            s.socket.linger_scheduled = true;
            true
        }
    })
    .unwrap_or(false);
    if !should_schedule {
        return;
    }
    let wait = Duration::from_secs_f64(secs.clamp(0.05, 5.0) + 0.05);
    cx.spawn(async move |cx| {
        cx.background_executor().timer(wait).await;
        cx.update(|cx| {
            let next = with(cx, |s| {
                s.socket.linger_scheduled = false;
                let now = now_secs();
                let _ = s.socket.pill.display(now);
                s.socket.pill.linger_remaining(now)
            })
            .flatten();
            if let Some(left) = next {
                schedule_linger_wakeup(left, cx);
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

fn handle_event(event: ControlEvent, cx: &mut App) {
    match event {
        ControlEvent::Disconnected(conn_id) => {
            let linger = with(cx, |s| {
                #[cfg(target_os = "macos")]
                s.socket.approvals.disconnect(conn_id);
                s.socket.callers.remove(&conn_id);
                s.socket.events.unsubscribe(conn_id);
                let now = now_secs();
                s.socket.pill.note_native_disconnect(conn_id, now);
                s.socket.pill.linger_remaining(now)
            })
            .flatten();
            if let Some(secs) = linger {
                schedule_linger_wakeup(secs, cx);
            }
            cx.refresh_windows();
        }
        ControlEvent::Request(inbound) => handle_request(*inbound, cx),
    }
}

fn handle_request(inbound: InboundRequest, cx: &mut App) {
    if inbound.reply.is_closed() {
        return;
    }
    let Some(shell) = state(cx).map(|s| s.shell.clone()) else {
        let _ = inbound
            .reply
            .try_send(reply_err(inbound.request.id, ControlError::control_off()));
        return;
    };
    if !control_on(&shell, cx) {
        let _ = inbound
            .reply
            .try_send(reply_err(inbound.request.id, ControlError::control_off()));
        return;
    }

    // This must precede all dispatch, including plugin fast paths, event
    // subscriptions, the caller label, and DevTools discovery.
    #[cfg(target_os = "macos")]
    {
        let now = Instant::now();
        let result = with(cx, |s| {
            s.socket
                .approvals
                .authorize(inbound.connection_id, &inbound.request, now)
        })
        .unwrap_or_else(|| Err(ControlError::control_off()));
        match result {
            Ok(Some(key)) => {
                let _ = inbound
                    .reply
                    .try_send(reply_ok(inbound.request.id, json!({"code": key.code()})));
                cx.refresh_windows();
                return;
            }
            Err(error) => {
                if error.code == "pending" {
                    let _ = inbound.reply.try_send(reply_err(inbound.request.id, error));
                    return;
                }
                send_error(
                    inbound.request.id,
                    error,
                    &inbound.reply,
                    method_area(&inbound.request.method),
                    method_mutates(&inbound.request.method),
                    now,
                    CallerKind::Unknown,
                );
                return;
            }
            Ok(None) => {}
        }
        if inbound.request.method == "control.devtoolsEndpoint" {
            shell.read(cx).engine.send(
                "nn_cli_control",
                "",
                json!({"endpoint":true}),
                move |answer| {
                    if inbound.reply.is_closed() {
                        return;
                    }
                    record_telemetry(
                        "control",
                        false,
                        now.elapsed().as_millis(),
                        CallerKind::Unknown,
                        if answer.get("ws").is_some() {
                            "ok"
                        } else {
                            "error"
                        },
                    );
                    let _ = inbound.reply.try_send(reply_ok(inbound.request.id, answer));
                },
            );
            return;
        }
    }
    dispatch(inbound, cx);
}

fn dispatch(inbound: InboundRequest, cx: &mut App) {
    let started = Instant::now();
    let conn_id = inbound.connection_id;
    let method = inbound.request.method;
    let params = inbound.request.params;
    let id = inbound.request.id;
    let reply = inbound.reply;
    let area = method_area(&method);
    let mutates = method_mutates(&method);

    if shows_control_pill(&method) {
        let linger = with(cx, |s| {
            let caller = s.socket.callers.get(&conn_id).cloned();
            let now = now_secs();
            s.socket.pill.note_native_activity(conn_id, caller, now);
            s.socket.pill.linger_remaining(now)
        })
        .flatten();
        if let Some(secs) = linger {
            schedule_linger_wakeup(secs, cx);
        }
        cx.refresh_windows();
    }

    let caller_kind = state(cx)
        .and_then(|s| s.socket.callers.get(&conn_id))
        .map(|c| c.kind)
        .unwrap_or(CallerKind::Unknown);

    // Async plugin host dispatch directly over the native control socket (no 100ms CDP polling!).
    if let Some(op) = method.strip_prefix("plugins.")
        && matches!(
            op,
            "list" | "catalog" | "install" | "update" | "remove" | "dev" | "run"
        )
    {
        let frame = json!({ "op": op, "args": params });
        let Some(shell) = state(cx).map(|s| s.shell.clone()) else {
            send_error(
                id,
                ControlError::control_off(),
                &reply,
                area,
                mutates,
                started,
                caller_kind,
            );
            return;
        };
        cx.spawn(async move |cx| {
            if reply.is_closed() || !cx.update(|cx| control_on(&shell, cx)) {
                return;
            }
            let outcome = crate::plugins::control::request(&frame, cx).await;
            let still_on = cx.update(|cx| control_on(&shell, cx));
            if reply.is_closed() || !still_on {
                send_error(
                    id,
                    ControlError::control_off(),
                    &reply,
                    area,
                    mutates,
                    started,
                    caller_kind,
                );
                return;
            }
            match outcome {
                Ok(value) => {
                    record_telemetry(
                        area,
                        mutates,
                        started.elapsed().as_millis(),
                        caller_kind,
                        "ok",
                    );
                    let _ = reply.send(reply_ok(id, value)).await;
                }
                Err(error) => {
                    send_error(
                        id,
                        ControlError::failed(error),
                        &reply,
                        area,
                        mutates,
                        started,
                        caller_kind,
                    );
                }
            }
        })
        .detach();
        return;
    }

    let result: Result<Value, ControlError> = match method.as_str() {
        "hello" => {
            let version = crate::platform::about::version().unwrap_or_else(|| "0.0.0".to_owned());
            if let Err(err) = check_client_protocol(&params, &version) {
                Err(err)
            } else {
                if let Some(caller) = params.get("caller").and_then(read_caller) {
                    with(cx, |s| {
                        s.socket.callers.insert(conn_id, caller);
                    });
                }
                Ok(hello_payload(&version))
            }
        }
        "ping" => Ok(json!({ "ok": true })),
        "methods" => {
            let filter_name = params.get("name").and_then(Value::as_str);
            let filter_area = params.get("area").and_then(Value::as_str);
            method_catalog_filtered_json(filter_name, filter_area)
        }
        "caller" => {
            let active = params
                .get("active")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if let Some(caller) = params.get("caller").and_then(read_caller) {
                let linger = with(cx, |s| {
                    s.socket.callers.insert(conn_id, caller.clone());
                    let now = now_secs();
                    s.socket.pill.set_caller(conn_id, caller, active, now);
                    s.socket.pill.linger_remaining(now)
                })
                .flatten();
                if let Some(secs) = linger {
                    schedule_linger_wakeup(secs, cx);
                }
                cx.refresh_windows();
            }
            Ok(json!({ "ok": true }))
        }
        #[cfg(not(target_os = "macos"))]
        "control.devtoolsEndpoint" => read_devtools_endpoint(cx),
        #[cfg(target_os = "macos")]
        "scripts.apply" => {
            super::scripts::schedule(cx);
            Ok(json!({"scheduled":true}))
        }
        "events.list" => Ok(json!({ "events": ALL_EVENT_NAMES })),
        "events.subscribe" => {
            let filters: Vec<String> = params
                .get("events")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect();
            let full_urls = params
                .get("fullUrls")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let first = state(cx)
                .filter(|s| s.socket.events.is_empty())
                .map(|s| s.shell.clone());
            if let Some(shell) = first {
                super::events::seed(&shell, cx);
            }
            with(cx, |s| {
                if let Some(server) = s.socket.server.as_ref() {
                    server.mark_subscriber(conn_id);
                }
                s.socket
                    .events
                    .subscribe(conn_id, filters.clone(), full_urls);
            });
            Ok(json!({
                "subscribed": true,
                "events": filters,
                "fullUrls": full_urls,
            }))
        }
        _ => {
            super::dispatch::dispatch(
                super::dispatch::DispatchContext {
                    connection_id: conn_id,
                    id,
                    method,
                    params,
                    reply,
                    area,
                    mutates,
                    started,
                    caller_kind,
                },
                cx,
            );
            return;
        }
    };

    let caller_kind = state(cx)
        .and_then(|s| s.socket.callers.get(&conn_id))
        .map(|c| c.kind)
        .unwrap_or(caller_kind);

    match result {
        Ok(value) => {
            record_telemetry(
                area,
                mutates,
                started.elapsed().as_millis(),
                caller_kind,
                "ok",
            );
            let _ = reply.try_send(reply_ok(id, value));
        }
        Err(error) => {
            send_error(id, error, &reply, area, mutates, started, caller_kind);
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn read_devtools_endpoint(cx: &App) -> Result<Value, ControlError> {
    let Some(s) = state(cx) else {
        return Err(ControlError::control_off());
    };
    let Some(server) = s.control.server.as_ref() else {
        return Ok(json!({ "state": "off" }));
    };
    if server.state != "on" {
        return Ok(json!({
            "state": server.state,
            "generation": server.generation,
        }));
    }
    let Some(data_dir) = s.socket.data_dir.as_deref() else {
        return Err(ControlError::failed("Bay data directory is unavailable."));
    };
    let control_file = bay_runtime::control::devtools_control_file(data_dir)
        .ok_or_else(|| ControlError::failed("Chromium data directory is unavailable."))?;
    let raw = std::fs::read_to_string(&control_file)
        .map_err(|_| ControlError::failed("Bay couldn’t read BayControl.json."))?;
    let parsed: Value = serde_json::from_str(&raw)
        .map_err(|_| ControlError::failed("BayControl.json isn’t valid JSON."))?;
    let port = parsed
        .get("port")
        .and_then(Value::as_u64)
        .ok_or_else(|| ControlError::failed("BayControl.json has no port."))?;
    let browser = parsed
        .get("browser")
        .and_then(Value::as_str)
        .ok_or_else(|| ControlError::failed("BayControl.json has no browser path."))?;
    let token = parsed
        .get("token")
        .and_then(Value::as_str)
        .ok_or_else(|| ControlError::failed("BayControl.json has no token."))?;
    let file_gen = parsed.get("generation").and_then(Value::as_u64);
    if server.generation.is_some() && file_gen.is_some() && server.generation != file_gen {
        return Err(ControlError::failed(
            "The DevTools server restarted while reading its endpoint; retry.",
        ));
    }
    let ws = format!("ws://127.0.0.1:{port}{browser}?token={token}");
    let active = format!("http://127.0.0.1:{port}/bay/active?token={token}");
    Ok(json!({
        "state": "on",
        "port": port,
        "ws": ws,
        "active": active,
        "generation": file_gen.or(server.generation),
    }))
}

pub(super) fn send_error(
    id: Value,
    error: ControlError,
    reply: &ControlReply,
    area: &'static str,
    mutates: bool,
    started: Instant,
    caller_kind: CallerKind,
) {
    let outcome = match error.code {
        "refused" | "control_off" => "refused",
        "unauthorized" => "unauthorized",
        "bad_request" | "unsupported_protocol" => "bad_request",
        "unknown_method" => "unknown_method",
        _ => "error",
    };
    record_telemetry(
        area,
        mutates,
        started.elapsed().as_millis(),
        caller_kind,
        outcome,
    );
    let _ = reply.try_send(reply_err(id, error));
}

fn method_area(method: &str) -> &'static str {
    if matches!(
        method,
        "hello"
            | "ping"
            | "methods"
            | "caller"
            | "control.devtoolsEndpoint"
            | "pair"
            | "scripts.apply"
    ) {
        return "control";
    }
    match method.split('.').next().unwrap_or("") {
        "plugins" => "plugins",
        "events" => "events",
        "workspace" | "apply" => "workspace",
        "tabs" => "tabs",
        "groups" | "folders" | "localFiles" => "groups",
        "spaces" | "profiles" => "spaces",
        "windows" => "windows",
        "splits" | "peeks" => "splits",
        "commands" | "run" => "commands",
        "bookmarks" => "bookmarks",
        "history" => "history",
        "downloads" | "closed" => "downloads",
        "settings" | "search" => "settings",
        "sites" | "adaptiveDark" | "passwords" | "autofill" => "sites",
        "shields" => "shields",
        "extensions" => "extensions",
        "media" => "media",
        "boosts" => "boosts",
        "easels" => "easels",
        "live" => "live",
        "sync" => "sync",
        _ => "other",
    }
}

fn record_pill_action(action: &'static str, cx: &App) {
    let caller_kind = state(cx)
        .and_then(|s| s.socket.pill.caller_kind())
        .unwrap_or_default();
    crate::telemetry::record(
        "control_pill",
        json!({ "action": action, "caller_kind": caller_kind.as_str() }),
    );
}

pub(super) fn record_telemetry(
    area: &'static str,
    mutates: bool,
    ipc_ms: u128,
    caller_kind: CallerKind,
    outcome: &'static str,
) {
    crate::telemetry::record(
        "control_request",
        json!({
            "area": area,
            "mutates": mutates,
            "ipc_ms": ipc_ms.min(u32::MAX as u128),
            "caller_kind": caller_kind.as_str(),
            "outcome": outcome,
        }),
    );
}
