//! Full 18-area live dispatcher for `BayControl.sock` inside `bay-app`.
//!
//! Routes synchronous `bay_state::Browser` mutations through `bay_runtime::control::{ops, apply}`
//! via `update_store(&shell, cx, ...)`, executes host post-effects cleanly on GPUI's main thread,
//! gates destructive actions (`spaces.delete`, `extensions.uninstall`) through in-app
//! confirmations, and dispatches async engine/subsystem operations (`history.search` via
//! `nn_history_query`, `sites.*`, `shields.*`, `extensions.*`, `downloads.*`, `media.*`,
//! `boosts.*`, `easels.*`, `live.*`, `sync.*`, `passwords.summary`, `autofill.summary`).

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use bay_engine::api::{Service, calls::SiteDataClear};
use bay_runtime::control::{
    ControlError, ControlPostEffect, ControlReply, TabRuntimeFacts, UsageSnapshot, check_command,
    dispatch_store_method, execute_apply, is_public_tab, list_commands_json, reply_ok,
    resolve_public_space, resolve_public_window,
};
use bay_runtime::library::doc::{LibraryData, easel_url};
use bay_runtime::prompts::dialog::ConfirmOptions;
use bay_runtime::settings_panes::extensions::site_access_named;
use bay_state::model::Download;
use gpui::{App, BorrowAppContext, Entity};
use serde_json::{Map, Value, json};

use super::socket::send_error;
use super::{control_on, state};
use crate::app::{Shell, update_store};

pub(super) struct DispatchContext {
    pub connection_id: u64,
    pub id: Value,
    pub method: String,
    pub params: Value,
    pub reply: ControlReply,
    pub mutates: bool,
}

impl DispatchContext {
    fn active(&self, shell: &Entity<Shell>, cx: &App) -> bool {
        !self.reply.is_closed() && control_on(shell, cx)
    }

    fn note_tabs(&self, tabs: impl IntoIterator<Item = String>, cx: &mut App) {
        cx.update_global::<super::CliState, _>(|s, cx| {
            s.socket
                .pill
                .note_tabs(self.connection_id, tabs, &s.shell.read(cx).store);
        });
    }

    fn complete(&self, result: Result<Value, ControlError>) {
        match result {
            Ok(value) => self.ok(value),
            Err(error) => self.err(error),
        }
    }

    fn ok(&self, value: Value) {
        let _ = self.reply.try_send(reply_ok(self.id.clone(), value));
    }

    fn err(&self, error: ControlError) {
        send_error(self.id.clone(), error, &self.reply);
    }
}

/// Dispatches any Phase 1 method (everything except Phase 0 `hello`/`ping`/`methods`/`caller`/
/// `control.devtoolsEndpoint`/`plugins.*`).
pub(super) fn dispatch(ctx: DispatchContext, cx: &mut App) {
    let Some(shell) = state(cx).map(|s| s.shell.clone()) else {
        ctx.err(ControlError::control_off());
        return;
    };

    // 1. Atomic `apply` layout engine.
    if ctx.method == "apply" {
        let facts = collect_runtime_facts(&shell, cx);
        let outcome = shell.update(cx, |shell, cx| {
            let res = execute_apply(&mut shell.store, &ctx.params, &facts);
            if res.as_ref().is_ok_and(|out| out.committed) {
                shell.changed(cx);
            }
            res
        });
        match outcome {
            Ok(out) if !out.committed => ctx.ok(out.value),
            Ok(out) => {
                super::events::on_store_changed(&shell, cx);
                ctx.note_tabs(out.controlled_tabs, cx);
                apply_post_effects(&shell, &out.effects, cx);
                ctx.ok(out.value);
            }
            Err(err) => ctx.err(err),
        }
        return;
    }

    if ctx.method == "workspace.cleanUp" {
        let b = &shell.read(cx).store;
        let window = match resolve_public_window(b, str_opt(&ctx.params, "windowId")) {
            Ok(w) => w,
            Err(error) => return ctx.err(error),
        };
        let space = match resolve_public_space(
            b,
            Some(str_opt(&ctx.params, "spaceId").unwrap_or(&b.windows[&window].space_id)),
        ) {
            Ok(s) => s,
            Err(error) => return ctx.err(error),
        };
        let after = ctx.params.get("inactiveForMs").and_then(Value::as_f64);
        if after.is_some_and(|ms| ms < 0.) {
            return ctx.err(ControlError::bad_request(
                "inactiveForMs must be nonnegative.",
            ));
        }
        let source = if after == Some(0.) {
            bay_state::model::CleanupSource::Clear
        } else {
            bay_state::model::CleanupSource::Inactive
        };
        shell.update(cx, |shell, _| {
            let wid = window.clone();
            shell.queue_archive(
                &window,
                &space,
                source,
                None,
                after,
                Some(Box::new(move |count| {
                    ctx.ok(json!({"cleaned":count,"windowId":wid}));
                })),
            );
        });
        return;
    }

    // 2. Destructive confirmation-gated actions.
    if ctx.method == "spaces.delete" {
        dispatch_space_delete(ctx, shell, cx);
        return;
    }
    if ctx.method == "extensions.uninstall" {
        dispatch_extension_uninstall(ctx, shell, cx);
        return;
    }

    // 3. Safe app commands (`commands.list`, `commands.run`).
    if ctx.method == "commands.list" {
        let payload = list_commands_json(crate::commands::runs);
        ctx.ok(payload);
        return;
    }
    if ctx.method == "commands.run" {
        dispatch_command_run(ctx, &shell, cx);
        return;
    }

    // 4. Live engine history.
    if ctx.method == "history.clear" {
        dispatch_history_clear(ctx, shell, cx);
        return;
    }
    if ctx.method == "history.search" {
        dispatch_history_search(ctx, shell, cx);
        return;
    }

    // 5. Downloads host actions (`pause`, `resume`, `cancel`, `reveal`).
    if matches!(
        ctx.method.as_str(),
        "downloads.pause" | "downloads.resume" | "downloads.cancel" | "downloads.reveal"
    ) {
        dispatch_download_action(ctx, &shell, cx);
        return;
    }

    // 6. Site settings, zoom, clear data, passwords/autofill metadata summaries.
    if ctx.method.starts_with("sites.")
        || matches!(
            ctx.method.as_str(),
            "passwords.summary" | "autofill.summary"
        )
    {
        dispatch_sites(ctx, shell, cx);
        return;
    }

    // 7. Content blocker / Shields.
    if ctx.method.starts_with("shields.") {
        dispatch_shields(ctx, shell, cx);
        return;
    }

    // 8. Extensions (`list`, `setEnabled`, `configure`, `reload`, `executeAction`).
    if ctx.method.starts_with("extensions.") {
        dispatch_extensions(ctx, shell, cx);
        return;
    }

    // 9. Media, PiP & Cast.
    if ctx.method.starts_with("media.") {
        dispatch_media(ctx, &shell, cx);
        return;
    }

    // 10. Boosts & Easels / Library.
    if ctx.method.starts_with("boosts.") {
        dispatch_boosts(ctx, cx);
        return;
    }
    if ctx.method.starts_with("easels.") {
        dispatch_easels(ctx, &shell, cx);
        return;
    }

    // 11. Live Folders.
    if ctx.method.starts_with("live.") {
        dispatch_live(ctx, &shell, cx);
        return;
    }

    // 12. Sync status & manual trigger (read-only status + trigger; never toggles sync or exposes keys).
    if ctx.method.starts_with("sync.") {
        dispatch_sync(ctx);
        return;
    }

    // 13. Pure synchronous `bay_state::Browser` reads and mutations.
    let want_usage = ctx
        .params
        .get("usage")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        && matches!(ctx.method.as_str(), "workspace.get" | "tabs.list");
    // Only list operations serialize existing tabs other than the requested one.
    let facts = match ctx.method.as_str() {
        "workspace.get" | "tabs.list" => collect_runtime_facts(&shell, cx),
        method if method.starts_with("tabs.") => {
            let sh = shell.read(cx);
            str_opt(&ctx.params, "tabId")
                .filter(|id| {
                    sh.store
                        .tabs
                        .get(*id)
                        .is_some_and(|tab| is_public_tab(&sh.store, tab))
                })
                .map(|id| HashMap::from([(id.to_owned(), tab_facts(sh, id))]))
                .unwrap_or_default()
        }
        _ => HashMap::new(),
    };
    let mutates = ctx.mutates;
    let res = shell.update(cx, |shell, cx| {
        let out = dispatch_store_method(&mut shell.store, &ctx.method, &ctx.params, &facts);
        if mutates && matches!(out, Ok(Some(_))) {
            shell.changed(cx);
        }
        out
    });
    match res {
        Ok(Some(mut outcome)) => {
            if mutates {
                ctx.note_tabs(outcome.controlled_tabs, cx);
                // Before the page work the change brings, which subscribers needn't wait for.
                super::events::on_store_changed(&shell, cx);
            }
            if want_usage
                && let Some(usage) = collect_usage_snapshot()
                && let Some(obj) = outcome.value.as_object_mut()
            {
                obj.insert("usage".into(), usage.to_json());
            }
            apply_post_effects(&shell, &outcome.effects, cx);
            ctx.ok(outcome.value);
        }
        Ok(None) => ctx.err(ControlError::unknown_method(&ctx.method)),
        Err(err) => ctx.err(err),
    }
}

fn collect_runtime_facts(shell: &Entity<Shell>, cx: &App) -> HashMap<String, TabRuntimeFacts> {
    let sh = shell.read(cx);
    let mut out = HashMap::with_capacity(sh.store.tabs.len());
    for (id, tab) in &sh.store.tabs {
        if !is_public_tab(&sh.store, tab) {
            continue;
        }
        out.insert(id.clone(), tab_facts(sh, id));
    }
    out
}

fn tab_facts(sh: &Shell, id: &str) -> TabRuntimeFacts {
    let pf = sh.page_facts(id);
    TabRuntimeFacts {
        chrome_tab: pf.chrome_tab,
        browser_id: pf.browser_id,
        asleep: sh.is_asleep(id),
        crashed: pf.crashed,
        unresponsive: pf.unresponsive,
        fullscreen: pf.fullscreen,
        blocked_count: pf.blocked_count,
        target_id: None,
        page_generation: None,
        renderer_pid: None,
    }
}

fn collect_usage_snapshot() -> Option<UsageSnapshot> {
    let raw = bay_platform::diagnostics::memory();
    let obj = raw.as_object()?;
    Some(UsageSnapshot {
        browser_mb: obj
            .get("memory_browser_mb")
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
        renderer_mb: obj
            .get("memory_renderer_mb")
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
        gpu_mb: obj
            .get("memory_gpu_mb")
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
        total_mb: obj
            .get("memory_total_mb")
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
        renderers: obj
            .get("memory_renderers")
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32,
        cpu_pct: obj
            .get("memory_cpu_pct")
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
    })
}

fn apply_post_effects(shell: &Entity<Shell>, effects: &[ControlPostEffect], cx: &mut App) {
    for effect in effects {
        match effect {
            ControlPostEffect::SetWindowFrame { window_id, frame } => {
                if let Some(chrome) = shell.read(cx).chrome(window_id) {
                    chrome.place(Some(*frame), None);
                }
            }
            ControlPostEffect::FocusWindow { window_id } => {
                if let Some(handle) = shell.read(cx).window_handle(window_id) {
                    let _ = handle.update(cx, |_, window, _| window.activate_window());
                }
            }
            ControlPostEffect::TabCommand { tab_id, command } => {
                shell.read(cx).tab_command(tab_id, command);
            }
            ControlPostEffect::GoHistory { tab_id, back } => {
                shell.update(cx, |sh, cx| {
                    if sh.go(tab_id, *back) {
                        sh.changed(cx);
                    }
                });
            }
            ControlPostEffect::SleepTab { tab_id } => {
                shell.update(cx, |sh, cx| {
                    sh.put_to_sleep(tab_id);
                    sh.changed(cx);
                });
            }
            ControlPostEffect::WakeTab { tab_id } => {
                shell.update(cx, |sh, _| sh.wake_page(tab_id));
            }
            ControlPostEffect::SetTabZoom { tab_id, zoom } => {
                if let Some(live) = shell.read(cx).live(tab_id) {
                    live.page().set_zoom(*zoom);
                }
            }
        }
    }
}

fn dispatch_command_run(ctx: DispatchContext, shell: &Entity<Shell>, cx: &mut App) {
    let Some(cmd) = str_opt(&ctx.params, "command") else {
        ctx.err(ControlError::bad_request(
            "Parameter 'command' is required.",
        ));
        return;
    };
    let spec = match check_command(cmd) {
        Ok(s) => s,
        Err(err) => {
            ctx.err(err);
            return;
        }
    };
    if !crate::commands::runs(spec.name) {
        ctx.err(ControlError::refused(format!(
            "Command '{}' is not available on this platform.",
            spec.name
        )));
        return;
    }
    use bay_runtime::control::commands_policy::CommandTarget;
    let command = match spec.decode(&ctx.params) {
        Ok(command) => command,
        Err(err) => return ctx.err(err),
    };
    let target = match CommandTarget::resolve(&shell.read(cx).store, &ctx.params) {
        Ok(target) => target,
        Err(err) => return ctx.err(err),
    };
    let window_id = target.window();
    let result = shell.update(cx, |sh, cx| {
        target.activate(&mut sh.store)?;
        let result = crate::commands::run_control(sh, window_id, command, cx);
        sh.changed(cx);
        result
    });
    if let Err(err) = result {
        return ctx.err(err);
    }
    let active = shell.read(cx).store.active_tab_id(window_id, None);
    ctx.note_tabs(
        target.tab().map(str::to_owned).into_iter().chain(active),
        cx,
    );
    ctx.ok(json!({
        "ok": true,
        "command": spec.name,
        "windowId": window_id,
    }));
}

fn delete_space(b: &mut bay_state::Browser, id: &str) -> Result<Value, ControlError> {
    resolve_public_space(b, Some(id))?;
    b.delete_space(id);
    if b.spaces.contains_key(id) {
        return Err(ControlError::refused(
            "Cannot delete the last remaining space.",
        ));
    }
    Ok(json!({"deleted":true,"spaceId":id}))
}

fn dispatch_space_delete(ctx: DispatchContext, shell: Entity<Shell>, cx: &mut App) {
    let Some(sid) = str_opt(&ctx.params, "spaceId") else {
        ctx.err(ControlError::bad_request(
            "Parameter 'spaceId' is required.",
        ));
        return;
    };
    let (space_id, space_name, is_last) = {
        let store = &shell.read(cx).store;
        match resolve_public_space(store, Some(sid)) {
            Ok(id) => {
                let name = store
                    .spaces
                    .get(&id)
                    .map(|s| s.name.clone())
                    .unwrap_or_else(|| id.clone());
                let only_one = store.space_order.len() <= 1;
                (id, name, only_one)
            }
            Err(err) => {
                ctx.err(err);
                return;
            }
        }
    };
    if is_last {
        ctx.err(ControlError::refused(
            "Cannot delete the last remaining space.",
        ));
        return;
    }

    let mut options = ConfirmOptions::new(
        &format!("Delete “{space_name}”?"),
        "A command in the terminal asked to delete this space and all of its tabs. This action can’t be undone.",
        "Delete Space",
    );
    options.cancel_title = Some("Cancel".to_owned());
    options.destructive = true;
    crate::prompts::confirm(options, cx, move |confirmed, _, cx| {
        if !ctx.active(&shell, cx) {
            ctx.err(ControlError::control_off());
            return;
        }
        if !confirmed {
            ctx.ok(json!({ "deleted": false, "spaceId": space_id }));
            return;
        }
        let mut result = Err(ControlError::failed("Couldn’t delete the space."));
        update_store(&shell, cx, |b| result = delete_space(b, &space_id));
        ctx.complete(result);
    });
}

fn dispatch_history_clear(ctx: DispatchContext, shell: Entity<Shell>, cx: &mut App) {
    use bay_runtime::control::history_clear::ClearHistory;
    let request = match ClearHistory::parse(&shell.read(cx).store, &ctx.params) {
        Ok(request) => request,
        Err(err) => return ctx.err(err),
    };
    let (tx, rx) = futures::channel::oneshot::channel();
    request.start(|profile, types, since| {
        bay_platform::privacy::clear_browsing_data(profile, types, since, move |failed| {
            let _ = tx.send(failed.is_empty());
        });
    });
    cx.spawn(async move |cx| {
        let cleared = rx.await.ok();
        cx.update(|cx| {
            let result = shell.update(cx, |sh, cx| {
                let result = request.finish(&mut sh.store, cleared);
                if result.is_ok() {
                    sh.changed(cx);
                }
                result
            });
            if !ctx.active(&shell, cx) {
                return ctx.err(ControlError::control_off());
            }
            match result {
                Ok(value) => ctx.ok(value),
                Err(err) => ctx.err(err),
            }
        });
    })
    .detach();
}

fn dispatch_history_search(ctx: DispatchContext, shell: Entity<Shell>, cx: &mut App) {
    let query = str_opt(&ctx.params, "query")
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let days = ctx
        .params
        .get("days")
        .and_then(Value::as_f64)
        .filter(|d| d.is_finite() && *d >= 0.0);
    let limit = ctx
        .params
        .get("limit")
        .and_then(Value::as_u64)
        .map(|n| (n as usize).clamp(1, 5000))
        .unwrap_or(100);
    let domains = ctx
        .params
        .get("domains")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let req_space = str_opt(&ctx.params, "spaceId");

    // Collect distinct non-private engine profiles to query.
    let profiles: Vec<(String, String)> = {
        let store = &shell.read(cx).store;
        if let Some(sid) = req_space {
            match resolve_public_space(store, Some(sid)) {
                Ok(id) => {
                    let name = store
                        .spaces
                        .get(&id)
                        .map(|s| s.name.clone())
                        .unwrap_or_else(|| id.clone());
                    vec![(store.engine_profile(&id), name)]
                }
                Err(err) => {
                    ctx.err(err);
                    return;
                }
            }
        } else {
            let mut seen = std::collections::HashSet::new();
            let mut out = Vec::new();
            for sid in &store.space_order {
                let prof = store.engine_profile(sid);
                if seen.insert(prof.clone()) {
                    let name = store
                        .spaces
                        .get(sid)
                        .map(|s| s.name.clone())
                        .unwrap_or_else(|| sid.clone());
                    out.push((prof, name));
                }
            }
            out
        }
    };

    if profiles.is_empty() {
        ctx.ok(json!({ "entries": [], "domains": domains }));
        return;
    }

    let cutoff_ms = days.map(|d| now_ms() - d * 86_400_000.0);
    let max_urls = if query.is_some() || domains {
        (limit * 8).clamp(500, 10_000)
    } else {
        limit.clamp(200, 5_000)
    };
    let mut args = json!({ "maxUrls": max_urls, "maxVisits": 10 });
    if let Some(cutoff) = cutoff_ms {
        args["sinceMs"] = json!(cutoff);
    }

    let (tx, rx) = futures::channel::mpsc::unbounded::<(String, Value)>();
    for (profile, space_name) in profiles {
        let tx = tx.clone();
        shell
            .read(cx)
            .engine
            .send("nn_history_query", &profile, args.clone(), move |answer| {
                let _ = tx.unbounded_send((space_name, answer));
            });
    }
    drop(tx);

    cx.spawn(async move |cx| {
        use futures::StreamExt;
        let mut rx = rx;
        let mut raw_rows: Vec<(String, String, f64, usize, String)> = Vec::new();
        while let Some((space_name, answer)) = rx.next().await {
            if let Some(entries) = answer.get("entries").and_then(Value::as_array) {
                for entry in entries {
                    let Some(url) = entry.get("u").and_then(Value::as_str) else {
                        continue;
                    };
                    let title = entry.get("t").and_then(Value::as_str).unwrap_or("");
                    let visits = entry.get("v").and_then(Value::as_array);
                    let last_visit = visits
                        .and_then(|v| v.iter().filter_map(Value::as_f64).reduce(f64::max))
                        .unwrap_or(0.0);
                    let visit_count = visits.map_or(1, Vec::len);
                    if let Some(cutoff) = cutoff_ms
                        && last_visit < cutoff
                    {
                        continue;
                    }
                    if let Some(ref q) = query
                        && !url.to_ascii_lowercase().contains(q)
                        && !title.to_ascii_lowercase().contains(q)
                    {
                        continue;
                    }
                    raw_rows.push((
                        url.to_owned(),
                        title.to_owned(),
                        last_visit,
                        visit_count,
                        space_name.clone(),
                    ));
                }
            }
        }

        let still_on = cx.update(|cx| ctx.active(&shell, cx));
        if !still_on {
            ctx.err(ControlError::control_off());
            return;
        }

        // Deduplicate by URL keeping newest timestamp & summing visits across profiles.
        let mut by_url: HashMap<String, (String, f64, usize, String)> = HashMap::new();
        for (url, title, ts, visits, space) in raw_rows {
            by_url
                .entry(url)
                .and_modify(|e| {
                    e.2 += visits;
                    if ts > e.1 {
                        e.1 = ts;
                        if !title.is_empty() {
                            e.0 = title.clone();
                        }
                        e.3 = space.clone();
                    }
                })
                .or_insert((title, ts, visits, space));
        }

        if domains {
            let mut by_domain: HashMap<String, (usize, usize, f64)> = HashMap::new();
            for (url, (_, ts, visits, _)) in by_url {
                let host = url::Url::parse(&url)
                    .ok()
                    .and_then(|u| u.host_str().map(str::to_owned))
                    .unwrap_or_default();
                if host.is_empty() {
                    continue;
                }
                by_domain
                    .entry(host)
                    .and_modify(|e| {
                        e.0 += visits;
                        e.1 += 1;
                        if ts > e.2 {
                            e.2 = ts;
                        }
                    })
                    .or_insert((visits, 1, ts));
            }
            let mut list: Vec<(String, usize, usize, f64)> = by_domain
                .into_iter()
                .map(|(d, (v, u, ts))| (d, v, u, ts))
                .collect();
            list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.3.total_cmp(&a.3)));
            list.truncate(limit);
            let entries: Vec<Value> = list
                .into_iter()
                .map(|(domain, visits, urls, last_visit)| {
                    json!({
                        "domain": domain,
                        "visits": visits,
                        "urls": urls,
                        "lastVisit": last_visit,
                    })
                })
                .collect();
            ctx.ok(json!({ "entries": entries, "domains": true }));
        } else {
            let mut list: Vec<(String, String, f64, usize, String)> = by_url
                .into_iter()
                .map(|(url, (title, ts, visits, space))| (url, title, ts, visits, space))
                .collect();
            list.sort_by(|a, b| b.2.total_cmp(&a.2));
            list.truncate(limit);
            let entries: Vec<Value> = list
                .into_iter()
                .map(|(url, title, last_visit, visits, space)| {
                    json!({
                        "url": url,
                        "title": title,
                        "lastVisit": last_visit,
                        "visits": visits,
                        "space": space,
                    })
                })
                .collect();
            ctx.ok(json!({ "entries": entries, "domains": false }));
        }
    })
    .detach();
}

fn dispatch_download_action(ctx: DispatchContext, shell: &Entity<Shell>, cx: &mut App) {
    let Some(id) = str_opt(&ctx.params, "id").map(str::to_owned) else {
        ctx.err(ControlError::bad_request("Parameter 'id' is required."));
        return;
    };
    let found = {
        let sh = shell.read(cx);
        sh.store
            .downloads
            .iter()
            .find(|d| {
                d.id == id
                    && d.profile
                        .as_deref()
                        .is_none_or(|p| !p.starts_with("incognito"))
            })
            .cloned()
    };
    let Some(dl) = found else {
        ctx.err(ControlError::bad_request(format!(
            "No non-private download '{id}' exists."
        )));
        return;
    };
    match ctx.method.as_str() {
        "downloads.pause" => download_command(ctx, shell, &dl, "pause", cx),
        "downloads.resume" => download_command(ctx, shell, &dl, "resume", cx),
        "downloads.cancel" => download_command(ctx, shell, &dl, "cancel", cx),
        "downloads.reveal" => {
            if dl.path.is_empty() {
                ctx.err(ControlError::failed("Download has no saved file path."));
                return;
            }
            cx.reveal_path(std::path::Path::new(&dl.path));
            ctx.ok(json!({ "revealed": true, "id": id }));
        }
        _ => ctx.err(ControlError::unknown_method(&ctx.method)),
    }
}

/// Answers once the engine has paused, resumed or canceled the download.
fn download_command(
    ctx: DispatchContext,
    shell: &Entity<Shell>,
    dl: &Download,
    command: &str,
    cx: &mut App,
) {
    let host = crate::pages_host::host(shell);
    let id = dl.id.clone();
    let done = Box::new(
        move |result: Result<(), String>, _: &mut App| match result {
            Ok(()) => ctx.ok(json!({ "ok": true, "id": id })),
            Err(message) => ctx.err(ControlError::failed(message)),
        },
    );
    bay_parts::downloads::actions::command(&host, dl, command, cx, done);
}

fn site_request(method: &str, params: &Value) -> Result<(), ControlError> {
    if matches!(
        method,
        "sites.get" | "sites.set" | "sites.reset" | "sites.clearData"
    ) && str_opt(params, "origin")
        .and_then(bay_runtime::site::controls::origin_of)
        .is_none()
    {
        return Err(ControlError::bad_request(
            "Expected an HTTP or HTTPS origin.",
        ));
    }
    if method == "sites.set"
        && let Some(kind) = str_opt(params, "type")
        && !bay_runtime::settings_panes::privacy::SITE_SETTINGS
            .iter()
            .any(|(key, _)| *key == kind)
        && !matches!(
            kind,
            "sensors" | "idleDetection" | "keyboardLock" | "pointerLock" | "cameraPanTiltZoom"
        )
    {
        return Err(ControlError::bad_request("Unknown site permission."));
    }
    Ok(())
}

fn cleared_site(answer: Value, origin: &str) -> Result<Value, ControlError> {
    let cleared = SiteDataClear::read(answer.clone())
        .is_ok_and(|cleared| cleared.storage && cleared.cookies.is_some());
    if !cleared {
        return Err(ControlError::failed("Couldn’t clear site data."));
    }
    Ok(json!({"cleared":true,"origin":origin,"result":answer}))
}

fn password_summary(list: &Value, exceptions: Option<&Value>) -> Result<Value, ControlError> {
    let passwords = list["passwords"]
        .as_array()
        .ok_or_else(|| ControlError::failed("Couldn’t count passwords."))?;
    let mut summary = json!({"count":passwords.len()});
    if let Some(origins) = exceptions.and_then(|v| v["origins"].as_array()) {
        summary["neverSavedCount"] = json!(origins.len());
    }
    Ok(summary)
}

fn dispatch_sites(ctx: DispatchContext, shell: Entity<Shell>, cx: &mut App) {
    if let Err(error) = site_request(&ctx.method, &ctx.params) {
        return ctx.err(error);
    }
    let profile = match resolve_profile(&shell, &ctx.params, cx) {
        Ok(p) => p,
        Err(err) => {
            ctx.err(err);
            return;
        }
    };

    match ctx.method.as_str() {
        "sites.origins" => {
            engine_call_reply(
                ctx,
                shell,
                "nn_site_settings_origins",
                &profile,
                json!({}),
                Ok,
                cx,
            );
        }
        "sites.get" => {
            let Some(origin) = str_opt(&ctx.params, "origin") else {
                ctx.err(ControlError::bad_request("Parameter 'origin' is required."));
                return;
            };
            let origin_owned = origin.to_owned();
            engine_call_reply(
                ctx,
                shell,
                "nn_site_settings_get",
                &profile,
                json!({ "origin": origin_owned }),
                move |answer| {
                    let settings = answer
                        .get("settings")
                        .ok_or_else(|| ControlError::failed("Missing site settings."))?;
                    Ok(json!({"origin":origin_owned,"settings":settings}))
                },
                cx,
            );
        }
        "sites.set" => {
            let (Some(origin), Some(kind), Some(val)) = (
                str_opt(&ctx.params, "origin"),
                str_opt(&ctx.params, "type"),
                str_opt(&ctx.params, "value"),
            ) else {
                ctx.err(ControlError::bad_request(
                    "sites.set requires origin, type, and value.",
                ));
                return;
            };
            if !matches!(val, "default" | "allow" | "block" | "ask") {
                ctx.err(ControlError::bad_request(
                    "value must be 'default', 'allow', 'block', or 'ask'.",
                ));
                return;
            }
            let origin = origin.to_owned();
            let kind = kind.to_owned();
            let val = val.to_owned();
            engine_call_reply(
                ctx,
                shell,
                "nn_site_settings_set",
                &profile,
                json!({ "origin": origin, "type": kind, "value": val }),
                move |_| Ok(json!({ "ok": true, "origin": origin, "type": kind, "value": val })),
                cx,
            );
        }
        "sites.reset" => {
            let Some(origin) = str_opt(&ctx.params, "origin").map(str::to_owned) else {
                ctx.err(ControlError::bad_request("Parameter 'origin' is required."));
                return;
            };
            engine_call_reply(
                ctx,
                shell,
                "nn_site_settings_reset",
                &profile,
                json!({ "origin": origin }),
                move |_| Ok(json!({ "ok": true, "origin": origin })),
                cx,
            );
        }
        "sites.zoomList" => {
            engine_call_reply(ctx, shell, "nn_zoom_list", &profile, json!({}), Ok, cx);
        }
        "sites.setZoom" => {
            let Some(host) = str_opt(&ctx.params, "host").map(str::to_owned) else {
                ctx.err(ControlError::bad_request("Parameter 'host' is required."));
                return;
            };
            let Some(level) = ctx
                .params
                .get("level")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite())
            else {
                ctx.err(ControlError::bad_request(
                    "Parameter 'level' must be a number.",
                ));
                return;
            };
            engine_call_reply(
                ctx,
                shell,
                "nn_zoom_set",
                &profile,
                json!({ "host": host, "level": level }),
                move |_| Ok(json!({ "ok": true, "host": host, "level": level })),
                cx,
            );
        }
        "sites.clearData" => {
            let Some(origin) = str_opt(&ctx.params, "origin").map(str::to_owned) else {
                ctx.err(ControlError::bad_request("Parameter 'origin' is required."));
                return;
            };
            engine_call_reply(
                ctx,
                shell,
                "nn_site_data_clear",
                &profile,
                json!({ "origin": origin }),
                move |answer| cleared_site(answer, &origin),
                cx,
            );
        }
        "sites.clearBrowsingData" => {
            let Some(arr) = ctx.params.get("types").and_then(Value::as_array) else {
                ctx.err(ControlError::bad_request(
                    "Parameter 'types' must be an array of data type names.",
                ));
                return;
            };
            let types: Vec<String> = arr
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect();
            if types.is_empty() {
                ctx.err(ControlError::bad_request(
                    "Parameter 'types' must not be empty.",
                ));
                return;
            }
            let since = ctx.params.get("sinceMs").and_then(Value::as_f64);
            let refs: Vec<&str> = types.iter().map(String::as_str).collect();
            let (tx, rx) = futures::channel::oneshot::channel::<bool>();
            bay_platform::privacy::clear_browsing_data(&profile, &refs, since, move |failed| {
                let _ = tx.send(failed.is_empty());
            });
            cx.spawn(async move |cx| {
                let ok = rx.await.unwrap_or(false);
                if !cx.update(|cx| ctx.active(&shell, cx)) {
                    ctx.err(ControlError::control_off());
                    return;
                }
                if ok {
                    ctx.ok(json!({ "cleared": true, "types": types }));
                } else {
                    ctx.err(ControlError::failed("Bay couldn’t clear browsing data."));
                }
            })
            .detach();
        }
        "passwords.summary" => {
            let (tx, rx) = futures::channel::oneshot::channel();
            let (tx_never, rx_never) = futures::channel::oneshot::channel();
            let engine = &shell.read(cx).engine;
            engine.send("nn_passwords_list", &profile, json!({}), move |answer| {
                let _ = tx.send(answer);
            });
            engine.send(
                "nn_passwords_exceptions",
                &profile,
                json!({}),
                move |answer| {
                    let _ = tx_never.send(answer);
                },
            );
            cx.spawn(async move |cx| {
                let list = rx.await.ok();
                let exceptions = rx_never.await.ok();
                if !cx.update(|cx| ctx.active(&shell, cx)) {
                    return ctx.err(ControlError::control_off());
                }
                ctx.complete(
                    engine_answer(&ctx.method, list)
                        .and_then(|list| password_summary(&list, exceptions.as_ref())),
                );
            })
            .detach();
        }
        "autofill.summary" => {
            // Strictly metadata counts only — never expose card numbers or personal info!
            let (tx_a, rx_a) = futures::channel::oneshot::channel::<Value>();
            let (tx_c, rx_c) = futures::channel::oneshot::channel::<Value>();
            {
                let sh = shell.read(cx);
                sh.engine
                    .send("nn_autofill_addresses", &profile, json!({}), move |a| {
                        let _ = tx_a.send(a);
                    });
                sh.engine
                    .send("nn_autofill_cards", &profile, json!({}), move |c| {
                        let _ = tx_c.send(c);
                    });
            }
            cx.spawn(async move |cx| {
                let addrs = rx_a.await.unwrap_or(Value::Null);
                let cards = rx_c.await.unwrap_or(Value::Null);
                if !cx.update(|cx| ctx.active(&shell, cx)) {
                    ctx.err(ControlError::control_off());
                    return;
                }
                let addr_count = addrs
                    .get("addresses")
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len);
                let card_count = cards
                    .get("cards")
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len);
                ctx.ok(json!({ "addressCount": addr_count, "cardCount": card_count }));
            })
            .detach();
        }
        _ => ctx.err(ControlError::unknown_method(&ctx.method)),
    }
}

fn dispatch_shields(ctx: DispatchContext, shell: Entity<Shell>, cx: &mut App) {
    let (cmd, args, echo): (&'static str, Value, Option<Value>) = match ctx.method.as_str() {
        "shields.status" => ("state", json!({}), None),
        "shields.setEnabled" => {
            let Some(enabled) = ctx.params.get("enabled").and_then(Value::as_bool) else {
                ctx.err(ControlError::bad_request(
                    "Parameter 'enabled' must be a boolean.",
                ));
                return;
            };
            (
                "setEnabled",
                json!({ "enabled": enabled }),
                Some(json!({ "enabled": enabled })),
            )
        }
        "shields.setList" => {
            let (Some(id), Some(enabled)) = (
                str_opt(&ctx.params, "id"),
                ctx.params.get("enabled").and_then(Value::as_bool),
            ) else {
                ctx.err(ControlError::bad_request(
                    "shields.setList requires id and enabled.",
                ));
                return;
            };
            (
                "setList",
                json!({ "id": id, "enabled": enabled }),
                Some(json!({ "id": id, "enabled": enabled })),
            )
        }
        "shields.addList" => {
            let (Some(url), Some(title)) =
                (str_opt(&ctx.params, "url"), str_opt(&ctx.params, "title"))
            else {
                ctx.err(ControlError::bad_request(
                    "shields.addList requires url and title.",
                ));
                return;
            };
            ("addList", json!({ "url": url, "title": title }), None)
        }
        "shields.removeList" => {
            let Some(id) = str_opt(&ctx.params, "id") else {
                ctx.err(ControlError::bad_request("Parameter 'id' is required."));
                return;
            };
            (
                "removeList",
                json!({ "id": id }),
                Some(json!({ "removed": true, "id": id })),
            )
        }
        "shields.setAllowed" => {
            let (Some(host), Some(allowed)) = (
                str_opt(&ctx.params, "host"),
                ctx.params.get("allowed").and_then(Value::as_bool),
            ) else {
                ctx.err(ControlError::bad_request(
                    "shields.setAllowed requires host and allowed.",
                ));
                return;
            };
            (
                "setAllowed",
                json!({ "host": host, "allowed": allowed }),
                Some(json!({ "host": host, "allowed": allowed })),
            )
        }
        "shields.userFilters" => ("userFilters", json!({}), None),
        "shields.setUserFilters" => {
            let Some(text) = ctx.params.get("text").and_then(Value::as_str) else {
                ctx.err(ControlError::bad_request(
                    "Parameter 'text' must be a string.",
                ));
                return;
            };
            (
                "setUserFilters",
                json!({ "text": text }),
                Some(json!({ "ok": true })),
            )
        }
        _ => {
            ctx.err(ControlError::unknown_method(&ctx.method));
            return;
        }
    };

    let (tx, rx) = futures::channel::oneshot::channel::<Value>();
    bay_platform::privacy::content_blocker(cmd, args, move |answer| {
        let _ = tx.send(answer);
    });
    cx.spawn(async move |cx| {
        let answer = rx.await.unwrap_or_else(|_| json!({ "error": "cancelled" }));
        if !cx.update(|cx| ctx.active(&shell, cx)) {
            ctx.err(ControlError::control_off());
            return;
        }
        if let Some(error) = answer.get("error").and_then(Value::as_str) {
            ctx.err(ControlError::failed(error));
            return;
        }
        ctx.ok(echo.unwrap_or(answer));
    })
    .detach();
}

fn dispatch_extensions(ctx: DispatchContext, shell: Entity<Shell>, cx: &mut App) {
    if ctx.method == "extensions.executeAction" {
        let Some(ext_id) = str_opt(&ctx.params, "id").map(str::to_owned) else {
            ctx.err(ControlError::bad_request("Parameter 'id' is required."));
            return;
        };
        let window_id = {
            let store = &shell.read(cx).store;
            match resolve_public_window(store, str_opt(&ctx.params, "windowId")) {
                Ok(w) => w,
                Err(err) => {
                    ctx.err(err);
                    return;
                }
            }
        };
        shell.update(cx, |sh, cx| {
            bay_extensions::command(
                &mut sh.store,
                &window_id,
                "openExtension",
                Some(&ext_id),
                cx,
            );
            sh.changed(cx);
        });
        ctx.ok(json!({ "ok": true, "id": ext_id, "windowId": window_id }));
        return;
    }

    let profile = match resolve_profile(&shell, &ctx.params, cx) {
        Ok(p) => p,
        Err(err) => {
            ctx.err(err);
            return;
        }
    };
    match ctx.method.as_str() {
        "extensions.list" => {
            engine_call_reply(
                ctx,
                shell,
                "nn_extensions_list",
                &profile,
                json!({}),
                Ok,
                cx,
            );
        }
        "extensions.setEnabled" => {
            let (Some(id), Some(enabled)) = (
                str_opt(&ctx.params, "id").map(str::to_owned),
                ctx.params.get("enabled").and_then(Value::as_bool),
            ) else {
                ctx.err(ControlError::bad_request(
                    "extensions.setEnabled requires id and enabled.",
                ));
                return;
            };
            engine_call_reply(
                ctx,
                shell,
                "nn_extensions_set_enabled",
                &profile,
                json!({ "id": id, "enabled": enabled }),
                move |_| Ok(json!({ "ok": true, "id": id, "enabled": enabled })),
                cx,
            );
        }
        "extensions.configure" => {
            let Some(id) = str_opt(&ctx.params, "id").map(str::to_owned) else {
                ctx.err(ControlError::bad_request("Parameter 'id' is required."));
                return;
            };
            let mut body = Map::new();
            body.insert("id".into(), json!(id));
            if let Some(pinned) = ctx.params.get("pinned").and_then(Value::as_bool) {
                body.insert("pinned".into(), json!(pinned));
            }
            if let Some(access) = str_opt(&ctx.params, "siteAccess") {
                let Some(access) = site_access_named(access) else {
                    ctx.err(ControlError::bad_request(
                        "siteAccess must be ON_ALL_SITES, ON_SPECIFIC_SITES, or ON_CLICK.",
                    ));
                    return;
                };
                body.insert("siteAccess".into(), json!(access.as_str()));
            }
            engine_call_reply(
                ctx,
                shell,
                "nn_extensions_configure",
                &profile,
                Value::Object(body),
                move |_| Ok(json!({ "ok": true, "id": id })),
                cx,
            );
        }
        "extensions.reload" => {
            let Some(id) = str_opt(&ctx.params, "id").map(str::to_owned) else {
                ctx.err(ControlError::bad_request("Parameter 'id' is required."));
                return;
            };
            engine_call_reply(
                ctx,
                shell,
                "nn_extensions_reload",
                &profile,
                json!({ "id": id }),
                move |_| Ok(json!({ "ok": true, "id": id })),
                cx,
            );
        }
        _ => ctx.err(ControlError::unknown_method(&ctx.method)),
    }
}

fn dispatch_extension_uninstall(ctx: DispatchContext, shell: Entity<Shell>, cx: &mut App) {
    let Some(id) = str_opt(&ctx.params, "id").map(str::to_owned) else {
        ctx.err(ControlError::bad_request("Parameter 'id' is required."));
        return;
    };
    let profile = match resolve_profile(&shell, &ctx.params, cx) {
        Ok(p) => p,
        Err(err) => {
            ctx.err(err);
            return;
        }
    };
    let mut options = ConfirmOptions::new(
        "Uninstall extension?",
        &format!("A command in the terminal asked to uninstall the extension “{id}”."),
        "Uninstall",
    );
    options.cancel_title = Some("Cancel".to_owned());
    options.destructive = true;
    crate::prompts::confirm(options, cx, move |confirmed, _, cx| {
        if !ctx.active(&shell, cx) {
            ctx.err(ControlError::control_off());
            return;
        }
        if !confirmed {
            ctx.ok(json!({ "uninstalled": false, "id": id }));
            return;
        }
        engine_call_reply(
            ctx,
            shell,
            "nn_extensions_uninstall",
            &profile,
            json!({ "id": id }),
            move |_| Ok(json!({ "uninstalled": true, "id": id })),
            cx,
        );
    });
}

fn media_target<'a>(
    store: &bay_state::Browser,
    tab_id: &str,
    live: Option<&'a crate::app::Live>,
) -> Result<&'a crate::app::Live, ControlError> {
    if !store
        .tabs
        .get(tab_id)
        .is_some_and(|t| is_public_tab(store, t))
    {
        return Err(ControlError::bad_request(format!(
            "No non-private tab '{tab_id}' exists."
        )));
    }
    live.ok_or_else(|| ControlError::refused("The tab isn’t loaded."))
}

fn dispatch_media(ctx: DispatchContext, shell: &Entity<Shell>, cx: &mut App) {
    match ctx.method.as_str() {
        "media.list" => {
            let sh = shell.read(cx);
            let media = sh.media.state.describe_public(&sh.store);
            ctx.ok(json!({ "media": media }));
        }
        "media.control" => {
            let (Some(tab_id), Some(action)) = (
                str_opt(&ctx.params, "tabId"),
                str_opt(&ctx.params, "action"),
            ) else {
                ctx.err(ControlError::bad_request(
                    "media.control requires tabId and action.",
                ));
                return;
            };
            if !matches!(
                action,
                "play"
                    | "pause"
                    | "nexttrack"
                    | "previoustrack"
                    | "seekforward"
                    | "seekbackward"
                    | "seekto"
            ) {
                ctx.err(ControlError::bad_request(
                    "Unsupported media action (use play, pause, nexttrack, previoustrack, seekforward, seekbackward, or seekto).",
                ));
                return;
            }
            let seconds = ctx
                .params
                .get("seconds")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let sh = shell.read(cx);
            let live = match media_target(&sh.store, tab_id, sh.live(tab_id)) {
                Ok(live) => live,
                Err(error) => return ctx.err(error),
            };
            bay_platform::media::command(live.page(), action, seconds);
            ctx.note_tabs([tab_id.to_owned()], cx);
            ctx.ok(json!({ "ok": true, "tabId": tab_id, "action": action }));
        }
        "media.pauseAll" => {
            let wid = match resolve_public_window(
                &shell.read(cx).store,
                str_opt(&ctx.params, "windowId"),
            ) {
                Ok(w) => w,
                Err(err) => {
                    ctx.err(err);
                    return;
                }
            };
            let paused = {
                let sh = shell.read(cx);
                let ids = sh.media.state.pause_all(&sh.store, &wid);
                for id in &ids {
                    if let Some(live) = sh.live(id) {
                        bay_platform::media::command(live.page(), "pause", 0.0);
                    }
                }
                ids
            };
            let count = paused.len();
            ctx.note_tabs(paused, cx);
            ctx.ok(json!({ "paused": count, "windowId": wid }));
        }
        "media.pip" => {
            let Some(tab_id) = str_opt(&ctx.params, "tabId").map(str::to_owned) else {
                ctx.err(ControlError::bad_request("Parameter 'tabId' is required."));
                return;
            };
            let mode = str_opt(&ctx.params, "mode").unwrap_or("toggle");
            if !matches!(mode, "toggle" | "enter" | "exit") {
                ctx.err(ControlError::bad_request(
                    "mode must be 'toggle', 'enter', or 'exit'.",
                ));
                return;
            }
            let sh = shell.read(cx);
            let live = match media_target(&sh.store, &tab_id, sh.live(&tab_id)) {
                Ok(live) => live,
                Err(error) => return ctx.err(error),
            };
            match mode {
                "enter" => {
                    let (tx, rx) = futures::channel::oneshot::channel();
                    bay_platform::media::request_pip(live.page(), move |ok| {
                        let _ = tx.send(ok);
                    });
                    let shell = shell.clone();
                    cx.spawn(async move |cx| {
                        let ok = rx.await.unwrap_or(false);
                        cx.update(|cx| {
                            if !ctx.active(&shell, cx) {
                                return ctx.err(ControlError::control_off());
                            }
                            if !ok {
                                return ctx.err(ControlError::failed(
                                    "Couldn’t enter Picture in Picture.",
                                ));
                            }
                            ctx.note_tabs([tab_id.clone()], cx);
                            ctx.ok(json!({"ok":true,"tabId":tab_id}));
                        });
                    })
                    .detach();
                    return;
                }
                "exit" => bay_platform::media::exit_pip(live.page()),
                _ => {
                    shell.update(cx, |sh, cx| {
                        sh.with_media(|m| bay_media::toggle_pip(m, &tab_id));
                        sh.changed(cx);
                    });
                }
            }
            ctx.note_tabs([tab_id.clone()], cx);
            ctx.ok(json!({ "ok": true, "tabId": tab_id }));
        }
        "media.cast" => {
            let Some(action) = str_opt(&ctx.params, "action") else {
                ctx.err(ControlError::bad_request(
                    "Parameter 'action' ('toggle' or 'stop') is required.",
                ));
                return;
            };
            let wid = match resolve_public_window(
                &shell.read(cx).store,
                str_opt(&ctx.params, "windowId"),
            ) {
                Ok(w) => w,
                Err(err) => {
                    ctx.err(err);
                    return;
                }
            };
            match action {
                "toggle" => {
                    shell.update(cx, |sh, cx| {
                        sh.with_media(|m| bay_media::toggle_cast(m, Some(&wid)));
                        sh.changed(cx);
                    });
                    ctx.ok(json!({ "ok": true, "windowId": wid }));
                }
                "stop" => {
                    let Some(route_id) = str_opt(&ctx.params, "routeId") else {
                        ctx.err(ControlError::bad_request(
                            "media.cast stop requires routeId.",
                        ));
                        return;
                    };
                    let sh = shell.read(cx);
                    let space_id = sh
                        .store
                        .windows
                        .get(&wid)
                        .map(|w| w.space_id.clone())
                        .unwrap_or_else(|| sh.store.settings.default_space_id().to_owned());
                    let profile = sh.store.engine_profile(&space_id);
                    bay_platform::media::stop_cast_route(sh.chrome(&wid), &profile, route_id);
                    ctx.ok(json!({ "ok": true, "routeId": route_id }));
                }
                _ => ctx.err(ControlError::bad_request(
                    "action must be 'toggle' or 'stop'.",
                )),
            }
        }
        _ => ctx.err(ControlError::unknown_method(&ctx.method)),
    }
}

fn saved(saved: bool, reply: Value) -> Result<Value, ControlError> {
    saved
        .then_some(reply)
        .ok_or_else(|| ControlError::failed("Couldn’t save the change."))
}

fn dispatch_boosts(ctx: DispatchContext, cx: &mut App) {
    bay_library::library::start(cx);
    match ctx.method.as_str() {
        "boosts.list" => {
            let Some(st) = bay_library::library::state(cx) else {
                ctx.ok(json!({ "enabled": false, "boosts": [] }));
                return;
            };
            let rows: Vec<Value> = st
                .boosts
                .rows()
                .into_iter()
                .map(|r| {
                    json!({
                        "id": r.id,
                        "host": r.host,
                        "name": r.name,
                        "enabled": r.enabled,
                        "summary": r.summary,
                        "createdAt": r.created_at,
                    })
                })
                .collect();
            ctx.ok(json!({
                "enabled": st.boosts.on(),
                "boosts": rows,
            }));
        }
        "boosts.setGlobal" => {
            let Some(enabled) = ctx.params.get("enabled").and_then(Value::as_bool) else {
                ctx.err(ControlError::bad_request(
                    "Parameter 'enabled' must be a boolean.",
                ));
                return;
            };
            let committed = bay_library::library::try_change_boosts(cx, |doc| {
                doc.set_on(enabled);
                true
            });
            ctx.complete(saved(committed, json!({ "enabled": enabled })));
        }
        "boosts.setEnabled" => {
            let (Some(id), Some(enabled)) = (
                str_opt(&ctx.params, "id").map(str::to_owned),
                ctx.params.get("enabled").and_then(Value::as_bool),
            ) else {
                ctx.err(ControlError::bad_request(
                    "boosts.setEnabled requires id and enabled.",
                ));
                return;
            };
            let now = now_ms();
            let committed = bay_library::library::try_change_boosts(cx, |doc| {
                doc.set_enabled(&id, enabled, now)
            });
            ctx.complete(saved(
                committed,
                json!({"ok":true,"id":id,"enabled":enabled}),
            ));
        }
        "boosts.delete" => {
            let Some(id) = str_opt(&ctx.params, "id").map(str::to_owned) else {
                ctx.err(ControlError::bad_request("Parameter 'id' is required."));
                return;
            };
            let committed = bay_library::library::try_change_boosts(cx, |doc| doc.delete(&id));
            ctx.complete(saved(committed, json!({"deleted":true,"id":id})));
        }
        _ => ctx.err(ControlError::unknown_method(&ctx.method)),
    }
}

fn easel_space(b: &bay_state::Browser, params: &Value) -> Result<String, ControlError> {
    let requested = params
        .get("spaceId")
        .map(|id| {
            id.as_str()
                .ok_or_else(|| ControlError::bad_request("Invalid space ID."))
        })
        .transpose()?;
    resolve_public_space(b, requested)
}

fn rename_needed(data: &LibraryData, id: &str, title: &str) -> Result<bool, ControlError> {
    if title.trim().is_empty() {
        return Err(ControlError::bad_request("Enter an Easel title."));
    }
    let easel = data
        .easels
        .get(id)
        .ok_or_else(|| ControlError::bad_request("No such Easel."))?;
    Ok(easel.title != title.trim())
}

fn saved_easel(
    data: Option<&LibraryData>,
    id: &str,
    committed: bool,
) -> Result<Value, ControlError> {
    let easel = data
        .filter(|_| committed)
        .and_then(|data| data.easels.get(id))
        .ok_or_else(|| ControlError::failed("Couldn’t save the Easel."))?;
    Ok(json!({"id":id,"title":easel.title,"spaceId":easel.space_id,"url":easel_url(id)}))
}

fn dispatch_easels(ctx: DispatchContext, shell: &Entity<Shell>, cx: &mut App) {
    bay_library::library::start(cx);
    match ctx.method.as_str() {
        "easels.list" => {
            let Some(st) = bay_library::library::state(cx) else {
                ctx.ok(json!({ "easels": [], "mediaCount": 0 }));
                return;
            };
            let easels: Vec<Value> = st
                .data
                .easels
                .values()
                .map(|e| {
                    json!({
                        "id": e.id,
                        "title": e.title,
                        "spaceId": e.space_id,
                        "url": easel_url(&e.id),
                        "itemCount": e.items.len(),
                        "createdAt": e.created_at,
                        "updatedAt": e.updated_at,
                    })
                })
                .collect();
            ctx.ok(json!({
                "easels": easels,
                "mediaCount": st.data.media.len(),
            }));
        }
        "easels.create" => {
            let title = str_opt(&ctx.params, "title")
                .unwrap_or("Untitled Easel")
                .to_owned();
            let open = ctx
                .params
                .get("open")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let store = &shell.read(cx).store;
            let space_id = match easel_space(store, &ctx.params) {
                Ok(space) => space,
                Err(error) => return ctx.err(error),
            };
            let id = store.new_id("easel");
            let now = store.now();
            let committed = bay_library::library::change(cx, |data| {
                data.create_easel(id.clone(), &space_id, &title, now);
                true
            });
            let created = match saved_easel(
                bay_library::library::state(cx).map(|st| &*st.data),
                &id,
                committed,
            ) {
                Ok(easel) => easel,
                Err(error) => return ctx.err(error),
            };
            let url = easel_url(&id);
            if open
                && let Ok(wid) =
                    resolve_public_window(&shell.read(cx).store, str_opt(&ctx.params, "windowId"))
            {
                let open_url = url.clone();
                update_store(shell, cx, |b| {
                    let _ = b.new_tab(
                        &wid,
                        bay_state::store::NewTab {
                            url: Some(open_url),
                            ..Default::default()
                        },
                    );
                });
            }
            ctx.ok(json!({
                "easel": created,
                "url": url,
            }));
        }
        "easels.rename" => {
            let (Some(id), Some(title)) = (
                str_opt(&ctx.params, "id").map(str::to_owned),
                str_opt(&ctx.params, "title").map(str::to_owned),
            ) else {
                ctx.err(ControlError::bad_request(
                    "easels.rename requires id and title.",
                ));
                return;
            };
            let Some(st) = bay_library::library::state(cx).filter(|s| s.error.is_none()) else {
                return ctx.err(ControlError::failed("Couldn’t read the library."));
            };
            let committed = match rename_needed(&st.data, &id, &title) {
                Ok(false) => true,
                Ok(true) => bay_library::library::change(cx, |data| {
                    data.rename_easel(&id, &title, now_ms())
                }),
                Err(error) => return ctx.err(error),
            };
            ctx.complete(saved(committed, json!({"ok":true,"id":id})));
        }
        "easels.duplicate" => {
            let Some(id) = str_opt(&ctx.params, "id").map(str::to_owned) else {
                ctx.err(ControlError::bad_request("Parameter 'id' is required."));
                return;
            };
            let store = &shell.read(cx).store;
            let new_id = store.new_id("easel");
            let now = store.now();
            let mut seq = 0;
            let committed = bay_library::library::change(cx, |data| {
                data.duplicate_easel(
                    &id,
                    new_id.clone(),
                    || {
                        seq += 1;
                        format!("item-{new_id}-{seq}")
                    },
                    now,
                )
                .is_some()
            });
            ctx.complete(
                saved_easel(
                    bay_library::library::state(cx).map(|st| &*st.data),
                    &new_id,
                    committed,
                )
                .map(|easel| json!({"easel":easel})),
            );
        }
        "easels.delete" => {
            let Some(id) = str_opt(&ctx.params, "id").map(str::to_owned) else {
                ctx.err(ControlError::bad_request("Parameter 'id' is required."));
                return;
            };
            let committed = bay_library::library::change(cx, |data| data.delete_easel(&id));
            ctx.complete(saved(committed, json!({"deleted":true,"id":id})));
        }
        "easels.export" => {
            let Some(id) = str_opt(&ctx.params, "id") else {
                ctx.err(ControlError::bad_request("Parameter 'id' is required."));
                return;
            };
            let exported = bay_library::library::state(cx)
                .and_then(|st| st.data.easels.get(id))
                .and_then(|e| serde_json::to_value(e).ok());
            let Some(easel) = exported else {
                ctx.err(ControlError::bad_request(format!(
                    "No easel '{id}' exists."
                )));
                return;
            };
            ctx.ok(json!({ "easel": easel }));
        }
        _ => ctx.err(ControlError::unknown_method(&ctx.method)),
    }
}

fn live_folder(params: &Value) -> Result<&str, ControlError> {
    let id = str_opt(params, "folderId")
        .ok_or_else(|| ControlError::bad_request("Parameter 'folderId' is required."))?;
    if bay_live_ui::folder_name(id).is_none() {
        return Err(ControlError::bad_request("No such folder."));
    }
    Ok(id)
}

fn dispatch_live(ctx: DispatchContext, shell: &Entity<Shell>, cx: &mut App) {
    match ctx.method.as_str() {
        "live.list" => {
            let req_space = str_opt(&ctx.params, "spaceId");
            let folders: Vec<Value> = bay_live_ui::read(|state| {
                state
                    .folder_order
                    .iter()
                    .filter_map(|id| state.folders.get(id))
                    .filter(|f| req_space.is_none_or(|s| f.space_id == s))
                    .map(|f| {
                        let items = state.items_of(&f.id);
                        json!({
                            "id": f.id,
                            "spaceId": f.space_id,
                            "name": f.name,
                            "icon": f.icon,
                            "collapsed": f.collapsed,
                            "sources": f.sources,
                            "itemCount": items.len(),
                            "createdAt": f.created_at,
                        })
                    })
                    .collect()
            });
            ctx.ok(json!({ "folders": folders }));
        }
        "live.items" => {
            let Some(fid) = str_opt(&ctx.params, "folderId") else {
                ctx.err(ControlError::bad_request(
                    "Parameter 'folderId' is required.",
                ));
                return;
            };
            let result = bay_live_ui::read(|state| {
                if !state.folders.contains_key(fid) {
                    return None;
                }
                let items: Vec<Value> = state
                    .items_of(fid)
                    .iter()
                    .map(|item| {
                        json!({
                            "id": item.id,
                            "source": item.source,
                            "url": item.url,
                            "title": item.title,
                            "subtitle": item.subtitle,
                            "updatedAt": item.updated_at,
                            "unread": state.is_unread(fid, &item.id),
                        })
                    })
                    .collect();
                Some(items)
            });
            let Some(items) = result else {
                ctx.err(ControlError::bad_request(format!(
                    "No live folder '{fid}' exists."
                )));
                return;
            };
            ctx.ok(json!({ "folderId": fid, "items": items }));
        }
        "live.refresh" => {
            if let Some(fid) = str_opt(&ctx.params, "folderId") {
                bay_live_ui::refresh_folder(fid, cx);
                ctx.ok(json!({ "refreshed": true, "folderId": fid }));
            } else if let Some(source) = str_opt(&ctx.params, "source") {
                bay_live_ui::refresh_source(source, cx);
                ctx.ok(json!({ "refreshed": true, "source": source }));
            } else {
                let ids: Vec<String> = bay_live_ui::read(|st| st.folder_order.clone());
                for fid in &ids {
                    bay_live_ui::refresh_folder(fid, cx);
                }
                ctx.ok(json!({ "refreshed": true, "count": ids.len() }));
            }
        }
        "live.rename" => {
            let fid = match live_folder(&ctx.params) {
                Ok(id) => id,
                Err(error) => return ctx.err(error),
            };
            let Some(name) = str_opt(&ctx.params, "name").filter(|s| !s.trim().is_empty()) else {
                return ctx.err(ControlError::bad_request("Enter a folder name."));
            };
            let wid =
                resolve_public_window(&shell.read(cx).store, str_opt(&ctx.params, "windowId"))
                    .unwrap_or_default();
            let host = bay_live_ui::host(cx);
            bay_live_ui::rename_folder(&host, &wid, fid, name, cx);
            ctx.ok(json!({ "ok": true, "folderId": fid }));
        }
        "live.delete" => {
            let fid = match live_folder(&ctx.params) {
                Ok(id) => id,
                Err(error) => return ctx.err(error),
            };
            let host = bay_live_ui::host(cx);
            bay_live_ui::delete_folder(&host, fid, cx);
            ctx.ok(json!({ "deleted": true, "folderId": fid }));
        }
        _ => ctx.err(ControlError::unknown_method(&ctx.method)),
    }
}

fn dispatch_sync(ctx: DispatchContext) {
    match ctx.method.as_str() {
        "sync.status" => {
            let ui = crate::sync::ui();
            ctx.ok(json!({
                "enabled": ui.enabled,
                "status": format!("{:?}", ui.status),
                "lastSyncedAt": ui.last_synced_at,
                "pending": ui.pending,
                "error": ui.error,
                "deviceCount": ui.devices.len(),
                "relay": ui.relay,
            }));
        }
        "sync.now" => {
            let Some(handle) = crate::sync::handle() else {
                ctx.ok(json!({ "triggered": false }));
                return;
            };
            if !handle.ui().enabled {
                ctx.err(ControlError::refused("Bay Sync is not enabled."));
                return;
            }
            drop(handle.sync_now());
            ctx.ok(json!({ "triggered": true }));
        }
        _ => ctx.err(ControlError::unknown_method(&ctx.method)),
    }
}

fn engine_answer(method: &str, answer: Option<Value>) -> Result<Value, ControlError> {
    let answer = answer
        .filter(Value::is_object)
        .ok_or_else(|| ControlError::failed("No engine reply."))?;
    if let Some(error) = answer.get("error") {
        return Err(ControlError::failed(
            error.as_str().unwrap_or("Engine request failed."),
        ));
    }
    if answer["ok"] == false
        || (matches!(
            method,
            "sites.set"
                | "sites.reset"
                | "sites.setZoom"
                | "extensions.setEnabled"
                | "extensions.configure"
                | "extensions.reload"
                | "extensions.uninstall"
        ) && answer["ok"] != true)
    {
        return Err(ControlError::failed("Engine request refused."));
    }
    Ok(answer)
}

fn engine_call_reply(
    ctx: DispatchContext,
    shell: Entity<Shell>,
    service: &str,
    profile: &str,
    args: Value,
    success: impl FnOnce(Value) -> Result<Value, ControlError> + 'static,
    cx: &mut App,
) {
    let (tx, rx) = futures::channel::oneshot::channel::<Value>();
    shell
        .read(cx)
        .engine
        .send(service, profile, args, move |answer| {
            let _ = tx.send(answer);
        });
    cx.spawn(async move |cx| {
        let answer = rx.await.ok();
        if !cx.update(|cx| ctx.active(&shell, cx)) {
            return ctx.err(ControlError::control_off());
        }
        ctx.complete(engine_answer(&ctx.method, answer).and_then(success));
    })
    .detach();
}

fn resolve_profile(
    shell: &Entity<Shell>,
    params: &Value,
    cx: &App,
) -> Result<String, ControlError> {
    let store = &shell.read(cx).store;
    let sid = resolve_public_space(store, str_opt(params, "spaceId"))?;
    Ok(store.engine_profile(&sid))
}

fn str_opt<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_rejections_and_cancellation_cannot_confirm_mutations() {
        for method in [
            "sites.set",
            "sites.reset",
            "sites.setZoom",
            "sites.clearData",
            "extensions.setEnabled",
            "extensions.configure",
            "extensions.reload",
            "extensions.uninstall",
        ] {
            for answer in [
                None,
                Some(json!({"error":"refused"})),
                Some(json!({"ok":false})),
                Some(Value::Null),
            ] {
                assert!(engine_answer(method, answer).is_err(), "{method}");
            }
        }
        assert!(engine_answer("sites.set", Some(json!({"ok":true}))).is_ok());
        assert!(
            site_request(
                "sites.set",
                &json!({"origin":"https://example.com","type":"unknown"})
            )
            .is_err()
        );
        for method in ["sites.set", "sites.get", "sites.reset", "sites.clearData"] {
            assert!(site_request(method, &json!({"origin":"invalid","type":"camera"})).is_err());
        }
        assert!(
            site_request(
                "sites.set",
                &json!({"origin":"https://example.com","type":"camera"})
            )
            .is_ok()
        );
    }

    #[test]
    fn a_site_is_cleared_only_when_its_cookies_and_storage_went() {
        for answer in [
            json!({"cookies":3,"storage":false}),
            json!({"cookies":null,"storage":true}),
            json!({"cookies":true,"storage":true}),
            json!({"storage":true}),
        ] {
            assert!(
                cleared_site(answer.clone(), "https://a.test").is_err(),
                "{answer}"
            );
        }
        let answer = json!({"cookies":0,"storage":true});
        assert_eq!(
            cleared_site(answer.clone(), "https://a.test").unwrap(),
            json!({"cleared":true,"origin":"https://a.test","result":answer})
        );
    }

    #[test]
    fn failed_saves_never_publish_the_proposed_edit() {
        for reply in [
            json!({"enabled":true}),
            json!({"deleted":true}),
            json!({"ok":true}),
        ] {
            assert!(saved(false, reply).is_err());
        }
    }

    #[test]
    fn unloaded_public_tabs_and_stale_folders_refuse_commands() {
        let mut b = bay_state::Browser::new(bay_state::store::resolve_typed, || 1.);
        let window = b.create_window(Default::default());
        let tab = b.new_tab(&window, Default::default()).unwrap();
        assert!(is_public_tab(&b, &b.tabs[&tab]));
        assert!(media_target(&b, &tab, None).is_err());
        assert!(live_folder(&json!({"folderId":"gone","name":"New"})).is_err());
        assert!(live_folder(&json!({"folderId":"gone"})).is_err());
    }

    #[test]
    fn summaries_omit_unavailable_counts() {
        let list = json!({"passwords":[{},{}]});
        assert_eq!(password_summary(&list, None).unwrap(), json!({"count":2}));
        assert_eq!(
            password_summary(&list, Some(&json!({"origins":["a"]}))).unwrap(),
            json!({"count":2,"neverSavedCount":1})
        );
    }

    #[test]
    fn confirmed_delete_rechecks_the_remaining_spaces() {
        let mut b = bay_state::Browser::new(bay_state::store::resolve_typed, || 1.);
        let default = b.settings.default_space_id().to_owned();
        let other = b.create_space("work", None, None, None, None);
        delete_space(&mut b, &other).unwrap();
        assert!(delete_space(&mut b, &default).is_err());
        assert!(delete_space(&mut b, &other).is_err());
    }

    #[test]
    fn easel_ids_and_titles_survive_same_tick_edits() {
        let b = bay_state::Browser::new(bay_state::store::resolve_typed, || 1.);
        let mut data = bay_runtime::library::doc::LibraryData::default();
        let a = data.create_easel(b.new_id("easel"), "work", "A", b.now());
        let copy = data
            .duplicate_easel(&a, b.new_id("easel"), || b.new_id("item"), b.now())
            .unwrap();
        assert_ne!(a, copy);
        assert_eq!(data.easels.len(), 2);
        for id in [&a, &copy] {
            assert!(saved_easel(Some(&data), id, false).is_err());
            assert!(saved_easel(None, id, true).is_err());
            assert_eq!(saved_easel(Some(&data), id, true).unwrap()["id"], *id);
        }
        assert!(!rename_needed(&data, &a, " A ").unwrap());
        assert!(rename_needed(&data, &a, " ").is_err());
        assert!(rename_needed(&data, "gone", "A").is_err());
        assert!(easel_space(&b, &json!({"spaceId":"gone"})).is_err());
        assert!(easel_space(&b, &json!({"spaceId":""})).is_err());
        assert!(easel_space(&b, &json!({})).is_ok());
    }
}
