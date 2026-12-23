//! Detached per-session `bay browse` background daemon (`bay __browse-daemon`).
//!
//! Reads JSON bootstrap config exclusively from stdin, acquires an exclusive `flock` on
//! `<data-dir>/Browse/<key>.lock`, binds a relative owner-only Unix socket (immune to 104-byte
//! `sun_path` limits) or authenticated loopback TCP socket on Windows, serializes commands per
//! session, cancels immediately on client EOF (Ctrl-C) with bounded input release, drops idle
//! CDP after 30s, and exits after 1h idle.

use std::fs::File;
use std::io::Read;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{Mutex, Notify};

use super::act::{
    browse_here, clone_tab, confirmed_check, confirmed_click, confirmed_fill, confirmed_select,
    drag_and_drop, edit_cell, fill_otp,
};
use super::batch::execute_batch;
use super::cdp::{BrowseError, WarmCdp};
use super::debug::{
    cmd_a11y, cmd_console, cmd_diff, cmd_issues, cmd_network, cmd_pdf, cmd_perf, cmd_raw_cdp,
    cmd_styles, cmd_vitals, cmd_webmcp,
};
use super::flows::{SavedFlow, delete_flow, list_flows, run_flow, save_flow};
use super::read::{cmd_form, cmd_links, cmd_query, cmd_read, cmd_read_urls};
use super::snapshot::{SnapshotOptions, capture_snapshot};
use super::state::SessionState;
use super::{DAEMON_PROTOCOL, DaemonConfig, ensure_private_browse_dir};

struct DaemonCore {
    cdp: WarmCdp,
    state: SessionState,
    data_dir: Option<String>,
    last_activity: Instant,
    stop_requested: bool,
    /// What clients look for to connect; gone as soon as the daemon stops taking commands.
    listen_path: PathBuf,
}

impl DaemonCore {
    fn stop_listening(&mut self) {
        self.stop_requested = true;
        let _ = std::fs::remove_file(&self.listen_path);
    }
}

/// Entrypoint for `bay __browse-daemon` (invoked detached by `BrowseClient`).
pub fn run_daemon_entrypoint() -> i32 {
    let mut stdin_buf = String::new();
    if let Err(err) = std::io::stdin().read_to_string(&mut stdin_buf) {
        eprintln!("bay __browse-daemon: couldn't read stdin config: {err}");
        return 2;
    }
    let config: DaemonConfig = match serde_json::from_str(&stdin_buf) {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!("bay __browse-daemon: invalid config JSON: {err}");
            return 2;
        }
    };
    if config.protocol != DAEMON_PROTOCOL {
        eprintln!(
            "bay __browse-daemon: unsupported protocol {}",
            config.protocol
        );
        return 2;
    }
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return 1;
    };
    match rt.block_on(serve_daemon(config)) {
        Ok(()) => 0,
        Err(err) => {
            eprintln!("bay __browse-daemon: {err}");
            1
        }
    }
}

/// The socket (or on Windows the endpoint file) that says a session's daemon is up.
fn listen_path(config: &DaemonConfig) -> PathBuf {
    let extension = if cfg!(windows) { "endpoint" } else { "sock" };
    config
        .browse_dir
        .join(format!("{}.{extension}", config.key))
}

/// Runs the browse daemon until `stop`, idle exit timeout, or fatal socket error.
pub async fn serve_daemon(config: DaemonConfig) -> Result<(), String> {
    ensure_private_browse_dir(&config.browse_dir)?;

    let lock_path = config.browse_dir.join(format!("{}.lock", config.key));
    let _lock_file = wait_for_lock(&lock_path).await?;

    let core = Arc::new(Mutex::new(DaemonCore {
        cdp: WarmCdp::new(config.clone()),
        state: SessionState::new(config.session.clone(), config.browse_dir.clone()),
        data_dir: config.data_dir.clone(),
        last_activity: Instant::now(),
        stop_requested: false,
        listen_path: listen_path(&config),
    }));
    let shutdown = Arc::new(Notify::new());

    // Idle watcher: drops CDP after `idle_cdp_drop_secs` and exits daemon after `idle_exit_secs`.
    let watcher_core = core.clone();
    let watcher_shutdown = shutdown.clone();
    let idle_drop = Duration::from_secs(config.idle_cdp_drop_secs.max(1));
    let idle_exit = Duration::from_secs(config.idle_exit_secs.max(2));
    let tick_interval = Duration::from_millis((config.idle_cdp_drop_secs.min(5) * 200).max(100));
    let watcher = tokio::spawn(async move {
        loop {
            tokio::time::sleep(tick_interval).await;
            let mut guard = watcher_core.lock().await;
            if guard.stop_requested {
                watcher_shutdown.notify_waiters();
                break;
            }
            let idle = guard.last_activity.elapsed();
            if idle >= idle_drop && guard.cdp.is_connected() {
                let DaemonCore { cdp, state, .. } = &mut *guard;
                cdp.disconnect_for_idle(state).await;
            }
            if idle >= idle_exit {
                let DaemonCore { cdp, state, .. } = &mut *guard;
                cdp.close(state).await;
                guard.stop_listening();
                watcher_shutdown.notify_waiters();
                break;
            }
        }
    });

    let serve_result = serve_platform_listener(&config, core.clone(), shutdown.clone()).await;

    watcher.abort();
    {
        let mut guard = core.lock().await;
        let DaemonCore { cdp, state, .. } = &mut *guard;
        cdp.close(state).await;
    }
    let _ = std::fs::remove_file(&lock_path);
    serve_result
}

#[cfg(unix)]
async fn serve_platform_listener(
    config: &DaemonConfig,
    core: Arc<Mutex<DaemonCore>>,
    shutdown: Arc<Notify>,
) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::Mutex as StdMutex;
    use tokio::net::UnixListener;

    static BIND_CWD_LOCK: StdMutex<()> = StdMutex::new(());

    // Bind via relative path inside the 0700 browse dir (immune to macOS 104-byte sun_path limit),
    // restoring the previous cwd under a mutex so concurrent in-process test daemons never collide.
    let sock_name = format!("{}.sock", config.key);
    let sock_abs = listen_path(config);
    let _ = std::fs::remove_file(&sock_abs);

    let listener = {
        let _guard = BIND_CWD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev_cwd = std::env::current_dir().ok();
        std::env::set_current_dir(&config.browse_dir)
            .map_err(|e| format!("couldn't chdir into {}: {e}", config.browse_dir.display()))?;
        let bound = UnixListener::bind(&sock_name);
        if bound.is_ok() {
            let _ = std::fs::set_permissions(&sock_name, std::fs::Permissions::from_mode(0o600));
        }
        if let Some(prev) = prev_cwd {
            let _ = std::env::set_current_dir(prev);
        }
        bound.map_err(|e| format!("couldn't bind {}: {e}", sock_abs.display()))?
    };

    loop {
        tokio::select! {
            biased;
            () = shutdown.notified() => break,
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, _)) => {
                        let (reader, writer) = stream.into_split();
                        handle_connection(reader, writer, None, core.clone(), shutdown.clone()).await;
                        if core.lock().await.stop_requested {
                            break;
                        }
                    }
                    Err(err) => {
                        let _ = std::fs::remove_file(&sock_abs);
                        return Err(format!("accept failed: {err}"));
                    }
                }
            }
        }
    }

    Ok(())
}

#[cfg(windows)]
async fn serve_platform_listener(
    config: &DaemonConfig,
    core: Arc<Mutex<DaemonCore>>,
    shutdown: Arc<Notify>,
) -> Result<(), String> {
    use tokio::net::TcpListener;

    let mut token_bytes = [0u8; 32];
    getrandom::fill(&mut token_bytes).map_err(|e| format!("rng failed: {e}"))?;
    let token: String = token_bytes.iter().map(|b| format!("{b:02x}")).collect();

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("couldn't bind loopback socket: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("local_addr failed: {e}"))?
        .port();

    let ep_path = listen_path(config);
    let tmp = config
        .browse_dir
        .join(format!(".{}.endpoint.tmp", config.key));
    std::fs::write(&tmp, json!({ "port": port, "token": token }).to_string())
        .and_then(|()| std::fs::rename(&tmp, &ep_path))
        .map_err(|e| format!("couldn't write endpoint file: {e}"))?;

    loop {
        tokio::select! {
            biased;
            () = shutdown.notified() => break,
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, _)) => {
                        let (reader, writer) = stream.into_split();
                        handle_connection(
                            reader,
                            writer,
                            Some(token.clone()),
                            core.clone(),
                            shutdown.clone(),
                        ).await;
                        if core.lock().await.stop_requested {
                            break;
                        }
                    }
                    Err(err) => {
                        let _ = std::fs::remove_file(&ep_path);
                        return Err(format!("accept failed: {err}"));
                    }
                }
            }
        }
    }

    Ok(())
}

async fn handle_connection<R, W>(
    reader: R,
    mut writer: W,
    expected_token: Option<String>,
    core: Arc<Mutex<DaemonCore>>,
    shutdown: Arc<Notify>,
) where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut lines = BufReader::new(reader);
    if let Some(token) = expected_token {
        let mut auth = String::new();
        if lines.read_line(&mut auth).await.unwrap_or(0) == 0 {
            return;
        }
        if auth.trim_end() != format!("AUTH {token}") {
            return;
        }
    }

    let mut req_line = String::new();
    match lines.read_line(&mut req_line).await {
        Ok(0) | Err(_) => return,
        Ok(_) => {}
    }

    let parsed: Value = match serde_json::from_str(&req_line) {
        Ok(v) => v,
        Err(err) => {
            let _ = write_reply(
                &mut writer,
                json!({ "id": 0, "error": { "code": "bad_request", "message": format!("invalid JSON: {err}") } }),
            )
            .await;
            return;
        }
    };

    let id = parsed.get("id").cloned().unwrap_or(json!(0));
    let cmd = parsed
        .get("cmd")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let params = parsed.get("params").cloned().unwrap_or_else(|| json!({}));

    // Execute command while concurrently monitoring the client stream for EOF (Ctrl-C cancellation).
    let mut eof_buf = [0u8; 16];
    let exec_result = {
        let mut guard = core.lock().await;
        guard.last_activity = Instant::now();
        if cmd == "stop" {
            guard.stop_listening();
            let DaemonCore { cdp, state, .. } = &mut *guard;
            cdp.close(state).await;
            shutdown.notify_waiters();
            Ok(json!({ "stopped": true }))
        } else {
            let outcome = {
                let fut = execute_command(&mut guard, &cmd, &params);
                tokio::pin!(fut);
                tokio::select! {
                    biased;
                    res = &mut fut => Some(res),
                    read_res = tokio::io::AsyncReadExt::read(&mut lines, &mut eof_buf) => {
                        let _ = read_res;
                        None
                    }
                }
            };
            match outcome {
                Some(res) => {
                    guard.last_activity = Instant::now();
                    guard.state.commands_served += 1;
                    res
                }
                None => {
                    // Client disconnected (Ctrl-C): future is dropped, release held inputs cleanly!
                    let DaemonCore { cdp, state, .. } = &mut *guard;
                    cdp.release_held_inputs(state).await;
                    guard.last_activity = Instant::now();
                    return;
                }
            }
        }
    };

    let reply = match exec_result {
        Ok(result) => json!({ "id": id, "result": result }),
        Err(err) => json!({
            "id": id,
            "error": { "code": err.code, "message": err.message }
        }),
    };
    let _ = write_reply(&mut writer, reply).await;
}

async fn write_reply<W: AsyncWrite + Unpin>(writer: &mut W, value: Value) -> std::io::Result<()> {
    let mut line = serde_json::to_string(&value).unwrap_or_else(|_| "{}".into());
    line.push('\n');
    writer.write_all(line.as_bytes()).await?;
    writer.flush().await
}

async fn execute_command(
    core: &mut DaemonCore,
    cmd: &str,
    params: &Value,
) -> Result<Value, BrowseError> {
    let DaemonCore {
        cdp,
        state,
        data_dir,
        ..
    } = core;
    let data_dir_opt = data_dir.as_deref();

    match cmd {
        "status" => Ok(state.status_json()),
        "tabs" => {
            let targets = cdp.list_page_targets(state).await?;
            let list: Vec<Value> = targets
                .into_iter()
                .map(|t| {
                    let tid = t.get("targetId").and_then(Value::as_str).unwrap_or("");
                    json!({
                        "targetId": tid,
                        "url": t.get("url").and_then(Value::as_str).unwrap_or(""),
                        "title": t.get("title").and_then(Value::as_str).unwrap_or(""),
                        "active": state.current_target_id.as_deref() == Some(tid),
                        "attached": state.attached.contains_key(tid),
                        "owned": state.owned_targets.contains(tid),
                    })
                })
                .collect();
            Ok(json!({ "tabs": list, "currentTargetId": state.current_target_id }))
        }
        "use" => {
            let tid = req_str(params, "targetId")?.to_owned();
            let _ = cdp.ensure_attached(state, &tid, false).await?;
            state.current_target_id = Some(tid.clone());
            Ok(json!({ "targetId": tid }))
        }
        "open" => {
            let url = str_opt(params, "url").unwrap_or("about:blank");
            let reply = cdp
                .cdp_call(
                    state,
                    "Target.createTarget",
                    &json!({ "url": url }),
                    None,
                    true,
                    15_000,
                )
                .await?;
            let tid = reply
                .get("targetId")
                .and_then(Value::as_str)
                .ok_or_else(|| BrowseError::failed("Target.createTarget returned no targetId"))?
                .to_owned();
            let _ = cdp.ensure_attached(state, &tid, true).await?;
            state.current_target_id = Some(tid.clone());
            state.record_owned_tab(&tid, None, url);
            apply_optional_tab_flags(cdp, state, &tid, params).await?;
            Ok(json!({ "targetId": tid, "url": url }))
        }
        "goto" => {
            let url = req_str(params, "url")?;
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            let session = cdp.ensure_attached(state, &tid, true).await?;
            apply_optional_tab_flags(cdp, state, &tid, params).await?;
            let nav = cdp
                .cdp_call(
                    state,
                    "Page.navigate",
                    &json!({ "url": url }),
                    Some(&session),
                    true,
                    30_000,
                )
                .await?;
            if let Some(tab) = state.attached.get_mut(&tid) {
                tab.leave_page();
            }
            Ok(json!({
                "targetId": tid,
                "url": url,
                "frameId": nav.get("frameId"),
                "loaderId": nav.get("loaderId"),
            }))
        }
        "close" => {
            if params
                .get("allOwned")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                let owned: Vec<String> = state.owned_targets.iter().cloned().collect();
                let mut closed = Vec::new();
                for tid in owned {
                    let _ = cdp
                        .cdp_call(
                            state,
                            "Target.closeTarget",
                            &json!({ "targetId": tid }),
                            None,
                            true,
                            5_000,
                        )
                        .await;
                    state.attached.remove(&tid);
                    state.remove_owned_tab(&tid);
                    if state.current_target_id.as_deref() == Some(tid.as_str()) {
                        state.current_target_id = None;
                    }
                    closed.push(tid);
                }
                return Ok(json!({ "closed": closed }));
            }
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            let _ = cdp
                .cdp_call(
                    state,
                    "Target.closeTarget",
                    &json!({ "targetId": tid }),
                    None,
                    true,
                    10_000,
                )
                .await?;
            state.attached.remove(&tid);
            state.remove_owned_tab(&tid);
            if state.current_target_id.as_deref() == Some(tid.as_str()) {
                state.current_target_id = None;
            }
            Ok(json!({ "closed": [tid] }))
        }
        "get" => cmd_get(cdp, state, params).await,
        "eval" => cmd_eval(cdp, state, params).await,
        "snapshot" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            let opts = SnapshotOptions::from_params(params);
            capture_snapshot(cdp, state, &tid, &opts, data_dir_opt).await
        }
        "find" => {
            let query = req_str(params, "query")?;
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            let mut opts = SnapshotOptions::from_params(params);
            opts.find_query = Some(query.to_owned());
            capture_snapshot(cdp, state, &tid, &opts, data_dir_opt).await
        }
        "here" => browse_here(cdp, state, params, data_dir_opt).await,
        "clone" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            clone_tab(cdp, state, &tid).await
        }
        "click" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            let include_changes = params
                .get("changes")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            confirmed_click(cdp, state, &tid, params, include_changes, data_dir_opt).await
        }
        "fill" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            let locator = req_str(params, "selector")?;
            let value = params
                .get("value")
                .and_then(Value::as_str)
                .ok_or_else(|| BrowseError::bad_request("fill requires value."))?;
            let include_changes = params
                .get("changes")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            confirmed_fill(
                cdp,
                state,
                &tid,
                locator,
                value,
                include_changes,
                data_dir_opt,
            )
            .await
        }
        "select" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            let locator = req_str(params, "selector")?;
            let value = req_str(params, "value")?;
            let include_changes = params
                .get("changes")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            confirmed_select(
                cdp,
                state,
                &tid,
                locator,
                value,
                include_changes,
                data_dir_opt,
            )
            .await
        }
        "check" | "uncheck" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            let locator = req_str(params, "selector")?;
            let include_changes = params
                .get("changes")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            confirmed_check(
                cdp,
                state,
                &tid,
                locator,
                cmd == "check",
                include_changes,
                data_dir_opt,
            )
            .await
        }
        "fill-otp" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            let code = req_str(params, "code")?;
            fill_otp(cdp, state, &tid, code, str_opt(params, "scope")).await
        }
        "edit-cell" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            let locator = req_str(params, "selector")?;
            let value = params
                .get("value")
                .and_then(Value::as_str)
                .ok_or_else(|| BrowseError::bad_request("edit-cell requires value."))?;
            edit_cell(cdp, state, &tid, locator, value).await
        }
        "drag" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            let from = req_str(params, "from")?;
            let to = req_str(params, "to")?;
            drag_and_drop(cdp, state, &tid, from, to).await
        }
        "batch" => execute_batch(cdp, state, params, data_dir_opt).await,
        "read" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            cmd_read(cdp, state, &tid, params).await
        }
        "read-urls" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            cmd_read_urls(cdp, state, &tid, params).await
        }
        "query" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            cmd_query(cdp, state, &tid, params).await
        }
        "form" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            cmd_form(cdp, state, &tid).await
        }
        "links" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            cmd_links(cdp, state, &tid).await
        }
        "flow.list" => Ok(list_flows(data_dir_opt)),
        "flow.save" => {
            let flow_val = params
                .get("flow")
                .ok_or_else(|| BrowseError::bad_request("flow.save requires a 'flow' object."))?;
            let flow: SavedFlow = serde_json::from_value(flow_val.clone())
                .map_err(|e| BrowseError::bad_request(format!("invalid flow definition: {e}")))?;
            let path = save_flow(data_dir_opt, &flow)?;
            Ok(json!({ "saved": flow.name, "path": path.to_string_lossy() }))
        }
        "flow.delete" => {
            let name = req_str(params, "name")?;
            delete_flow(data_dir_opt, name)
        }
        "flow.run" | "flow.heal" => {
            let name = req_str(params, "name")?;
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            let vars = params
                .get("vars")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            run_flow(
                cdp,
                state,
                &tid,
                data_dir_opt,
                name,
                &vars,
                cmd == "flow.heal",
            )
            .await
        }
        "console" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            cmd_console(cdp, state, &tid, params).await
        }
        "errors" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            let mut p = params.clone();
            if let Some(obj) = p.as_object_mut() {
                obj.insert("errorsOnly".into(), json!(true));
            }
            cmd_console(cdp, state, &tid, &p).await
        }
        "issues" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            cmd_issues(cdp, state, &tid, params).await
        }
        "styles" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            cmd_styles(cdp, state, &tid, params).await
        }
        "vitals" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            cmd_vitals(cdp, state, &tid).await
        }
        "perf" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            cmd_perf(cdp, state, &tid).await
        }
        "a11y" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            cmd_a11y(cdp, state, &tid).await
        }
        "network" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            cmd_network(cdp, state, &tid, params).await
        }
        "diff" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            cmd_diff(cdp, state, &tid, data_dir_opt).await
        }
        "pdf" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            cmd_pdf(cdp, state, &tid, params).await
        }
        "cdp" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            cmd_raw_cdp(cdp, state, &tid, params).await
        }
        "tools" | "tool" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            cmd_webmcp(cdp, state, &tid, params).await
        }
        "type" => cmd_type(cdp, state, params).await,
        "press" => cmd_press(cdp, state, params).await,
        "hover" => cmd_hover(cdp, state, params).await,
        "scroll" => cmd_scroll(cdp, state, params).await,
        "wait" => cmd_wait(cdp, state, params).await,
        "back" => cmd_history_step(cdp, state, params, -1).await,
        "forward" => cmd_history_step(cdp, state, params, 1).await,
        "reload" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            let session = cdp.ensure_attached(state, &tid, true).await?;
            let ignore_cache = params
                .get("ignoreCache")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let _ = cdp
                .cdp_call(
                    state,
                    "Page.reload",
                    &json!({ "ignoreCache": ignore_cache }),
                    Some(&session),
                    true,
                    15_000,
                )
                .await?;
            if let Some(tab) = state.attached.get_mut(&tid) {
                tab.leave_page();
            }
            Ok(json!({ "reloaded": true, "targetId": tid }))
        }
        "screenshot" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            let session = cdp.ensure_attached(state, &tid, false).await?;
            let format = str_opt(params, "format").unwrap_or("png");
            let full = params
                .get("fullPage")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let shot = cdp
                .cdp_call(
                    state,
                    "Page.captureScreenshot",
                    &json!({ "format": format, "captureBeyondViewport": full }),
                    Some(&session),
                    false,
                    30_000,
                )
                .await?;
            let data = shot
                .get("data")
                .and_then(Value::as_str)
                .ok_or_else(|| BrowseError::failed("Page.captureScreenshot returned no data"))?;
            Ok(json!({ "targetId": tid, "format": format, "data": data }))
        }
        "viewport" => {
            let tid = cdp
                .resolve_target(state, str_opt(params, "targetId"))
                .await?;
            let session = cdp.ensure_attached(state, &tid, true).await?;
            if params
                .get("clear")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                let _ = cdp
                    .cdp_call(
                        state,
                        "Emulation.clearDeviceMetricsOverride",
                        &json!({}),
                        Some(&session),
                        true,
                        5_000,
                    )
                    .await?;
                if let Some(tab) = state.attached.get_mut(&tid) {
                    tab.viewport = None;
                }
                return Ok(json!({ "cleared": true, "targetId": tid }));
            }
            let width =
                params.get("width").and_then(Value::as_u64).ok_or_else(|| {
                    BrowseError::bad_request("viewport requires width and height.")
                })? as u32;
            let height = params
                .get("height")
                .and_then(Value::as_u64)
                .ok_or_else(|| BrowseError::bad_request("viewport requires width and height."))?
                as u32;
            cdp.configure_tab_options(state, &tid, false, false, Some((width, height)))
                .await?;
            Ok(json!({ "targetId": tid, "width": width, "height": height }))
        }
        other => Err(BrowseError::bad_request(format!(
            "Unknown browse command '{other}'."
        ))),
    }
}

async fn apply_optional_tab_flags(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    tid: &str,
    params: &Value,
) -> Result<(), BrowseError> {
    let lean = params.get("lean").and_then(Value::as_bool).unwrap_or(false);
    let instant = params
        .get("instantMotion")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let viewport = params.get("viewport").and_then(|v| {
        let w = v.get("width").and_then(Value::as_u64)? as u32;
        let h = v.get("height").and_then(Value::as_u64)? as u32;
        Some((w, h))
    });
    if lean || instant || viewport.is_some() {
        cdp.configure_tab_options(state, tid, lean, instant, viewport)
            .await?;
    }
    Ok(())
}

async fn eval_in_tab(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    tid: &str,
    expression: &str,
    isolated: bool,
    mutating: bool,
    timeout_ms: u64,
) -> Result<Value, BrowseError> {
    let (session, world_id) = if isolated {
        cdp.ensure_isolated_world(state, tid).await?
    } else {
        (cdp.ensure_attached(state, tid, mutating).await?, None)
    };
    let mut call_params = json!({
        "expression": expression,
        "returnByValue": true,
        "awaitPromise": true,
    });
    if let Some(ctx) = world_id {
        call_params["contextId"] = json!(ctx);
    }
    let reply = cdp
        .cdp_call(
            state,
            "Runtime.evaluate",
            &call_params,
            Some(&session),
            mutating,
            timeout_ms,
        )
        .await?;
    if let Some(exc) = reply.get("exceptionDetails") {
        let text = exc
            .pointer("/exception/description")
            .or_else(|| exc.get("text"))
            .and_then(Value::as_str)
            .unwrap_or("JavaScript exception");
        return Err(BrowseError::failed(text));
    }
    Ok(reply
        .pointer("/result/value")
        .cloned()
        .unwrap_or(Value::Null))
}

async fn cmd_get(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    params: &Value,
) -> Result<Value, BrowseError> {
    let what = req_str(params, "what")?;
    let tid = cdp
        .resolve_target(state, str_opt(params, "targetId"))
        .await?;
    let selector = str_opt(params, "selector");
    let expr = match what {
        "title" => "document.title".to_owned(),
        "url" => "location.href".to_owned(),
        "text" => match selector {
            Some(sel) => format!(
                "(() => {{ const el = document.querySelector({}); return el ? (el.innerText ?? el.textContent ?? '') : null; }})()",
                serde_json::to_string(sel).unwrap_or_default()
            ),
            None => "document.body ? document.body.innerText : ''".to_owned(),
        },
        "html" => match selector {
            Some(sel) => format!(
                "(() => {{ const el = document.querySelector({}); return el ? el.outerHTML : null; }})()",
                serde_json::to_string(sel).unwrap_or_default()
            ),
            None => "document.documentElement ? document.documentElement.outerHTML : ''".to_owned(),
        },
        "value" => {
            let sel = selector
                .ok_or_else(|| BrowseError::bad_request("`get value` requires a CSS selector."))?;
            format!(
                "(() => {{ const el = document.querySelector({}); return el ? (el.value ?? null) : null; }})()",
                serde_json::to_string(sel).unwrap_or_default()
            )
        }
        "attr" => {
            let sel = selector
                .ok_or_else(|| BrowseError::bad_request("`get attr` requires a CSS selector."))?;
            let attr = req_str(params, "attr")?;
            format!(
                "(() => {{ const el = document.querySelector({}); return el ? el.getAttribute({}) : null; }})()",
                serde_json::to_string(sel).unwrap_or_default(),
                serde_json::to_string(attr).unwrap_or_default()
            )
        }
        "rect" => {
            let sel = selector
                .ok_or_else(|| BrowseError::bad_request("`get rect` requires a CSS selector."))?;
            format!(
                "(() => {{ const el = document.querySelector({}); if (!el) return null; const r = el.getBoundingClientRect(); return {{ x: r.x, y: r.y, width: r.width, height: r.height }}; }})()",
                serde_json::to_string(sel).unwrap_or_default()
            )
        }
        other => {
            return Err(BrowseError::bad_request(format!(
                "Unknown `get` property '{other}' (use title, url, text, html, value, attr, or rect)."
            )));
        }
    };
    let value = eval_in_tab(cdp, state, &tid, &expr, true, false, 15_000).await?;
    Ok(json!({ "targetId": tid, "what": what, "value": value }))
}

async fn cmd_eval(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    params: &Value,
) -> Result<Value, BrowseError> {
    let expr = req_str(params, "expression")?;
    let tid = cdp
        .resolve_target(state, str_opt(params, "targetId"))
        .await?;
    let isolated = params
        .get("isolated")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let value = eval_in_tab(cdp, state, &tid, expr, isolated, true, 30_000).await?;
    Ok(json!({ "targetId": tid, "value": value }))
}

async fn resolve_click_point(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    tid: &str,
    params: &Value,
) -> Result<(f64, f64), BrowseError> {
    if let (Some(x), Some(y)) = (
        params.get("x").and_then(Value::as_f64),
        params.get("y").and_then(Value::as_f64),
    ) {
        return Ok((x, y));
    }
    let selector = req_str(params, "selector")?;
    let expr = format!(
        "(() => {{ const el = document.querySelector({}); if (!el) return null; el.scrollIntoView({{ block: 'center', inline: 'center', behavior: 'instant' }}); const r = el.getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; }})()",
        serde_json::to_string(selector).unwrap_or_default()
    );
    let pt = eval_in_tab(cdp, state, tid, &expr, true, false, 10_000).await?;
    let Some(arr) = pt.as_array().filter(|a| a.len() == 2) else {
        return Err(BrowseError::failed(format!(
            "No element matched selector '{selector}'."
        )));
    };
    let x = arr[0].as_f64().unwrap_or(0.0);
    let y = arr[1].as_f64().unwrap_or(0.0);
    Ok((x, y))
}

async fn cmd_hover(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    params: &Value,
) -> Result<Value, BrowseError> {
    let tid = cdp
        .resolve_target(state, str_opt(params, "targetId"))
        .await?;
    let session = cdp.ensure_attached(state, &tid, true).await?;
    let (x, y) = resolve_click_point(cdp, state, &tid, params).await?;
    state.mouse = (x, y);
    let _ = cdp
        .cdp_call(
            state,
            "Input.dispatchMouseEvent",
            &json!({ "type": "mouseMoved", "x": x, "y": y }),
            Some(&session),
            true,
            10_000,
        )
        .await?;
    Ok(json!({ "hovered": true, "targetId": tid, "x": x, "y": y }))
}

async fn cmd_type(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    params: &Value,
) -> Result<Value, BrowseError> {
    let tid = cdp
        .resolve_target(state, str_opt(params, "targetId"))
        .await?;
    let session = cdp.ensure_attached(state, &tid, true).await?;
    let text = req_str(params, "text")?;
    let _ = cdp
        .cdp_call(
            state,
            "Input.insertText",
            &json!({ "text": text }),
            Some(&session),
            true,
            10_000,
        )
        .await?;
    Ok(json!({ "typed": text.len(), "targetId": tid }))
}

async fn cmd_press(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    params: &Value,
) -> Result<Value, BrowseError> {
    let tid = cdp
        .resolve_target(state, str_opt(params, "targetId"))
        .await?;
    let session = cdp.ensure_attached(state, &tid, true).await?;
    let key = req_str(params, "key")?;
    let hold_ms = params.get("holdMs").and_then(Value::as_u64).unwrap_or(0);

    state.held.target_session = Some(session.clone());
    state.held.keys.push(key.to_owned());
    let _ = cdp
        .cdp_call(
            state,
            "Input.dispatchKeyEvent",
            &json!({ "type": "keyDown", "key": key }),
            Some(&session),
            true,
            10_000,
        )
        .await?;
    if hold_ms > 0 {
        tokio::time::sleep(Duration::from_millis(hold_ms.min(60_000))).await;
    }
    let _ = cdp
        .cdp_call(
            state,
            "Input.dispatchKeyEvent",
            &json!({ "type": "keyUp", "key": key }),
            Some(&session),
            true,
            10_000,
        )
        .await?;
    state.held.keys.retain(|k| k != key);
    Ok(json!({ "pressed": key, "targetId": tid }))
}

async fn cmd_scroll(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    params: &Value,
) -> Result<Value, BrowseError> {
    let tid = cdp
        .resolve_target(state, str_opt(params, "targetId"))
        .await?;
    let session = cdp.ensure_attached(state, &tid, true).await?;
    let dx = params.get("dx").and_then(Value::as_f64).unwrap_or(0.0);
    let dy = params.get("dy").and_then(Value::as_f64).unwrap_or(500.0);
    let x = params
        .get("x")
        .and_then(Value::as_f64)
        .unwrap_or(state.mouse.0.max(100.0));
    let y = params
        .get("y")
        .and_then(Value::as_f64)
        .unwrap_or(state.mouse.1.max(100.0));
    let _ = cdp
        .cdp_call(
            state,
            "Input.dispatchMouseEvent",
            &json!({
                "type": "mouseWheel",
                "x": x,
                "y": y,
                "deltaX": dx,
                "deltaY": dy
            }),
            Some(&session),
            true,
            10_000,
        )
        .await?;
    Ok(json!({ "scrolled": true, "dx": dx, "dy": dy, "targetId": tid }))
}

async fn cmd_wait(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    params: &Value,
) -> Result<Value, BrowseError> {
    if let Some(ms) = params.get("ms").and_then(Value::as_u64) {
        tokio::time::sleep(Duration::from_millis(ms.min(600_000))).await;
        return Ok(json!({ "waitedMs": ms }));
    }
    let selector = req_str(params, "selector")?;
    let timeout_ms = params
        .get("timeoutMs")
        .and_then(Value::as_u64)
        .unwrap_or(10_000);
    let tid = cdp
        .resolve_target(state, str_opt(params, "targetId"))
        .await?;
    let expr = format!(
        "Boolean(document.querySelector({}))",
        serde_json::to_string(selector).unwrap_or_default()
    );
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    while Instant::now() < deadline {
        if eval_in_tab(cdp, state, &tid, &expr, true, false, 5_000).await? == json!(true) {
            return Ok(json!({ "found": true, "selector": selector, "targetId": tid }));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err(BrowseError::failed(format!(
        "Timed out after {timeout_ms}ms waiting for '{selector}'."
    )))
}

async fn cmd_history_step(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    params: &Value,
    delta: isize,
) -> Result<Value, BrowseError> {
    let tid = cdp
        .resolve_target(state, str_opt(params, "targetId"))
        .await?;
    let session = cdp.ensure_attached(state, &tid, true).await?;
    let hist = cdp
        .cdp_call(
            state,
            "Page.getNavigationHistory",
            &json!({}),
            Some(&session),
            false,
            10_000,
        )
        .await?;
    let current = hist
        .get("currentIndex")
        .and_then(Value::as_i64)
        .unwrap_or(0) as isize;
    let entries = hist
        .get("entries")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let target_idx = current + delta;
    if target_idx < 0 || (target_idx as usize) >= entries.len() {
        return Ok(json!({ "moved": false, "targetId": tid }));
    }
    let entry_id = entries[target_idx as usize]
        .get("id")
        .and_then(Value::as_i64)
        .ok_or_else(|| BrowseError::failed("Navigation entry has no id."))?;
    let _ = cdp
        .cdp_call(
            state,
            "Page.navigateToHistoryEntry",
            &json!({ "entryId": entry_id }),
            Some(&session),
            true,
            15_000,
        )
        .await?;
    Ok(json!({ "moved": true, "targetId": tid }))
}

fn str_opt<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn req_str<'a>(v: &'a Value, key: &str) -> Result<&'a str, BrowseError> {
    str_opt(v, key)
        .ok_or_else(|| BrowseError::bad_request(format!("Parameter '{key}' is required.")))
}

/// Waits out a daemon of the same session that is still closing.
async fn wait_for_lock(path: &PathBuf) -> Result<File, String> {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match acquire_exclusive_lock(path) {
            Err(_) if Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            result => return result,
        }
    }
}

#[cfg(unix)]
fn acquire_exclusive_lock(path: &PathBuf) -> Result<File, String> {
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::io::AsRawFd;

    let file = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|e| format!("couldn't open lock {}: {e}", path.display()))?;
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc != 0 {
        return Err(format!(
            "another browse daemon already holds {}",
            path.display()
        ));
    }
    Ok(file)
}

#[cfg(windows)]
fn acquire_exclusive_lock(path: &PathBuf) -> Result<File, String> {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .share_mode(0)
        .open(path)
        .map_err(|e| format!("another browse daemon holds {}: {e}", path.display()))
}
