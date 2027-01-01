//! Main-thread instrumentation. Delayed work is tied to its original consent
//! period by replacing the receiver when sharing or the install ID changes.
use crate::{app, platform::diagnostics as native, telemetry};
use bay_runtime::lifecycle::{Pressure, System};
use bay_telemetry::{
    crash,
    perf::{self, Counts, Journey, Performance},
};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::VecDeque,
    sync::{LazyLock, Mutex, Once, OnceLock, mpsc},
    time::{Duration, Instant},
};

mod watchdog;
#[cfg(target_os = "macos")]
pub use watchdog::activity;
pub use watchdog::span;

const PANICS: &str = "telemetry-panics.json";
const FREEZES: &str = "last-freezes.json";
static START: OnceLock<Instant> = OnceLock::new();
static INSTALL: Once = Once::new();

#[derive(Default)]
struct Diagnostics {
    epoch: Option<u64>,
    since: Option<Instant>,
    counts: Counts,
    performance: Performance,
    activation: perf::Activation,
    system: System,
    tabs: usize,
    windows: usize,
    gone: u64,
    freezes: u8,
    launch_ms: Option<u64>,
    /// How the saved session loaded (session_loaded).
    session_load: Option<&'static str>,
    /// Turns of the app's own clock since the last summary: an idle Bay has about one a minute.
    wakeups: u64,
    memory: Value,
    next_probe: u64,
    next_engine: u64,
    engine_usage: std::collections::BTreeMap<&'static str, u64>,
    engine_speed: std::collections::BTreeMap<&'static str, u64>,
    reports: Option<mpsc::Receiver<Report>>,
    sender: Option<mpsc::SyncSender<Report>>,
    navigation: Option<u64>,
    history: VecDeque<Value>,
}
enum Report {
    Memory(Value),
    Crash(Value),
    Cursor(f64),
}
thread_local! {static STATE:RefCell<Diagnostics>=RefCell::default();}

pub fn start_clock() {
    START.get_or_init(Instant::now);
}
fn elapsed() -> u64 {
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}
pub fn context(b: &bay_state::Browser, system: System) {
    STATE.with_borrow_mut(|s| {
        s.system = system;
        let there = b.regular_counts();
        s.tabs = there.tabs;
        s.windows = there.windows;
    });
}
fn pressure(system: System) -> &'static str {
    match system.pressure {
        Pressure::Normal => "normal",
        Pressure::Warning => "warning",
        Pressure::Critical => "critical",
    }
}
pub fn painted() -> bool {
    STATE.with_borrow(|s| s.launch_ms.is_some())
}
pub fn launch() -> Value {
    STATE.with_borrow(|s|json!({"launch_ms":s.launch_ms.unwrap_or_else(elapsed),"memory_gb":s.system.physical_memory>>30,"tabs":s.tabs,"windows":s.windows,"session_load":s.session_load.unwrap_or("ok")}))
}
/// How launch found the saved session, for `app_launched`.
pub fn session_loaded(problem: Option<&bay_runtime::saver::LaunchProblem>) {
    use bay_runtime::saver::LaunchProblem;
    let found = match problem {
        None => "ok",
        Some(LaunchProblem::SetAside {
            other_version: true,
            ..
        }) => "other_version",
        Some(LaunchProblem::SetAside { .. }) => "damaged",
        Some(LaunchProblem::NotSaving(_)) => "unreadable",
    };
    STATE.with_borrow_mut(|s| s.session_load = Some(found));
}
/// The app's clock turned.
pub fn woke() {
    STATE.with_borrow_mut(|s| {
        if s.epoch.is_some() {
            s.wakeups += 1;
        }
    });
}
pub fn hit(field: &'static str) {
    add(field, 1);
}
pub fn add(field: &'static str, count: u64) {
    STATE.with_borrow_mut(|s| {
        if s.epoch.is_some() {
            s.counts.add(field, count);
        }
    });
}
pub fn command(id: &str) {
    STATE.with_borrow_mut(|s| {
        if s.epoch.is_none() {
            return;
        }
        s.counts.command(id);
    });
}
/// Observe committed selection changes, including those that bypass commands.
pub fn selection(shell: &app::Shell) {
    STATE.with_borrow_mut(|s| {
        if s.epoch.is_none() {
            return;
        }
        let store = &shell.store;
        let Some(window) = store.ui.focused_window_id.as_deref().filter(|w| {
            store
                .windows
                .get(*w)
                .is_some_and(|w| !w.incognito && !w.is_small())
        }) else {
            s.activation.clear();
            return;
        };
        let tab = store.active_tab_id_ref(window, None).unwrap_or_default();
        if !tab.is_empty() && shell.nonprivate_tab(tab).is_none() {
            s.activation.clear();
            return;
        }
        let panel = store
            .window_ui
            .get(window)
            .map(|ui| &ui.panel)
            .filter(|p| p.open && p.mode.as_deref() == Some("newTab"))
            .and_then(|p| p.session_id.as_deref())
            .unwrap_or_default();
        s.activation
            .select(window, tab, panel, elapsed(), &mut s.performance);
    });
}

pub fn rendering(window: &str) -> Option<(u64, u64)> {
    STATE.with_borrow(|s| Some((s.epoch?, s.activation.rendering(window)?)))
}

pub fn submitted(shell: &app::Shell, window: &str, ticket: (u64, u64), input_ready: bool) {
    if rendering(window) != Some(ticket) {
        return;
    }
    let tab = shell.store.active_tab_id_ref(window, None);
    let live = tab
        .filter(|id| shell.nonprivate_tab(id).is_some())
        .and_then(|id| shell.live(id));
    let stamp = live.map(app::Live::document_stamp);
    let probe = STATE.with_borrow_mut(|s| {
        s.activation
            .submitted(ticket.1, input_ready, stamp, elapsed(), &mut s.performance)
    });
    if probe && let (Some(live), Some(stamp)) = (live, stamp) {
        let to = shell.menu.sender();
        // This is renderer paint confirmation after submission. It is not a
        // hardware presentation timestamp, and no page data is returned.
        live.page()
            .evaluate(bay_runtime::renderer::DRAW_CHECK, move |answer| {
                if answer.as_deref() == Some("true") {
                    let _ = to.unbounded_send(app::Inbound::DestinationDrawn { ticket, stamp });
                }
            });
    }
}

pub fn destination_drawn(shell: &app::Shell, ticket: (u64, u64), stamp: (u64, u64)) {
    let Some(window) = shell.store.ui.focused_window_id.as_deref() else {
        return;
    };
    if rendering(window) != Some(ticket) {
        return;
    }
    let Some(tab) = shell.store.active_tab_id_ref(window, None) else {
        return;
    };
    if shell.nonprivate_tab(tab).is_some()
        && shell.live(tab).map(app::Live::document_stamp) == Some(stamp)
    {
        STATE.with_borrow_mut(|s| {
            s.activation
                .drawn(ticket.1, stamp, elapsed(), &mut s.performance)
        });
    }
}

pub fn omnibox(start: bool) {
    STATE.with_borrow_mut(|s| {
        if s.epoch.is_some() {
            if start {
                s.performance.begin(Journey::Omnibox, elapsed());
            } else {
                s.performance.finish(Journey::Omnibox, elapsed());
            }
        }
    });
}
/// GPUI reports a frame after it is submitted to the platform. A draw
/// superseded before submission has no callback, so track it at render entry.
pub fn observe_frames(
    window: &gpui::Window,
    cx: &gpui::App,
    browser: Option<(String, bool)>,
) -> bay_widgets::frames::LayoutTiming {
    let layout = bay_widgets::frames::LayoutTiming::default();
    let submitted = layout.clone();
    window
        .on_frame_presented(move |timing, _, cx| {
            let render = submitted.take();
            let kind = match &browser {
                None => "settings",
                Some((_, true)) => "little",
                Some((id, _)) if crate::onboarding::overlay(id, cx).is_some() => "welcome",
                _ => "browser",
            };
            STATE.with_borrow_mut(|s| {
                if browser.is_some() {
                    s.launch_ms.get_or_insert_with(elapsed);
                }
                if s.since.is_none_or(|since| timing.draw_start < since) {
                    return;
                }
                let phases = timing.phases;
                let stages = [
                    phases.request_layout,
                    phases.prepaint,
                    phases.paint,
                    timing
                        .submitted_at
                        .saturating_duration_since(timing.draw_end),
                ]
                .map(|d| d.as_micros() as u64);
                let duration = timing
                    .submitted_at
                    .saturating_duration_since(timing.draw_start);
                let late = timing
                    .target_presented_at
                    .is_some_and(|target| timing.submitted_at > target);
                s.performance
                    .frame(kind, duration.as_millis() as u64, stages, render, late);
            });
        })
        .detach();
    window
        .on_input_latency(cx, |sample, _, _| {
            STATE.with_borrow_mut(|s| {
                if s.since.is_some_and(|since| sample.event_time >= since) {
                    s.performance.input(
                        sample.latency().as_millis() as u64,
                        sample.kind == gpui::InputLatencyKind::Magnify,
                        [
                            sample
                                .received_time
                                .saturating_duration_since(sample.event_time),
                            sample
                                .frame_start
                                .saturating_duration_since(sample.received_time),
                            sample
                                .presented_time
                                .saturating_duration_since(sample.frame_start),
                        ]
                        .map(|d| d.as_micros() as u64),
                    );
                }
            });
        })
        .detach();
    layout
}
pub fn replaced_frame() {
    STATE.with_borrow_mut(|s| {
        if s.epoch.is_some() {
            s.performance.dropped();
        }
    });
}
pub fn page_event(
    token: u64,
    event: &bay_runtime::PageEvent,
    payload: &Value,
    visible: impl FnOnce() -> bool,
) {
    use bay_runtime::PageEvent;
    match event {
        PageEvent::Navigation(nav) => STATE.with_borrow_mut(|s| {
            if s.epoch.is_none() {
                return;
            }
            if nav.is_loading && s.navigation != Some(token) {
                s.performance.begin(Journey::Navigate, elapsed());
                s.navigation = Some(token);
            } else if !nav.is_loading && s.navigation == Some(token) {
                s.performance.finish(Journey::Navigate, elapsed());
                s.navigation = None;
            }
        }),
        PageEvent::ContentBlocked { count } if *count > 0 => hit("pages_blocked"),
        PageEvent::Fullscreen(true) => hit("fullscreen_entered"),
        PageEvent::FullscreenPip { frame: true } => hit("fullscreen_pip_with_frame"),
        PageEvent::FullscreenPip { frame: false } => hit("fullscreen_pip_without_frame"),
        PageEvent::FullscreenReturn { restored, live } => {
            if *restored {
                hit("fullscreen_restored");
            } else {
                hit("fullscreen_restore_failed");
            }
            if *live {
                hit("fullscreen_returned_live");
            }
            if payload["pipClosedBeforeFocus"] == true {
                hit("fullscreen_pip_closed_before_focus");
            }
        }
        PageEvent::PeekLink { .. } => hit("peeks_opened"),
        PageEvent::SplitLink(_) => hit("split_links_opened"),
        PageEvent::Crashed => {
            let data = STATE.with_borrow_mut(|s| {
                s.epoch?;
                s.gone += 1;
                let reason = payload["reason"]
                    .as_str()
                    .filter(|r| {
                        matches!(
                            *r,
                            "abnormal" | "killed" | "crashed" | "oom" | "launchFailed" | "evicted"
                        )
                    })
                    .unwrap_or("other");
                Some(json!({
                    "reason": reason,
                    "exit_code": payload["code"].as_i64().unwrap_or(0),
                    "process": "renderer",
                    "visible": visible(),
                    "tabs": s.tabs,
                    "windows": s.windows,
                    "gone_this_session": s.gone,
                    "session_min": elapsed() / 60_000,
                    "memory_pressure": pressure(s.system)
                }))
            });
            if let Some(data) = data {
                telemetry::emit("page_process_gone", data);
            }
        }
        _ => {}
    }
}
pub fn counts() -> Value {
    STATE.with_borrow_mut(|s| {
        let mut out = s.counts.take();
        for (key, value) in std::mem::take(&mut s.engine_usage) {
            out[key] = json!(value);
        }
        out
    })
}
pub fn performance() -> Value {
    STATE.with_borrow_mut(|s| {
        let mut out = s.performance.take();
        let responses = bay_adblock::metrics::take();
        if s.epoch.is_some() && responses.checked > 0 {
            out["blocker_responses"] = json!(responses.checked);
            out["blocker_header_reads"] = json!(responses.headers);
        }
        if s.epoch.is_some() && (responses.scriptlet_lookups > 0 || responses.cosmetic_frames > 0) {
            out["blocker_scriptlet_lookups"] = json!(responses.scriptlet_lookups);
        }
        if s.epoch.is_some() && responses.scripts_rewritten > 0 {
            out["blocker_scripts_rewritten"] = json!(responses.scripts_rewritten);
        }
        if s.epoch.is_some() && responses.cosmetic_frames > 0 {
            out["blocker_cosmetic_frames"] = json!(responses.cosmetic_frames);
            out["blocker_shared_sheets"] = json!(responses.shared_sheets);
        }
        let cookies = bay_adblock::cookie_metrics::take();
        if s.epoch.is_some() && cookies.checks > 0 {
            out["blocker_cookie_checks"] = json!(cookies.checks);
            out["blocker_cookie_matches"] = json!(cookies.matches);
        }
        if let Some(max) = bay_adblock::take_max_prune_candidates() {
            out["blocker_max_prune_candidates"] = json!(max);
        }
        for (key, panics) in [
            ("blocker_panics_caught", bay_adblock::guard::take_caught()),
            (
                "plugin_panics_caught",
                bay_runtime::plugin_resources::take_caught(),
            ),
        ] {
            if s.epoch.is_some() && panics > 0 {
                out[key] = json!(panics);
            }
        }
        let wakeups = std::mem::take(&mut s.wakeups);
        if wakeups > 0 {
            out["wakeups"] = json!(wakeups);
        }
        for (key, value) in std::mem::take(&mut s.engine_speed) {
            out[key] = json!(value);
        }
        if let Some(memory) = s.memory.take().as_object() {
            if let Some(props) = out.as_object_mut() {
                props.extend(memory.clone());
            }
            out["memory_uptime_hours"] = json!(elapsed() / 3_600_000);
            out["memory_tabs"] = json!(s.tabs);
        }
        out
    })
}

struct PanicState {
    dir: bay_state::DataDir,
    epoch: u64,
    budget: crash::PanicBudget,
    records: Vec<Value>,
}
static HOOK: LazyLock<Mutex<Option<PanicState>>> = LazyLock::new(|| Mutex::new(None));
fn install_hook() {
    let old = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // Don't call the normal telemetry client from a panic: the app may
        // already be borrowing it, or this may be a background thread.
        if let Ok(mut guard) = HOOK.try_lock()
            && let Some(hook) = guard.as_mut()
        {
            let frames = native::current_stack();
            // The location and payload are used only for local deduplication.
            let location = info.location().map_or(0, |loc| loc.line());
            let key = crash::signature(
                &format!("{location}:{}", info.payload_as_str().unwrap_or_default()),
                &frames[..frames.len().min(1)],
            );
            if hook.budget.accept(key) {
                hook.records.push(crash::exception("panic", &frames));
                let text = json!({"epoch":hook.epoch,"records":hook.records}).to_string();
                let _ = hook.dir.write(PANICS, &text);
            }
        }
        old(info);
    }));
}
fn remove_panics(dir: &bay_state::DataDir) {
    if let Ok(path) = dir.path(PANICS) {
        let _ = std::fs::remove_file(path);
    }
}
fn pending(dir: &bay_state::DataDir, name: &str) -> Option<Value> {
    let meta = dir.path(name).ok()?.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > 512 * 1024 {
        return None;
    }
    serde_json::from_str(&dir.read(name).ok()??).ok()
}

pub fn period_changed(epoch: Option<u64>, cursor: f64) {
    let dir = app::data_dir();
    let mut initial = false;
    INSTALL.call_once(|| {
        initial = true;
        install_hook();
        watchdog::install();
        if let Some(history) = dir.as_ref().and_then(|d| pending(d, FREEZES))
            && let Some(list) = history.as_array()
        {
            STATE.with_borrow_mut(|s| s.history.extend(list.iter().take(20).cloned()));
        }
    });
    let (tx, rx) = mpsc::sync_channel(32);
    STATE.with_borrow_mut(|s| {
        *s = Diagnostics {
            epoch,
            since: epoch.map(|_| Instant::now()),
            history: std::mem::take(&mut s.history),
            system: s.system,
            tabs: s.tabs,
            windows: s.windows,
            session_load: s.session_load,
            launch_ms: s.launch_ms,
            freezes: s.freezes,
            reports: Some(rx),
            sender: Some(tx.clone()),
            ..Default::default()
        };
    });
    bay_adblock::metrics::set_period(epoch);
    bay_adblock::cookie_metrics::set_enabled(epoch.is_some());
    bay_adblock::set_prune_diagnostics(epoch.is_some());
    watchdog::period(epoch);
    if let Ok(mut hook) = HOOK.lock() {
        *hook = None;
        if let Some(dir) = dir {
            let mut records = Vec::new();
            if initial
                && let Some(value) = pending(&dir, PANICS)
                && epoch.is_some()
                && value["epoch"].as_u64() == epoch
                && let Some(list) = value["records"].as_array()
            {
                records.extend(list.iter().take(25).cloned());
            }
            if records.is_empty() {
                remove_panics(&dir);
            }
            if let Some(epoch) = epoch {
                *hook = Some(PanicState {
                    dir,
                    epoch,
                    budget: Default::default(),
                    records,
                });
            }
        }
    }
    let now = chrono::Utc::now().timestamp_millis() as f64;
    engine_call(
        "nn_telemetry_set_period",
        json!({"epoch":epoch.unwrap_or(0).to_string(),"since_ms":now}),
        |_| {},
    );
    // Never ingest an incident from before an opt-in. A restart with the same
    // consent epoch continues scanning from its saved cursor.
    if initial && epoch.is_some() && cursor > 0. && cursor < now {
        let _ = std::thread::Builder::new()
            .name("bay-crashes".into())
            .spawn(move || {
                scan_reports(cursor, now, &tx);
                let _ = tx.send(Report::Cursor(now));
            });
    } else {
        telemetry::set_crash_cursor(now);
    }
}

fn scan_reports(since: f64, now: f64, tx: &mpsc::SyncSender<Report>) {
    use std::io::Read;
    if !cfg!(target_os = "macos") {
        return;
    }
    // A scratch instance never imports reports from an installed profile.
    let folder = if std::env::var_os("BAY_DATA_DIR").is_some() {
        app_report_fixture()
    } else {
        std::env::var_os("HOME")
            .map(|home| std::path::PathBuf::from(home).join("Library/Logs/DiagnosticReports"))
    };
    let Some(entries) = folder.and_then(|p| std::fs::read_dir(p).ok()) else {
        return;
    };
    let mut accepted = 0;
    for file in entries.flatten() {
        let path = file.path();
        if path.extension().is_none_or(|e| e != "ips")
            || !file.file_type().is_ok_and(|t| t.is_file())
        {
            continue;
        }
        let Ok(meta) = file.metadata() else {
            continue;
        };
        let Some(time) = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|t| t.as_millis() as f64)
        else {
            continue;
        };
        if time <= since || time > now || meta.len() > crash::MAX_REPORT_BYTES as u64 {
            continue;
        }
        let Ok(handle) = std::fs::File::open(path) else {
            continue;
        };
        let mut buf = Vec::new();
        if handle
            .take(crash::MAX_REPORT_BYTES as u64 + 1)
            .read_to_end(&mut buf)
            .is_err()
        {
            continue;
        }
        if let Some(report) = crash::parse_ips(&buf, ((now - time) / 60_000.) as u64) {
            if tx.send(Report::Crash(report)).is_err() {
                return;
            }
            accepted += 1;
            if accepted >= 25 {
                return;
            }
        }
    }
}
fn app_report_fixture() -> Option<std::path::PathBuf> {
    std::env::var_os("BAY_DATA_DIR").map(|p| std::path::PathBuf::from(p).join("DiagnosticReports"))
}

fn engine_call(name: &str, args: Value, reply: impl FnOnce(Value) + 'static) {
    bay_engine::api::call(
        &crate::platform::service_engine(),
        bay_engine::api::Call {
            name: name.to_owned(),
            profile: String::new(),
            args,
        },
        Box::new(reply),
    );
}
fn take_engine(force: bool) {
    let Some(epoch) = STATE.with_borrow_mut(|s| {
        let epoch = s.epoch?;
        if !force && elapsed() < s.next_engine {
            return None;
        }
        s.next_engine = elapsed() + 300_000;
        Some(epoch)
    }) else {
        return;
    };
    engine_call(
        "nn_telemetry_take",
        json!({"epoch":epoch.to_string()}),
        move |values| {
            STATE.with_borrow_mut(|s| {
                if s.epoch != Some(epoch) {
                    return;
                }
                for field in [
                    "engine_rejected",
                    "engine_process_gone",
                    "engine_pip_skips",
                    "history_queries",
                    "history_query_us",
                    "omnibox_ok",
                    "omnibox_failed",
                    "omnibox_blocked",
                    "omnibox_throttled",
                ] {
                    if let Some(n) = values[field]
                        .as_f64()
                        .filter(|n| *n > 0. && *n <= u32::MAX as f64)
                    {
                        let map = if field.starts_with("engine_") {
                            &mut s.engine_usage
                        } else {
                            &mut s.engine_speed
                        };
                        *map.entry(field).or_default() += n as u64;
                    }
                }
            });
        },
    );
}
pub fn tick() {
    take_engine(false);
    let records = if let Ok(mut guard) = HOOK.lock()
        && let Some(hook) = guard.as_mut()
        && !hook.records.is_empty()
    {
        remove_panics(&hook.dir);
        std::mem::take(&mut hook.records)
    } else {
        Vec::new()
    };
    for record in records {
        telemetry::emit("$exception", record);
    }
    let reports = STATE.with_borrow_mut(|s| {
        if s.epoch.is_some()
            && elapsed() >= s.next_probe
            && let Some(tx) = s.sender.clone()
        {
            s.next_probe = elapsed() + 3_600_000;
            let _ = std::thread::Builder::new()
                .name("bay-resource-sample".into())
                .spawn(move || {
                    let _ = tx.send(Report::Memory(native::memory()));
                });
        }
        s.reports
            .as_ref()
            .map(|rx| rx.try_iter().collect::<Vec<_>>())
            .unwrap_or_default()
    });
    for report in reports {
        match report {
            Report::Memory(values) => STATE.with_borrow_mut(|s| s.memory = values),
            Report::Crash(props) => telemetry::emit("$exception", props),
            Report::Cursor(ms) => telemetry::set_crash_cursor(ms),
        }
    }
    watchdog::drain();
}

pub fn flush() {
    take_engine(true);
    tick();
    if let Ok(mut hook) = HOOK.lock() {
        *hook = None;
    }
}

pub fn copy_last(cx: &mut gpui::App) {
    if let Some(content) = STATE.with_borrow(|s| {
        s.history
            .front()
            .and_then(|f| serde_json::to_string_pretty(f).ok())
    }) {
        crate::site::copy_text(&content, cx);
    }
}
#[cfg(feature = "harness")]
pub fn force_freeze() {
    if std::env::var_os("BAY_DATA_DIR").is_some() {
        let _scope = span("forced");
        std::thread::sleep(Duration::from_millis(600));
    }
}
