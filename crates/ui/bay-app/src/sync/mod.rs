//! Sync in the app (sync/engine.ts startSync, service.ts): bay_sync_engine's thread given the store, the engine's
//! calls, the saved passwords and the network, all reached on the main thread; the watch that schedules a cycle after
//! an edit; the flush before quitting; and the harness's steps.
//!
//! A test instance (BAY_DATA_DIR) keeps its key in its data folder, can't use iCloud Drive, and reaches no relay but
//! one on this Mac named by BAY_SYNC_RELAY.

pub mod kit;
pub mod menu;

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use bay_core::sync::http::{
    DEFAULT_RELAY, HttpClient, HttpError, HttpRequest, HttpResponse, Relay,
};
use bay_runtime::dispatch;
use bay_state::Browser;
use bay_sync_engine::{
    BoostsWork, Folders, Host, SavedLogin, Setup, StoreWork, SyncHandle, SyncUi,
};
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use futures::channel::oneshot;
use futures::future::{Either, select};
use gpui::{App, Entity};
use serde_json::{Value, json};

use crate::app::{Shell, update_store};

/// Work sync's thread hands the main thread.
type MainWork = Box<dyn FnOnce(&Entity<Shell>, &mut App) + Send>;

/// How long quitting waits for sync to save (QUIT_DEADLINE_MS).
pub const QUIT_DEADLINE: Duration = Duration::from_secs(15);
/// The same when the system ends Bay (SIGTERM), within `bay_runtime::termination::DEADLINE`.
#[cfg(unix)]
pub const TERMINATION_DEADLINE: Duration = Duration::from_secs(2);
/// How often, at most, the store is looked at for edits sync carries.
const WATCH_EVERY: Duration = Duration::from_secs(1);

thread_local! {
    static REVISION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static HANDLE: RefCell<Option<SyncHandle>> = const { RefCell::new(None) };
}

#[cfg(feature = "harness")]
thread_local! {
    /// What the harness's last asynchronous step answered.
    static LAST: RefCell<Value> = const { RefCell::new(Value::Null) };
}

static DISPATCH: dispatch::DispatchEpoch = dispatch::DispatchEpoch::new();

fn on_main(
    main: &UnboundedSender<MainWork>,
    work: impl FnOnce(&Entity<Shell>, &mut App) + Send + 'static,
) -> bool {
    let Some(ticket) = DISPATCH.ticket() else {
        return false;
    };
    main.unbounded_send(Box::new(move |shell, cx| {
        if DISPATCH.accepts(ticket) {
            work(shell, cx);
        }
    }))
    .is_ok()
}

/// Sync's handle, once started.
pub fn handle() -> Option<SyncHandle> {
    HANDLE.with_borrow(Clone::clone)
}

/// What sync shows now (sync off before it started).
pub fn ui() -> SyncUi {
    handle().map(|h| h.ui()).unwrap_or_default()
}

/// Reads the current sync UI state without cloning it.
pub fn with_ui<R>(f: impl FnOnce(&SyncUi) -> R) -> Option<R> {
    HANDLE.with_borrow(|h| h.as_ref().map(|handle| handle.with_ui(f)))
}

pub fn revision() -> u64 {
    REVISION.get()
}

/// A test instance: its own data folder, or one kept in the background.
fn test_instance() -> bool {
    std::env::var_os("BAY_DATA_DIR").is_some() || std::env::var_os("BAY_BACKGROUND").is_some()
}

/// The relay sync may reach: Bay's, or in a test instance only one on this Mac (BAY_SYNC_RELAY), never Bay's.
pub fn relay_url() -> Option<String> {
    let chosen = std::env::var("BAY_SYNC_RELAY")
        .ok()
        .filter(|url| !url.is_empty());
    if !test_instance() {
        return Some(chosen.unwrap_or_else(|| DEFAULT_RELAY.to_owned()));
    }
    chosen.filter(|url| bay_sync_engine::is_local_relay(url))
}

struct AppHost {
    reading: Arc<bay_core::reading::ReadingProgress>,
    main: UnboundedSender<MainWork>,
    name: OnceLock<String>,
}

impl AppHost {
    fn on_main(&self, work: impl FnOnce(&Entity<Shell>, &mut App) + Send + 'static) -> bool {
        on_main(&self.main, work)
    }
}

/// Waits for an answer from the main thread; None once the app is going.
fn wait_for<T>(answer: &std::sync::mpsc::Receiver<T>) -> Option<T> {
    loop {
        match answer.recv_timeout(Duration::from_millis(50)) {
            Ok(value) => return Some(value),
            Err(RecvTimeoutError::Disconnected) => return None,
            Err(RecvTimeoutError::Timeout) if DISPATCH.going() => return None,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

impl Host for AppHost {
    fn snapshot_deferred(&self) {
        self.on_main(|_, _| crate::diagnostics::hit("sync_snapshots_deferred"));
    }

    fn reading_percent(&self, tab: &str, url: &str) -> i32 {
        self.reading.percent(tab, url, false, true)
    }

    fn on_store(&self, work: StoreWork) {
        self.on_main(move |shell, cx| update_store(shell, cx, work));
    }

    fn change_boosts(&self, work: BoostsWork) -> bool {
        let (answer, answered) = channel();
        if !self.on_main(move |_, cx| {
            let _ = answer.send(crate::library::sync_boosts(cx, work));
        }) {
            return false;
        }
        wait_for(&answered).unwrap_or(false)
    }

    fn engine(&self, name: &str, profile: &str, args: Value) -> Value {
        let (answer, answered) = channel();
        let (name, profile) = (name.to_owned(), profile.to_owned());
        let sent = self.on_main(move |shell, cx| {
            shell
                .read(cx)
                .engine
                .send(&name, &profile, args, move |value| {
                    let _ = answer.send(value);
                });
        });
        if !sent {
            return json!({ "error": "Bay is quitting" });
        }
        wait_for(&answered).unwrap_or_else(|| json!({ "error": "Bay is quitting" }))
    }

    fn logins(&self, profile: &str) -> Option<Vec<SavedLogin>> {
        let (tx, rx) = channel();
        let profile = profile.to_owned();
        if !self.on_main(move |_, _| {
            crate::platform::services::call(
                "sync.readPasswords",
                &json!({"profile": profile}),
                move |v| {
                    let _ = tx.send(v);
                },
            );
        }) {
            return None;
        }
        let answer = wait_for(&rx)?;
        let text = |v: &Value, key: &str| v[key].as_str().unwrap_or_default().to_owned();
        Some(
            answer
                .as_array()?
                .iter()
                .map(|v| SavedLogin {
                    origin: text(v, "origin"),
                    username: text(v, "username"),
                    password: text(v, "password"),
                    created: v["created"].as_f64().unwrap_or(0.) as i64,
                })
                .collect(),
        )
    }

    fn device_name(&self) -> String {
        self.name
            .get_or_init(bay_sync_engine::computer_name)
            .clone()
    }

    fn state_written(&self, bytes: u64) {
        self.on_main(move |_, _| crate::diagnostics::add("sync_state_bytes", bytes));
    }

    fn changed(&self) {
        self.on_main(|_, cx| {
            REVISION.set(REVISION.get().wrapping_add(1));
            cx.refresh_windows();
        });
    }

    fn going(&self) -> bool {
        DISPATCH.going()
    }
}

/// The relay's requests through the engine's network (bay_shell_request), bodies as base64.
struct EngineHttp {
    main: UnboundedSender<MainWork>,
}

#[async_trait::async_trait]
impl HttpClient for EngineHttp {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, HttpError> {
        use base64::Engine as _;
        let offline = |reason: &str| HttpError::Offline {
            reason: reason.into(),
        };
        let ticket = DISPATCH
            .ticket()
            .ok_or_else(|| offline("Bay is quitting"))?;
        let mut spec = json!({
            "url": request.url,
            "method": request.method,
            "headers": request.headers.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(),
            "binary": true,
        });
        let listing = request.method == "GET" && request.url.contains("/scopes/");
        let upload = (request.method == "PUT").then(|| request.body.as_ref().map_or(0, Vec::len));
        if let Some(body) = &request.body {
            spec["bodyBase64"] =
                Value::String(base64::engine::general_purpose::STANDARD.encode(body));
        }
        // A blocking recv here serialized all the uploads polled by buffer_unordered.
        let spec = spec.to_string();
        let quitting = DISPATCH
            .cancelled(ticket)
            .ok_or_else(|| offline("Bay is quitting"))?;
        let (answer, answered) = oneshot::channel();
        if !on_main(&self.main, move |_, _| {
            if DISPATCH.accepts(ticket) && !answer.is_canceled() {
                if listing {
                    crate::diagnostics::hit("sync_relay_scope_lists");
                }
                if let Some(bytes) = upload {
                    crate::diagnostics::hit("sync_relay_puts");
                    crate::diagnostics::add("sync_relay_put_bytes", bytes as u64);
                }
                crate::platform::net::request(&spec, move |reply| {
                    let _ = answer.send(reply);
                });
            }
        }) {
            return Err(offline("Bay is quitting"));
        }
        let reply = match select(answered, std::pin::pin!(quitting)).await {
            Either::Left((Ok(Some(reply)), _)) => reply,
            Either::Left(_) => return Err(offline("no answer")),
            Either::Right(_) => return Err(offline("Bay is quitting")),
        };
        let reply: Value = serde_json::from_str(&reply).map_err(|_| offline("no answer"))?;
        if reply.get("error").is_some() {
            return Err(offline("no answer"));
        }
        let body = reply
            .get("bodyBase64")
            .and_then(Value::as_str)
            .and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok())
            .unwrap_or_default();
        let mut response = HttpResponse::new(
            reply.get("status").and_then(Value::as_u64).unwrap_or(0) as u16,
            body,
        );
        if let Some(headers) = reply.get("headers").and_then(Value::as_object) {
            response.headers = headers
                .iter()
                .filter_map(|(k, v)| Some((k.to_lowercase(), v.as_str()?.to_owned())))
                .collect();
        }
        Ok(response)
    }
}

/// Compact fingerprint of the store fields sync carries, computed without cloning or serializing.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Watched {
    bookmarks_rev: u64,
    hash: u64,
}

fn hash_json_value(h: &mut impl Hasher, value: &Value) {
    match value {
        Value::Null => 0u8.hash(h),
        Value::Bool(b) => {
            1u8.hash(h);
            b.hash(h);
        }
        Value::Number(n) => {
            2u8.hash(h);
            if let Some(i) = n.as_i64() {
                0u8.hash(h);
                i.hash(h);
            } else if let Some(u) = n.as_u64() {
                1u8.hash(h);
                u.hash(h);
            } else if let Some(f) = n.as_f64() {
                2u8.hash(h);
                f.to_bits().hash(h);
            }
        }
        Value::String(s) => {
            3u8.hash(h);
            s.hash(h);
        }
        Value::Array(items) => {
            4u8.hash(h);
            items.len().hash(h);
            for item in items {
                hash_json_value(h, item);
            }
        }
        Value::Object(map) => {
            5u8.hash(h);
            map.len().hash(h);
            for (k, v) in map {
                k.hash(h);
                hash_json_value(h, v);
            }
        }
    }
}

fn watched(b: &Browser) -> Watched {
    let mut h = DefaultHasher::new();

    // Bookmark readiness (order-independent over HashSet).
    0u8.hash(&mut h);
    b.bookmarks_ready.len().hash(&mut h);
    let mut ready_xor = 0u64;
    for id in &b.bookmarks_ready {
        let mut sh = DefaultHasher::new();
        id.hash(&mut sh);
        ready_xor ^= sh.finish();
    }
    ready_xor.hash(&mut h);

    // Synced settings + external link rules.
    1u8.hash(&mut h);
    for name in bay_sync_engine::adapters::SYNCED_SETTINGS {
        hash_json_value(&mut h, b.settings.value(name).unwrap_or(&Value::Null));
    }
    hash_json_value(
        &mut h,
        b.settings
            .value("externalLinkRules")
            .unwrap_or(&Value::Null),
    );

    // Spaces in display order.
    2u8.hash(&mut h);
    b.space_order.len().hash(&mut h);
    for id in &b.space_order {
        if let Some(s) = b.spaces.get(id) {
            (id, &s.name, &s.color, &s.icon, s.folded).hash(&mut h);
        }
    }

    // Pinned tab order per space (affects PinnedAdapter fractional positions).
    3u8.hash(&mut h);
    for id in &b.space_order {
        if bay_state::store::is_incognito_space(id) {
            continue;
        }
        id.hash(&mut h);
        let key = b.space_list_key(id);
        let mut count = 0usize;
        for tid in b.list_ids(&key) {
            if b.tabs.get(tid).is_some_and(|t| t.pinned || t.is_row()) {
                tid.hash(&mut h);
                count += 1;
            }
        }
        count.hash(&mut h);
    }

    // Pinned groups only (unpinned groups and UI-only fields like collapsed are not synced).
    4u8.hash(&mut h);
    let mut pinned_groups = 0usize;
    for (id, g) in &b.groups {
        if !g.pinned {
            continue;
        }
        pinned_groups += 1;
        (id, &g.space_id, &g.name, &g.icon, &g.color, &g.tab_ids).hash(&mut h);
    }
    pinned_groups.hash(&mut h);

    // Synced fields of non-private tabs (skips favicons, zoom, muted, live/engine/extra metadata).
    5u8.hash(&mut h);
    let mut synced_tabs = 0usize;
    for (id, t) in &b.tabs {
        if bay_state::store::is_incognito_space(&t.space_id)
            || b.windows.get(&t.window_id).is_some_and(|w| w.incognito)
        {
            continue;
        }
        synced_tabs += 1;
        (
            id,
            &t.space_id,
            &t.url,
            &t.title,
            &t.custom_title,
            &t.custom_icon,
            t.pinned,
            t.pinned_row,
        )
            .hash(&mut h);
        (
            &t.folder_id,
            &t.pinned_url,
            t.favorite_order,
            t.window_id.is_empty(),
            t.unloaded,
            &t.peek_of,
            t.last_active_at.0.to_bits(),
        )
            .hash(&mut h);
    }
    synced_tabs.hash(&mut h);

    // Pinned folders (skips collapsed and extra).
    6u8.hash(&mut h);
    b.pinned_folders.len().hash(&mut h);
    for (id, f) in &b.pinned_folders {
        (
            id,
            &f.space_id,
            &f.name,
            &f.icon,
            &f.parent_id,
            &f.before_id,
            f.created_at.0.to_bits(),
        )
            .hash(&mut h);
    }

    // Local file pins (skips expanded and extra).
    7u8.hash(&mut h);
    b.local_files.len().hash(&mut h);
    for (id, p) in &b.local_files {
        (
            id,
            &p.space_id,
            &p.path,
            &p.name,
            &p.kind,
            p.created_at.0.to_bits(),
            p.order.0.to_bits(),
        )
            .hash(&mut h);
    }

    Watched {
        bookmarks_rev: b.bookmarks.rev(),
        hash: h.finish(),
    }
}

/// Starts sync: its thread, the main thread's side of it, and the watch on the store.
pub fn start(shell: &Entity<Shell>, cx: &mut App) {
    let Some(dir) = crate::app::data_dir() else {
        return;
    };
    let (main, mut work) = unbounded::<MainWork>();
    let host = Arc::new(AppHost {
        reading: shell.read(cx).reading.clone(),
        main: main.clone(),
        name: OnceLock::new(),
    });
    let relay = relay_url().map(|url| Relay::new(url, Arc::new(EngineHttp { main })));
    let setup = Setup {
        dir,
        folders: Folders::for_process(),
        keys: Arc::new(bay_secrets::Secrets::for_process()),
        relay,
    };
    let handle = bay_sync_engine::start(host, setup);
    HANDLE.with_borrow_mut(|slot| *slot = Some(handle.clone()));
    let for_work = shell.clone();
    cx.spawn(async move |cx| {
        while let Some(job) = work.next().await {
            cx.update(|cx| job(&for_work, cx));
        }
    })
    .detach();
    watch(shell, handle, cx);
}

/// The watch on the store: after its revision moves, at most once a second, what sync carries is compared with the
/// last look, and a difference schedules a cycle. With sync off nothing is looked at (a cycle carries everything once
/// it's on), and an idle store wakes nothing.
fn watch(shell: &Entity<Shell>, handle: SyncHandle, cx: &mut App) {
    // The single sender has one reserved slot. During the debounce interval
    // the latest store snapshot covers every additional revision.
    let (mut kick, mut kicked) = futures::channel::mpsc::channel::<()>(0);
    let mut seen = shell.read(cx).revision();
    let observe_handle = handle.clone();
    cx.observe(shell, move |shell, cx| {
        let revision = shell.read(cx).revision();
        if revision != seen {
            seen = revision;
            // With sync off, avoid waking the async task and arming a 1s timer on every store edit.
            if observe_handle.is_enabled() {
                let _ = kick.try_send(());
            }
        }
    })
    .detach();
    let shell = shell.clone();
    cx.spawn(async move |cx| {
        let mut last: Option<Watched> = None;
        while kicked.next().await.is_some() {
            cx.background_executor().timer(WATCH_EVERY).await;
            let _ = kicked.try_recv();
            let now = cx.update(|cx| handle.is_enabled().then(|| watched(&shell.read(cx).store)));
            // The first look once sync is on can't tell what changed: a cycle soon is the safe answer.
            if let Some(now) = &now
                && last.as_ref() != Some(now)
            {
                handle.edited();
            }
            last = now;
        }
    })
    .detach();
}

/// Before Bay quits: sync stops waiting on the app, finishes what it's doing and saves everything (prepareSyncForQuit).
pub fn prepare_quit(deadline: Duration) {
    DISPATCH.prepare_quit();
    let Some(handle) = handle() else {
        return;
    };
    let answer = handle.prepare_quit();
    let (done, finished) = channel();
    std::thread::spawn(move || {
        let _ = done.send(futures::executor::block_on(answer));
    });
    match finished.recv_timeout(deadline) {
        Ok(Ok(Ok(()))) => {}
        Ok(Ok(Err(error))) => eprintln!("bay: sync couldn't save before quitting: {error}"),
        _ => eprintln!("bay: sync couldn't finish saving before quitting"),
    }
}

/// A beforeunload denial resumes the existing worker and its store watch.
pub fn resume_after_quit() {
    DISPATCH.resume();
    if let Some(handle) = handle() {
        handle.resume_after_quit();
    }
}

/// The host has committed to shutdown; no later cancellation can resume work.
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub fn stop() {
    DISPATCH.prepare_quit();
    if let Some(handle) = HANDLE.with_borrow_mut(Option::take) {
        handle.close();
    }
}

/// Runs `then` on the main thread with a request's answer.
pub fn when<T: Send + 'static>(
    answer: futures::channel::oneshot::Receiver<T>,
    cx: &mut App,
    then: impl FnOnce(T, &mut App) + 'static,
) {
    cx.spawn(async move |cx| {
        if let Ok(value) = answer.await {
            cx.update(|cx| then(value, cx));
        }
    })
    .detach();
}

/// The folder sync uses or would: the one chosen, else the default.
pub fn folder_info() -> bay_sync_engine::FolderInfo {
    Folders::for_process().info(ui().folder.as_deref())
}

#[cfg(feature = "harness")]
fn ui_json(ui: &SyncUi) -> Value {
    json!({
        "status": format!("{:?}", ui.status).to_lowercase(),
        "enabled": ui.enabled,
        "folder": ui.folder,
        "types": ui.types,
        "profiles": ui.profiles,
        "lastSyncedAt": ui.last_synced_at,
        "error": ui.error,
        "pending": ui.pending,
        "devices": ui.devices.iter().map(|d| json!({"id": d.id, "name": d.name, "lastSeen": d.last_seen, "current": d.current})).collect::<Vec<_>>(),
        "remoteTabs": ui.remote_tabs.iter().map(|(space, devices)| (space.clone(), json!(devices.iter().map(|d| json!({"deviceId": d.device_id, "name": d.name, "tabs": d.tabs.iter().map(|t| json!({"url": t.url, "title": t.title})).collect::<Vec<_>>()})).collect::<Vec<_>>()))).collect::<serde_json::Map<_, _>>(),
        "remoteProfiles": ui.remote_profiles.iter().map(|p| json!({"syncId": p.sync_id, "name": p.name, "color": p.color, "icon": p.icon})).collect::<Vec<_>>(),
        "relay": ui.relay,
        "relayAvailable": ui.relay_available,
    })
}

#[cfg(feature = "harness")]
fn remember(value: Value) {
    LAST.with_borrow_mut(|last| *last = value);
}

#[cfg(feature = "harness")]
pub fn describe() -> Value {
    let info = folder_info();
    json!({
        "ui": ui_json(&ui()),
        "folder": {"path": info.path, "isDefault": info.is_default, "exists": info.exists, "hasSyncData": info.has_sync_data},
        "last": LAST.with_borrow(Clone::clone),
    })
}

/// The harness reads the current state with describe before deferring a step. A later read shows its answer.
#[cfg(feature = "harness")]
pub fn dev(command: &Value, shell: &Entity<Shell>, cx: &mut App) -> Result<Value, String> {
    let handle = handle().ok_or("sync is off")?;
    let s = |k: &str| command.get(k).and_then(Value::as_str).map(str::to_owned);
    let on = command.get("on").and_then(Value::as_bool).unwrap_or(true);
    match s("do").as_deref() {
        None => {}
        Some("turnOn") => {
            let folder = s("folder").unwrap_or_else(|| folder_info().path);
            remember(Value::Null);
            when(handle.turn_on(&folder), cx, |r, _| {
                remember(json!({ "turnOn": r.err().unwrap_or_else(|| "ok".into()) }));
            });
        }
        Some("phrase") => {
            let folder = s("folder").unwrap_or_else(|| folder_info().path);
            let text = s("text").unwrap_or_default();
            remember(Value::Null);
            when(handle.enter_phrase(&folder, &text), cx, |r, _| {
                let error = bay_sync_engine::ui::phrase_error(&r);
                remember(json!({ "phrase": error.unwrap_or_else(|| "ok".into()) }));
            });
        }
        Some("words") => {
            when(handle.recovery_words(), cx, |words, _| {
                remember(json!({ "words": words }));
            });
        }
        Some("now") => {
            remember(Value::Null);
            when(handle.sync_now(), cx, |(), _| {
                remember(json!({ "now": "done" }))
            });
        }
        Some("stop") => {
            let delete = command.get("deleteData").and_then(Value::as_bool) == Some(true);
            remember(Value::Null);
            when(handle.stop(delete), cx, |(), _| {
                remember(json!({ "stop": "done" }))
            });
        }
        Some("type") => handle.set_type(&s("kind").unwrap_or_default(), on),
        Some("space") => handle.set_profile(&s("space").unwrap_or_default(), on),
        Some("relay") => handle.set_relay(on),
        Some("folder") => handle.set_folder(&s("path").unwrap_or_default()),
        Some("addRemote") => {
            when(
                handle.add_remote_profile(&s("syncId").unwrap_or_default()),
                cx,
                |id, _| {
                    remember(json!({ "addRemote": id }));
                },
            );
        }
        Some("findPhone") => {
            let code = bay_sync_engine::normalize_code(&s("code").unwrap_or_default());
            when(handle.find_phone(&code), cx, |found, _| {
                remember(match found {
                    Ok(digits) => json!({ "digits": digits }),
                    Err(problem) => {
                        json!({ "problem": bay_sync_engine::ui::phone_problem(problem) })
                    }
                });
            });
        }
        Some("letIn") => when(handle.let_phone_in(), cx, |ok, _| {
            remember(json!({ "letIn": ok }))
        }),
        // Copies go to BAY_DEV_CLIPBOARD's file in a check, never the clipboard.
        Some("copyWords") if std::env::var_os("BAY_DEV_CLIPBOARD").is_some() => {
            kit::copy_words(cx);
        }
        Some("copyKit") if std::env::var_os("BAY_DEV_CLIPBOARD").is_some() => kit::copy_kit(cx),
        Some("saveKit") => {
            let path = std::path::PathBuf::from(s("path").ok_or("a path is needed")?);
            let text = s("format").as_deref() == Some("text");
            kit::save_to(path, text, cx);
        }
        Some("sheet") => {
            crate::settings_host::sync::open_sheet(shell, &s("sheet").unwrap_or_default(), cx);
        }
        Some("sheetProbe" | "sheetInput") if test_instance() => {
            remember(crate::settings_host::sync::check_sheet(
                s("text").as_deref(),
                cx,
            ));
        }
        Some("menu") => {
            let space = s("space").unwrap_or_else(|| "default".into());
            let menu = shell
                .read(cx)
                .store
                .windows
                .values()
                .find(|w| w.space_id == space && !w.incognito)
                .and_then(|w| menu::for_window(shell, &w.id, cx));
            return Ok(menu.map_or(Value::Null, |m| menu_json(&m)));
        }
        Some(other) => return Err(format!("unknown sync step {other}")),
    }
    Ok(json!({ "ok": true }))
}

#[cfg(feature = "harness")]
fn menu_json(line: &bay_widgets::MenuItem) -> Value {
    json!({
        "id": line.id,
        "title": line.title,
        "enabled": line.enabled,
        "children": line.children.iter().flatten().map(menu_json).collect::<Vec<_>>(),
    })
}
