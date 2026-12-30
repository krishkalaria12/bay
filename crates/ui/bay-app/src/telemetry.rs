//! UI-thread coordination for diagnostics. Only the native adapter starts HTTP.
//! A single writer orders durable consent changes, queue snapshots, and quit.
use crate::{
    diagnostics,
    platform::{about, net},
};
use bay_runtime::telemetry::{
    self as runtime, Client, Delivery, QUEUE_DOC, STATE_DOC, Worker, daily::Daily, ids, keys,
};
use bay_state::store::Tally;
use bay_widgets::ui::GlassState;
use gpui::App;
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    time::Instant,
};

struct Launch {
    period: Option<runtime::Consent>,
    previous: &'static str,
    link_only_startup: Option<bool>,
    previous_at: Option<f64>,
    previous_version: Option<String>,
    engine_match: Option<bool>,
}

struct Telemetry {
    client: Client,
    daily: Daily,
    worker: Worker,
    resource: Value,
    launch: Option<Launch>,
    launched_at: Instant,
    watch_clock: Instant,
    summary_at: Instant,
    last_pane: Option<String>,
    /// The browser's opened counts when last read; what opened since is in `opened`.
    observed: Option<Tally>,
    /// The browser's `tabs_held_back` when last read.
    held_back: u64,
    /// Whether to ask the content blocker how soon it was ready: once a launch, after `app_launched`.
    blocker_due: bool,
    opened: [usize; 3],
    request: Option<(u64, net::RequestToken)>,
    daily_request: Option<net::RequestToken>,
    dirty_since: Option<Instant>,
    last_save: Instant,
    error: Option<String>,
    requests: u64,
    dry_runs: u64,
}

thread_local! {
    static CLIENT:RefCell<Option<Telemetry>>=const {RefCell::new(None)};
    /// Whether the system has Liquid Glass, once a window has said.
    static GLASS: Cell<Option<bool>> = const { Cell::new(None) };
}

pub fn glass_supported(supported: bool) {
    GLASS.set(Some(supported));
}

/// Which material is in use, and why if it isn't the chosen one.
fn glass_state(b: &bay_state::Browser, supported: bool) -> GlassState {
    let chosen = b.settings.str("windowMaterial") == Some("glass");
    let accessibility =
        crate::platform::a11y::increase_contrast() || bay_widgets::ui::reduce_transparency();
    GlassState::new(chosen, supported, accessibility)
}

/// The kind of font chosen for Bay's windows, never its name: a font of someone's own could say who they are.
fn font_kind(b: &bay_state::Browser) -> &'static str {
    match b.settings.str("interfaceFont").unwrap_or_default() {
        "" => "system",
        "rounded" => "rounded",
        "serif" => "serif",
        "mono" => "mono",
        _ => "other",
    }
}

fn now() -> f64 {
    chrono::Utc::now().timestamp_millis() as f64
}
fn identity() -> String {
    runtime::identity(now())
}

fn isolated() -> bool {
    let explicit = std::env::var_os("BAY_DATA_DIR").is_some_and(|s| !s.is_empty());
    let chosen = cfg!(target_os = "macos")
        && crate::app::DATA_DIR_CHOSEN.load(std::sync::atomic::Ordering::Relaxed);
    explicit && !chosen
}

fn development() -> bool {
    cfg!(debug_assertions)
        || std::env::var("BAY_BACKGROUND").as_deref() == Ok("1")
        || (cfg!(target_os = "macos") && option_env!("BAY_DISTRIBUTION") != Some("1"))
}

pub fn endpoint() -> Option<String> {
    runtime::collector(
        development(),
        isolated(),
        std::env::var("BAY_TEST_TELEMETRY_ENDPOINT").ok().as_deref(),
    )
}

fn resource() -> Value {
    let version =
        about::version().unwrap_or_else(|| option_env!("BAY_VERSION").unwrap_or("0").into());
    let os = match std::env::consts::OS {
        "macos" => "macOS",
        "windows" => "Windows",
        _ => "Linux",
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        a => a,
    };
    json!({"service.name":"bay-desktop","$app_version":version,
        "$app_build":option_env!("BAY_BUILD").unwrap_or("0"),"channel":option_env!("BAY_UPDATE_CHANNEL").unwrap_or("stable"),
        "$os":os,"$os_version":crate::platform::diagnostics::os_version(),"arch":arch,
        "$environment":if isolated(){"test"}else if development(){"dev"}else{"production"},
        "$lib":"bay-telemetry","$geoip_disable":true,"$process_person_profile":false})
}

impl Telemetry {
    fn dirty(&mut self) {
        self.dirty_since.get_or_insert_with(Instant::now);
    }
    fn record(&mut self, event: &str, props: Value) {
        if self.client.sealed() {
            return;
        }
        self.client.record(event, props, identity(), now());
        self.dirty();
    }
    fn save(&mut self, blocking: bool, reset: bool) {
        if self.client.sealed() {
            return;
        }
        let result = self.worker.save(
            &mut self.client,
            &self.daily,
            now(),
            reset,
            blocking.then(runtime::deadline),
        );
        if result
            .as_ref()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::WouldBlock)
        {
            self.dirty();
            return;
        }
        if result.is_err() {
            let shared = self.client.saved.sharing;
            self.client.set_sharing(false, String::new(), now());
            self.error = Some(format!(
                "{} couldn’t be saved. Check your data folder and free disk space.",
                if shared {
                    "Sharing stopped because the choice"
                } else {
                    "The choice"
                }
            ));
            let _ = self.worker.save(
                &mut self.client,
                &self.daily,
                now(),
                false,
                Some(runtime::deadline()),
            );
        } else if blocking {
            self.error = None;
        }
        self.last_save = Instant::now();
        self.dirty_since = None;
    }
    fn clear_period(&mut self) {
        self.last_pane = None;
        self.observed = None;
        self.blocker_due = false;
        self.opened = [0; 3];
        self.summary_at = Instant::now();
        self.launched_at = Instant::now();
        self.launch = None;
    }
    fn observe(&mut self, b: &bay_state::Browser) {
        let now_opened = b.opened();
        if let Some(previous) = self.observed.replace(now_opened) {
            self.opened[0] += now_opened.tabs.saturating_sub(previous.tabs);
            self.opened[1] += now_opened.windows.saturating_sub(previous.windows);
            self.opened[2] += now_opened.spaces.saturating_sub(previous.spaces);
        }
        let held_back = b.tabs_held_back - std::mem::replace(&mut self.held_back, b.tabs_held_back);
        if held_back > 0 {
            diagnostics::add("tabs_held_back", held_back);
        }
        let today = ids::day(now());
        let glass = GLASS.get();
        // A window that's still opening will say whether there's glass.
        if self.client.saved.settings_day.as_ref() != Some(&today)
            && (glass.is_some() || b.windows.is_empty())
        {
            let there = b.regular_counts();
            self.record(
                "settings_snapshot",
                json!({"setting_tabs":there.tabs,"setting_windows":there.windows,"setting_spaces":there.spaces,
                "setting_glass":glass_state(b, glass.unwrap_or(false)).name(),
                "setting_font":font_kind(b),
                "setting_one_window_per_space":b.one_window_per_space(),
                "setting_window_controls_hidden":b.settings.flag("hideWindowControls")==Some(true),
                "setting_sidebar_reading_progress":b.settings.show_sidebar_reading_progress()}),
            );
            self.client.saved.settings_day = Some(today);
        }
    }
    fn summarize(&mut self, force: bool) {
        let mut counts = diagnostics::counts();
        for (key, n) in ["tabs_opened", "windows_opened", "spaces_opened"]
            .into_iter()
            .zip(std::mem::take(&mut self.opened))
        {
            if n > 0 {
                counts[key] = json!(n);
            }
        }
        if force || counts.as_object().is_some_and(|m| !m.is_empty()) {
            counts["period_minutes"] = json!(self.summary_at.elapsed().as_secs() / 60);
            self.record("usage_counts", counts);
        }
        self.summary_at = Instant::now();
        let mut perf = diagnostics::performance();
        let stats = std::mem::take(&mut self.client.stats);
        for (field, n) in [
            ("pipe_posts", stats.posts),
            ("pipe_failed_posts", stats.failed_posts),
            ("pipe_bytes_posted", stats.bytes_posted),
            ("pipe_queue_bytes", self.client.documents().1.len() as u64),
            ("pipe_lines", stats.local_lines),
            ("pipe_bytes", stats.local_bytes),
        ] {
            if n > 0 {
                perf[field] = json!(n);
            }
        }
        if perf.as_object().is_some_and(|m| !m.is_empty()) {
            self.record("perf_summary", perf);
        }
    }
}

pub fn start(link_only_startup: bool) {
    ensure_started();
    // A privacy control may have initialized the client before deferred startup.
    change(|c| {
        if let Some(launch) = c.launch.as_mut() {
            launch.link_only_startup = Some(link_only_startup);
        }
    });
}

fn ensure_started() {
    if CLIENT.with_borrow(Option::is_some) {
        return;
    }
    let Some(dir) = crate::app::data_dir() else {
        return;
    };
    let read = |name| runtime::read(&dir, name);
    let mut client = Client::read(read(STATE_DOC).as_deref(), read(QUEUE_DOC).as_deref());
    let now = now();
    client.expire_watch(now, 0.);
    let resource = resource();
    let previous = client.saved.previous_session();
    let previous_at = client.saved.last_launch_at;
    client.start_session(runtime::identity(now), now);
    let launch = Some(Launch {
        period: client.consent(),
        previous,
        link_only_startup: None,
        previous_at,
        previous_version: client.saved.last_version.clone(),
        engine_match: None,
    });
    client.saved.last_version = resource["$app_version"].as_str().map(str::to_owned);
    client.saved.last_build = resource["$app_build"].as_str().map(str::to_owned);
    let daily = Daily::read(runtime::read_daily(&dir).as_deref(), now, random_jitter());
    let Ok(worker) = Worker::start(dir) else {
        return;
    };
    let at = Instant::now();
    CLIENT.set(Some(Telemetry {
        client,
        daily,
        worker,
        resource,
        launch,
        launched_at: at,
        summary_at: at,
        watch_clock: at,
        last_pane: None,
        observed: None,
        held_back: 0,
        blocker_due: false,
        opened: [0; 3],
        request: None,
        daily_request: None,
        dirty_since: Some(at),
        last_save: at,
        error: None,
        requests: 0,
        dry_runs: 0,
    }));
    notify_period();
    about::engine_info(|info| {
        if let Some(info) = info
            && let Some(version) = info["chromiumVersion"].as_str()
            && version.len() <= 48
            && version.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        {
            change(|c| {
                c.resource["engine_version"] = json!(version);
                if let Some(launch) = c.launch.as_mut() {
                    launch.engine_match = info["engine"].as_str().map(|name| {
                        name.eq_ignore_ascii_case("BayEngine")
                            || name.eq_ignore_ascii_case("nncore")
                    });
                }
            });
        }
    });
    change(|c| c.save(false, false));
}

fn random_jitter() -> u32 {
    let seed = identity();
    u32::from_str_radix(seed.get(28..).unwrap_or_default(), 16).unwrap_or_default() % 300_000
}

fn change(f: impl FnOnce(&mut Telemetry)) {
    CLIENT.with_borrow_mut(|c| {
        if let Some(c) = c {
            f(c);
        }
    });
}
fn notify_period() {
    let cursor = CLIENT.with_borrow(|c| c.as_ref().map_or(0., |c| c.client.saved.crash_cursor));
    diagnostics::period_changed(epoch(), cursor);
}

pub fn set_crash_cursor(ms: f64) {
    change(|c| {
        c.client.saved.crash_cursor = ms;
        c.dirty();
    });
}
pub fn epoch() -> Option<u64> {
    CLIENT.with_borrow(|c| c.as_ref()?.client.consent().map(|p| p.epoch))
}
pub fn choice_epoch() -> u64 {
    CLIENT.with_borrow(|c| c.as_ref().map_or(0, |c| c.client.saved.epoch))
}
pub fn sharing() -> bool {
    epoch().is_some()
}
pub fn daily_count() -> bool {
    CLIENT.with_borrow(|c| c.as_ref().is_some_and(|c| c.daily.on()))
}
pub fn error() -> Option<String> {
    CLIENT.with_borrow(|c| c.as_ref()?.error.clone())
}
pub fn install_id() -> Option<String> {
    CLIENT.with_borrow(|c| c.as_ref()?.client.saved.install_id.clone())
}

pub fn report_id() -> Option<String> {
    if install_id().is_none() {
        change(|c| {
            c.client.reset_id(identity(), identity(), now());
            c.save(true, false);
        });
        notify_period();
    }
    install_id()
}

pub fn ask_done() -> bool {
    CLIENT.with_borrow(|c| {
        c.as_ref().is_some_and(|c| {
            c.client.saved.ask_done_at.is_some() || c.client.saved.decided_at.is_some()
        })
    })
}
pub fn dismiss_ask(cx: &mut App) {
    ensure_started();
    change(|c| {
        c.client.saved.ask_done_at.get_or_insert_with(now);
        c.save(true, false);
    });
    cx.refresh_windows();
}
pub fn set_sharing_from(on: bool, source: &str, cx: &mut App) {
    ensure_started();
    cancel_request();
    change(|c| {
        let changed = on != c.client.saved.sharing;
        c.client.set_sharing(on, identity(), now());
        if changed {
            let mut fields = json!({"source":source});
            if source == "ask" {
                fields["ask_place"] = json!("new_tab");
                fields["ask_shown_tabs"] = json!(crate::new_tab::ask_shown_tabs(cx));
            }
            c.clear_period();
            c.client.saved.session_id = Some(identity());
            c.record(
                if on {
                    "sharing_turned_on"
                } else {
                    "sharing_turned_off"
                },
                fields,
            );
        }
        c.save(true, false);
    });
    notify_period();
    cx.refresh_windows();
}

pub fn set_daily_count(on: bool, cx: &mut App) {
    ensure_started();
    choose_daily(on);
    cx.refresh_windows();
}

fn choose_daily(on: bool) {
    if !on {
        cancel_daily();
    }
    change(|c| {
        if c.client.sealed() {
            return;
        }
        c.daily.set_on(on, now());
        c.save(true, false);
        // A choice that couldn't be saved stays off, as sharing does.
        if on && c.error.is_some() {
            c.daily.set_on(false, now());
        }
    });
}

pub fn reset_id(cx: &mut App) {
    cancel_request();
    change(|c| {
        let shared = c.client.saved.sharing;
        c.client.reset_id(identity(), identity(), now());
        c.clear_period();
        if shared && c.client.saved.sharing {
            c.record("anonymous_id_reset", json!({}));
        }
        c.save(true, true);
    });
    notify_period();
    cx.refresh_windows();
}

pub fn start_watch(report: &str, cx: &mut App) {
    ensure_started();
    let previous = epoch();
    change(|c| {
        if !c.client.start_watch(report, identity(), now()) {
            return;
        }
        c.watch_clock = Instant::now();
        if previous.is_none() {
            c.clear_period();
            c.client.saved.session_id = Some(identity());
            c.record("sharing_turned_on", json!({"source":"watch"}));
        }
        c.record("watch_started", json!({"days":14}));
        c.save(true, false);
    });
    if previous != epoch() {
        notify_period();
    }
    cx.refresh_windows();
}

pub fn take_watch_ended_notice() -> bool {
    CLIENT.with_borrow_mut(|c| {
        c.as_mut().is_some_and(|c| {
            if !std::mem::take(&mut c.client.saved.watch_ended_notice) {
                return false;
            }
            c.dirty();
            true
        })
    })
}

fn expire_watch() {
    let mut ended = false;
    change(|c| {
        let elapsed = c.watch_clock.elapsed().as_secs_f64() * 1000.;
        c.watch_clock = Instant::now();
        if let Some(reason) = c.client.expire_watch(now(), elapsed) {
            ended = true;
            c.clear_period();
            c.record("watch_ended", json!({"reason":reason}));
            c.save(true, false);
        }
    });
    if ended {
        cancel_request();
        notify_period();
    }
}

pub fn local_copy_dir() -> Option<PathBuf> {
    change(|c| c.save(true, false));
    Some(crate::app::data_dir()?.root().join("Telemetry/local"))
}

pub fn record(event: &str, props: Value) {
    change(|c| c.record(event, props));
}

pub fn emit(event: &'static str, props: Value) {
    record(event, props);
    if event == "$exception" {
        change(|c| c.save(true, false));
    }
}

pub fn settings(section: &str) {
    change(|c| {
        if c.last_pane.as_deref() != Some(section) {
            c.last_pane = Some(section.to_owned());
            c.record("settings_section_opened", json!({"section":section}));
        }
    });
}

/// How a search in Settings ended, never what was searched for.
pub fn settings_search(end: bay_settings::SearchEnd) {
    use bay_settings::SearchEnd;
    let result = match end {
        SearchEnd::Opened => "opened",
        SearchEnd::NeedsAnother => "needs_another",
        SearchEnd::NotFound => "not_found",
    };
    record("settings_search_ended", json!({ "result": result }));
}

fn cancel_request() {
    let token = CLIENT.with_borrow_mut(|c| {
        let c = c.as_mut()?;
        c.client.cancel();
        c.request.take()
    });
    if let Some((_, token)) = token {
        net::cancel_request(token);
    }
}

fn cancel_daily() {
    if let Some(token) = CLIENT.with_borrow_mut(|c| c.as_mut()?.daily_request.take()) {
        net::cancel_request(token);
    }
}

fn post(body: &Value, done: impl FnOnce(u16) + 'static) -> Option<net::RequestToken> {
    let Some(url) = endpoint() else {
        change(|c| c.dry_runs += 1);
        done(200);
        return None;
    };
    let args = json!({"url":url,"method":"POST","headers":[["Content-Type","application/json"],["X-Bay-Key",keys::DESKTOP]],"body":body.to_string(),"redirects":false,"anonymous":true,"maxResponseBytes":65_536});
    change(|c| c.requests += 1);
    Some(net::request_cancellable(&args.to_string(), move |reply| {
        let status = reply
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v["status"].as_u64())
            .and_then(|s| u16::try_from(s).ok())
            .unwrap_or(0);
        done(status);
    }))
}

fn deliver() {
    let delivery = CLIENT.with_borrow_mut(|c| {
        let c = c.as_mut()?;
        c.client.prepare(now(), &c.resource)
    });
    if let Some(delivery) = delivery {
        let generation = delivery.generation;
        let body = delivery.body.clone();
        let token = post(&body, move |status| complete(delivery, status));
        change(|c| c.request = token.map(|t| (generation, t)));
    }
    let daily = CLIENT.with_borrow_mut(|c| {
        let c = c.as_mut()?;
        let now = now();
        if !c.daily.due(now) {
            return None;
        }
        let sending = c.daily.prepare(now, runtime::identity(now), &c.resource)?;
        c.save(false, false);
        Some(sending)
    });
    if let Some((ticket, body)) = daily {
        let token = post(&body, move |status| {
            change(|c| {
                if !c.client.sealed() && c.daily.completed(ticket, status, now()) {
                    c.daily_request = None;
                    c.dirty();
                }
            })
        });
        change(|c| c.daily_request = token);
    }
}

fn complete(delivery: Delivery, status: u16) {
    change(|c| {
        if c.client.sealed()
            || c.request
                .is_some_and(|(generation, _)| generation != delivery.generation)
        {
            return;
        }
        c.request = None;
        c.client.completed(&delivery, status, now());
        c.dirty();
    });
}

pub fn tick(b: &bay_state::Browser) {
    if CLIENT.with_borrow(|c| c.as_ref().is_none_or(|c| c.client.sealed())) {
        return;
    }
    expire_watch();
    diagnostics::tick();
    let mut failure = false;
    change(|c| {
        if c.worker.error().is_some() {
            c.client.set_sharing(false, String::new(), now());
            c.save(true, false);
            c.error = Some("Sharing stopped because diagnostics couldn’t be saved.".into());
            failure = true;
        }
        if diagnostics::painted()
            && let Some(launch) = c.launch.take()
            && launch.period == c.client.consent()
        {
            let mut props = diagnostics::launch();
            props["previous_session"] = json!(launch.previous);
            // Only attach the startup outcome when sharing was enabled for this launch and the consent period still matches.
            if launch.period.is_some()
                && let Some(link_only_startup) = launch.link_only_startup
            {
                props["link_only_startup"] = json!(link_only_startup);
            }
            props["profile_cleanup_pending"] = json!(!b.orphaned_profile_data.is_empty());
            if let Some(matched) = launch.engine_match {
                props["engine_match"] = json!(matched);
            }
            if launch.previous == "unclean"
                && let Some(previous_at) = launch.previous_at
                && let Some(boot) = crate::platform::diagnostics::boot_time_ms()
            {
                props["rebooted_since"] = json!(boot > previous_at);
            }
            // Chromium-hosted builds supply version facts asynchronously.
            if let Some(version) = about::version() {
                c.resource["$app_version"] = json!(version);
                c.client.saved.last_version = Some(version);
            }
            if props["memory_gb"] == 0 {
                props["memory_gb"] = json!(crate::platform::diagnostics::physical_memory_gb());
            }
            c.record("app_launched", props);
            c.blocker_due = true;
            if let Some(version) = launch.previous_version
                && version != "0"
                && c.client
                    .saved
                    .last_version
                    .as_deref()
                    .is_some_and(|v| v != "0" && version != v)
            {
                c.record("app_updated", json!({"from_version":version}));
            }
        }
        c.observe(b);
        if c.summary_at.elapsed().as_secs() >= 21_600 {
            c.summarize(false);
        }
        if c.dirty_since.is_some_and(|t| t.elapsed().as_secs() >= 2)
            || c.last_save.elapsed().as_secs() >= 3600
        {
            c.save(false, false);
        }
    });
    if failure {
        cancel_request();
        notify_period();
    }
    blocker_ready();
    deliver();
}

fn active_security_list(state: &Value, id: &str) -> bool {
    state["lists"].as_array().is_some_and(|lists| {
        lists.iter().any(|list| {
            list["id"] == id
                && list["enabled"] == true
                && list["filters"].as_f64().is_some_and(|n| n > 0.0)
        })
    })
}

/// How soon the content blocker's first engine was live, asked once the launch has settled.
fn blocker_ready() {
    let due = CLIENT.with_borrow_mut(|c| {
        c.as_mut().is_some_and(|c| {
            let due = c.blocker_due && c.launched_at.elapsed().as_secs() >= 20;
            c.blocker_due &= !due;
            due
        })
    });
    if !due {
        return;
    }
    let period = epoch();
    crate::platform::privacy::content_blocker("state", json!({}), move |state| {
        let from = match state["stats"]["readyFrom"].as_str() {
            Some("cache") => "cache",
            Some("standIn") => "stand_in",
            Some("lists") => "lists",
            _ => return,
        };
        // Sharing may have been turned off meanwhile.
        if period == epoch() {
            record(
                "blocker_ready",
                json!({
                    "ready_ms": state["stats"]["readyMs"],
                    "ready_from": from,
                    "blocker_enabled": state["enabled"] == true,
                    "phishing_list_active": active_security_list(&state, "curben-phishing"),
                    "malware_list_active": active_security_list(&state, "urlhaus-1"),
                }),
            );
        }
    });
}

pub fn prepare_quit(terminated: bool) {
    expire_watch();
    diagnostics::flush();
    cancel_request();
    cancel_daily();
    change(|c| {
        c.daily.interrupted(now());
        c.summarize(false);
        c.record(
            "app_session_ended",
            json!({"duration_minutes":c.launched_at.elapsed().as_secs()/60,"terminated":terminated}),
        );
        c.client.saved.session_open = false;
        c.client.saved.last_quit_at = Some(now());
        if let Err(error) = c
            .worker
            .seal_by(&mut c.client, &c.daily, now(), runtime::deadline())
        {
            eprintln!("bay: could not save diagnostics at quit: {error}");
        }
    });
}

pub fn resume_after_quit() {
    change(|c| {
        c.worker.resume(&mut c.client);
        c.client.saved.session_open = c.client.saved.sharing;
        c.save(false, false);
    });
    notify_period();
}

#[cfg(feature = "harness")]
pub fn describe() -> Value {
    let mut state = json!({"sharing":sharing(),"dailyCount":daily_count(),"askDone":ask_done(),"title":runtime::SHARING_TITLE,"summary":runtime::SHARING_SUMMARY,"error":error()});
    CLIENT.with_borrow(|c| {
        if let Some(c) = c {
            state["queued"] = json!(c.client.queued());
            state["dropped_while_off"] = json!(c.client.dropped_while_off);
            state["requests"] = json!(c.requests);
            state["dry_runs"] = json!(c.dry_runs);
        }
    });
    state
}

#[cfg(feature = "harness")]
pub fn dev(request: &Value, cx: &mut App) {
    if !isolated() {
        return;
    }
    match request.get("do").and_then(Value::as_str) {
        Some("share") => set_sharing_from(request["on"].as_bool().unwrap_or(false), "settings", cx),
        Some("daily") => set_daily_count(request["on"].as_bool().unwrap_or(false), cx),
        Some("dismiss") => dismiss_ask(cx),
        Some("freeze") => diagnostics::force_freeze(),
        Some("flush") => {
            change(|c| {
                c.summarize(true);
                c.client.flush(now());
                c.save(true, false);
            });
            deliver();
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bay_state::{
        Browser, DataDir,
        store::{CreateWindow, NewTab},
    };

    #[test]
    fn security_lists_require_loaded_rules_but_not_ad_blocking() {
        let mut state = json!({"enabled":true,"lists":[
            {"id":"curben-phishing","enabled":true,"filters":42.0},
            {"id":"urlhaus-1","enabled":true,"filters":0},
            {"id":"other","enabled":false,"filters":20}
        ]});
        assert!(active_security_list(&state, "curben-phishing"));
        assert!(!active_security_list(&state, "urlhaus-1"));
        assert!(!active_security_list(&state, "other"));
        assert!(!active_security_list(&state, "missing"));
        state["enabled"] = json!(false);
        assert!(active_security_list(&state, "curben-phishing"));
        state["lists"][0]["enabled"] = json!(false);
        assert!(!active_security_list(&state, "curben-phishing"));
    }

    struct Folder(PathBuf);
    impl Folder {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("bay-telemetry-{}", identity()));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A client on its own folder, with sharing off. A debug build has no collector, so what would be posted
    /// is a dry run.
    fn client(dir: &Folder) -> Telemetry {
        assert!(endpoint().is_none());
        let at = Instant::now();
        let dir = DataDir::new(&dir.0);
        Telemetry {
            client: Client::read(None, None),
            daily: Daily::read(runtime::read_daily(&dir).as_deref(), now() - 60_000., 0),
            worker: Worker::start(dir).unwrap(),
            resource: json!({}),
            launch: None,
            launched_at: at,
            watch_clock: at,
            summary_at: at,
            last_pane: None,
            observed: None,
            held_back: 0,
            blocker_due: false,
            opened: [0; 3],
            request: None,
            daily_request: None,
            dirty_since: None,
            last_save: at,
            error: None,
            requests: 0,
            dry_runs: 0,
        }
    }

    fn sent() -> u64 {
        CLIENT.with_borrow(|c| c.as_ref().map_or(0, |c| c.requests + c.dry_runs))
    }

    #[test]
    fn with_sharing_off_only_the_daily_count_goes_and_with_both_off_nothing_does() {
        let dir = Folder::new();
        CLIENT.set(Some(client(&dir)));
        assert!(daily_count() && !sharing());
        change(|c| c.record("app_launched", json!({"previous_session":"none"})));
        deliver();
        assert_eq!(sent(), 1);

        let dir = Folder::new();
        CLIENT.set(Some(client(&dir)));
        choose_daily(false);
        change(|c| c.record("app_launched", json!({"previous_session":"none"})));
        deliver();
        assert_eq!(sent(), 0);
        // The next launch and a new anonymous ID leave it off.
        CLIENT.set(Some(client(&dir)));
        change(|c| {
            c.client.reset_id(identity(), identity(), now());
            c.save(true, true);
        });
        deliver();
        assert_eq!((daily_count(), sent()), (false, 0));
        CLIENT.set(Some(client(&dir)));
        assert!(!daily_count());
        CLIENT.set(None);
    }

    #[test]
    fn private_windows_and_peeks_change_no_count_and_a_quick_tab_counts_once() {
        let dir = Folder::new();
        let mut c = client(&dir);
        let mut b = Browser::new(|raw, _| raw.to_owned(), bay_runtime::clock::now_ms);
        let page = |url: &str| NewTab {
            url: Some(url.into()),
            ..Default::default()
        };
        let w = b.create_window(CreateWindow::default());
        let tab = b.new_tab(&w, page("https://a.com")).unwrap();
        c.observe(&b);
        assert_eq!(c.opened, [0; 3]);

        let private = b.create_window(CreateWindow {
            incognito: true,
            ..Default::default()
        });
        b.new_tab(&private, page("https://b.com"));
        b.open_peek(&tab, "https://a.com/story", None, None)
            .unwrap();
        c.observe(&b);
        assert_eq!(c.opened, [0; 3]);

        let quick = b.new_tab(&w, page("https://c.com")).unwrap();
        b.close_tab(&quick);
        c.observe(&b);
        assert_eq!(c.opened, [1, 0, 0]);
    }
}
