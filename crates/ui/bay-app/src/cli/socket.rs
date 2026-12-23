//! Main-thread GPUI integration for the native `BayControl.sock` server.
//!
//! Runs the blocking stdlib socket server in `bay-runtime::control::ControlServer` and dispatches
//! every inbound request cleanly on GPUI's main thread without re-entrancy or Tokio dependencies.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bay_runtime::control::peer::DoorbellQuestion;
use bay_runtime::control::{
    ALL_EVENT_NAMES, ApprovalDecision, CallerInfo, CallerKind, ControlError, ControlEvent,
    ControlPillState, ControlReply, ControlServer, Doorbell, DoorbellStatus, Driving, EventBus,
    InboundRequest, LifecycleEvent, PillDisplay, StoreEventTracker, check_client_protocol,
    control_channel, control_socket_path, hello_payload, method_catalog_filtered_json,
    method_mutates, reply_err, reply_ok, sanitize_caller, shows_control_pill,
};
use bay_runtime::prompts::dialog::ConfirmOptions;
use gpui::{App, Task};
use serde_json::{Value, json};

use super::pill::PillView;
use super::{control_on, state, turn_control_off, with};

/// Live native control socket, peer doorbell, caller map, and Control Pill state.
#[derive(Default)]
pub(super) struct SocketRuntime {
    data_dir: Option<PathBuf>,
    server: Option<ControlServer>,
    doorbell: Doorbell,
    admitted: HashSet<u64>,
    callers: HashMap<u64, CallerInfo>,
    waiting_requests: HashMap<u64, Vec<InboundRequest>>,
    pill: ControlPillState,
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

    pub(super) fn socket_path(&self) -> Option<PathBuf> {
        self.server.as_ref().map(|s| s.path().to_path_buf())
    }

    pub(super) fn pill_display(&mut self) -> Option<PillDisplay> {
        self.pill.display(now_secs())
    }

    pub(super) fn dismiss_pill(&mut self) {
        self.pill.dismiss();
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
        let mut dropped = Vec::new();
        for (conn_id, frame) in self.events.deliveries(event) {
            if !server.push_frame(conn_id, &frame) {
                dropped.push(conn_id);
            }
        }
        for conn_id in dropped {
            self.events.unsubscribe(conn_id);
        }
    }

    pub(super) fn stop_all(&mut self) {
        if let Some(mut server) = self.server.take() {
            server.stop();
        }
        self.admitted.clear();
        self.callers.clear();
        self.events.clear();
        for resolved in self.doorbell.clear_pending() {
            for conn in resolved.connections {
                if let Some(reqs) = self.waiting_requests.remove(&conn) {
                    for req in reqs {
                        let _ = req
                            .reply
                            .try_send(reply_err(req.request.id, ControlError::control_off()));
                    }
                }
            }
        }
        for (_, reqs) in self.waiting_requests.drain() {
            for req in reqs {
                let _ = req
                    .reply
                    .try_send(reply_err(req.request.id, ControlError::control_off()));
            }
        }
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
pub(super) fn stop_from_pill(cx: &mut App) {
    let Some(shell) = state(cx).map(|s| s.shell.clone()) else {
        return;
    };
    record_pill_action("stop", cx);
    with(cx, |s| s.socket.stop_all());
    turn_control_off(&shell, cx);
    cx.refresh_windows();
}

/// Hides the Control Pill, until control is turned off and on again, without disabling control.
pub(super) fn dismiss_pill(cx: &mut App) {
    record_pill_action("dismiss", cx);
    with(cx, |s| s.socket.dismiss_pill());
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
                s.socket.admitted.remove(&conn_id);
                s.socket.callers.remove(&conn_id);
                s.socket.waiting_requests.remove(&conn_id);
                s.socket.events.unsubscribe(conn_id);
                s.socket.doorbell.leave(conn_id);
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

    let already_admitted =
        state(cx).is_some_and(|s| s.socket.admitted.contains(&inbound.connection_id));
    if already_admitted {
        dispatch_admitted(inbound, cx);
        return;
    }

    let now = now_secs();
    let status = with(cx, |s| {
        s.socket
            .doorbell
            .check_or_ring(inbound.connection_id, &inbound.peer, now)
    });

    match status {
        Some(DoorbellStatus::Admitted) => {
            with(cx, |s| {
                s.socket.admitted.insert(inbound.connection_id);
            });
            dispatch_admitted(inbound, cx);
        }
        Some(DoorbellStatus::Joined(_)) => {
            with(cx, |s| {
                s.socket
                    .waiting_requests
                    .entry(inbound.connection_id)
                    .or_default()
                    .push(inbound);
            });
        }
        Some(DoorbellStatus::Ask(question)) => {
            with(cx, |s| {
                s.socket
                    .waiting_requests
                    .entry(inbound.connection_id)
                    .or_default()
                    .push(inbound);
            });
            prompt_doorbell(question, cx);
        }
        Some(DoorbellStatus::Refused(reason)) => {
            record_telemetry(
                method_area(&inbound.request.method),
                method_mutates(&inbound.request.method),
                0,
                CallerKind::Unknown,
                "unauthorized",
            );
            let _ = inbound.reply.try_send(reply_err(
                inbound.request.id,
                ControlError::unauthorized(reason),
            ));
        }
        None => {
            let _ = inbound
                .reply
                .try_send(reply_err(inbound.request.id, ControlError::control_off()));
        }
    }
}

fn prompt_doorbell(question: DoorbellQuestion, cx: &mut App) {
    let path_line = question
        .executable
        .as_deref()
        .map(|p| format!("\n\nProgram path: {p}"))
        .unwrap_or_default();
    let scope_note = if question.allow_persistent {
        "It will be able to control Bay while Terminal Control is enabled."
    } else {
        "Because this program runs or forwards arbitrary commands, approval applies to this connection only."
    };
    let mut options = ConfirmOptions::new(
        &format!("Allow {} to control Bay?", question.name),
        &format!(
            "{} wants to connect to Bay's control socket. {scope_note}{path_line}",
            question.name
        ),
        if question.allow_persistent {
            "Allow"
        } else {
            "Allow Once"
        },
    );
    options.cancel_title = Some("Don't Allow".to_owned());
    if question.allow_persistent {
        options.suppression = Some(format!("Always allow {}", question.name));
    }
    let ask_id = question.ask_id;
    let allow_persistent = question.allow_persistent;
    crate::prompts::confirm(options, cx, move |confirmed, always, cx| {
        let decision = if !confirmed {
            ApprovalDecision::Deny
        } else if always && allow_persistent {
            ApprovalDecision::AlwaysAllow
        } else {
            ApprovalDecision::AllowOnce
        };
        resolve_doorbell(ask_id, decision, cx);
    });
}

fn resolve_doorbell(ask_id: u64, decision: ApprovalDecision, cx: &mut App) {
    let resolved = with(cx, |s| {
        s.socket.doorbell.answer(ask_id, decision, now_secs())
    })
    .flatten();
    let Some(resolved) = resolved else {
        return;
    };
    let mut to_dispatch: Vec<InboundRequest> = Vec::new();
    with(cx, |s| {
        for conn_id in &resolved.connections {
            if resolved.allowed {
                s.socket.admitted.insert(*conn_id);
            }
            if let Some(reqs) = s.socket.waiting_requests.remove(conn_id) {
                to_dispatch.extend(reqs);
            }
        }
    });
    if resolved.allowed {
        for req in to_dispatch {
            dispatch_admitted(req, cx);
        }
    } else {
        for req in to_dispatch {
            let _ = req.reply.try_send(reply_err(
                req.request.id,
                ControlError::unauthorized("Control access was denied in Bay."),
            ));
        }
    }
}

fn dispatch_admitted(inbound: InboundRequest, cx: &mut App) {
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
            let outcome = crate::plugins::control::request(&frame, cx).await;
            let still_on = cx.update(|cx| control_on(&shell, cx));
            if !still_on {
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
        "control.devtoolsEndpoint" => read_devtools_endpoint(cx),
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
    let chromium_dir = if cfg!(target_os = "macos") {
        data_dir.join("Chromium")
    } else {
        data_dir.to_path_buf()
    };
    let control_file = chromium_dir.join("BayControl.json");
    let raw = std::fs::read_to_string(&control_file)
        .map_err(|_| ControlError::failed("Bay couldn't read BayControl.json."))?;
    let parsed: Value = serde_json::from_str(&raw)
        .map_err(|_| ControlError::failed("BayControl.json isn't valid JSON."))?;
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
        "hello" | "ping" | "methods" | "caller" | "control.devtoolsEndpoint"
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
