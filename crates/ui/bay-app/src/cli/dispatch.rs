//! Full 18-area live dispatcher for `BayControl.sock` inside `bay-app`.
//!
//! Routes synchronous `bay_state::Browser` mutations through `bay_runtime::control::{ops, apply}`
//! via `update_store(&shell, cx, ...)`, executes host post-effects cleanly on GPUI's main thread,
//! gates destructive actions (`spaces.delete`, `extensions.uninstall`) through in-app
//! confirmations, and dispatches async engine/subsystem operations (`history.search` via
//! `nn_history_query`, `sites.*`, `shields.*`, `extensions.*`, `downloads.*`, `media.*`,
//! `boosts.*`, `easels.*`, `live.*`, `sync.*`, `passwords.summary`, `autofill.summary`).

use std::collections::HashMap;
use std::future::Future;
use std::time::{SystemTime, UNIX_EPOCH};

use bay_engine::api::Service;
use bay_engine::api::calls::{
    AutofillAddresses, AutofillCards, ExtensionsConfigure, ExtensionsList, ExtensionsReload,
    ExtensionsSetEnabled, ExtensionsUninstall, HistoryPage, HistoryQuery, Origins,
    PasswordsExceptions, PasswordsList, SiteDataClear, SiteSettingsGet, SiteSettingsOrigins,
    SiteSettingsReset, SiteSettingsSet, ZoomList, ZoomSet,
};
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
use serde_json::{Value, json};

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

#[derive(Clone)]
struct Responder {
    connection_id: u64,
    id: Value,
    method: String,
    reply: ControlReply,
}

impl Responder {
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

    fn spawn_reply<Fut, F>(self, shell: Entity<Shell>, fut: Fut, cx: &mut App, finish: F)
    where
        Fut: Future + 'static,
        F: FnOnce(Fut::Output, &Self, &Entity<Shell>, &mut App) -> Result<Value, ControlError>
            + 'static,
    {
        cx.spawn(async move |cx| {
            let output = fut.await;
            cx.update(|cx| {
                if !self.active(&shell, cx) {
                    return self.err(ControlError::control_off());
                }
                self.complete(finish(output, &self, &shell, cx));
            });
        })
        .detach();
    }

    fn engine_ok(
        self,
        shell: Entity<Shell>,
        profile: &str,
        service: impl Service,
        value: Value,
        cx: &mut App,
    ) {
        self.engine_call(shell, profile, service, move |_| Ok(value), cx);
    }

    fn engine_call(
        self,
        shell: Entity<Shell>,
        profile: &str,
        service: impl Service,
        success: impl FnOnce(Value) -> Result<Value, ControlError> + 'static,
        cx: &mut App,
    ) {
        let (tx, rx) = futures::channel::oneshot::channel::<Value>();
        shell.read(cx).engine.send(
            service.to(profile),
            Box::new(move |answer| {
                let _ = tx.send(answer);
            }),
        );
        self.spawn_reply(
            shell,
            async move { rx.await.ok() },
            cx,
            move |answer, this, _, _| engine_answer(&this.method, answer).and_then(success),
        );
    }
}

impl DispatchContext {
    fn responder(&self) -> Responder {
        Responder {
            connection_id: self.connection_id,
            id: self.id.clone(),
            method: self.method.clone(),
            reply: self.reply.clone(),
        }
    }

    fn note_tabs(&self, tabs: impl IntoIterator<Item = String>, cx: &mut App) {
        self.responder().note_tabs(tabs, cx);
    }

    fn complete(&self, result: Result<Value, ControlError>) {
        self.responder().complete(result);
    }

    fn ok(&self, value: Value) {
        self.responder().ok(value);
    }

    fn err(&self, error: ControlError) {
        self.responder().err(error);
    }
}

/// Dispatches any Phase 1 method (everything except Phase 0 `hello`/`ping`/`methods`/`caller`/
/// `control.devtoolsEndpoint`/`plugins.*`).
pub(super) fn dispatch(ctx: DispatchContext, cx: &mut App) {
    let Some(shell) = state(cx).map(|s| s.shell.clone()) else {
        ctx.err(ControlError::control_off());
        return;
    };

    let async_res: Option<Result<(), ControlError>> = match ctx.method.as_str() {
        "apply" => {
            dispatch_apply(&ctx, &shell, cx);
            return;
        }
        "workspace.cleanUp" => Some(dispatch_workspace_cleanup(&ctx, &shell, cx)),
        "spaces.delete" => Some(dispatch_space_delete(&ctx, shell.clone(), cx)),
        "extensions.uninstall" => Some(dispatch_extension_uninstall(&ctx, shell.clone(), cx)),
        "commands.list" => {
            ctx.ok(list_commands_json(crate::commands::runs));
            return;
        }
        "commands.run" => {
            ctx.complete(dispatch_command_run(&ctx, &shell, cx));
            return;
        }
        "history.clear" => Some(dispatch_history_clear(&ctx, shell.clone(), cx)),
        "history.search" => Some(dispatch_history_search(&ctx, shell.clone(), cx)),
        "downloads.pause" | "downloads.resume" | "downloads.cancel" | "downloads.reveal" => {
            Some(dispatch_download_action(&ctx, &shell, cx))
        }
        m if m.starts_with("sites.") || matches!(m, "passwords.summary" | "autofill.summary") => {
            Some(dispatch_sites(&ctx, shell.clone(), cx))
        }
        m if m.starts_with("shields.") => Some(dispatch_shields(&ctx, shell.clone(), cx)),
        m if m.starts_with("extensions.") => Some(dispatch_extensions(&ctx, shell.clone(), cx)),
        m if m.starts_with("media.") => Some(dispatch_media(&ctx, &shell, cx)),
        m if m.starts_with("boosts.") => {
            ctx.complete(dispatch_boosts(&ctx.method, &ctx.params, cx));
            return;
        }
        m if m.starts_with("easels.") => {
            ctx.complete(dispatch_easels(&ctx.method, &ctx.params, &shell, cx));
            return;
        }
        m if m.starts_with("live.") => {
            ctx.complete(dispatch_live(&ctx.method, &ctx.params, &shell, cx));
            return;
        }
        m if m.starts_with("sync.") => {
            ctx.complete(dispatch_sync(&ctx.method));
            return;
        }
        _ => None,
    };
    if let Some(res) = async_res {
        if let Err(err) = res {
            ctx.err(err);
        }
        return;
    }

    // Pure synchronous `bay_state::Browser` reads and mutations.
    let want_usage = bool_opt(&ctx.params, "usage").unwrap_or(false)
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

fn dispatch_apply(ctx: &DispatchContext, shell: &Entity<Shell>, cx: &mut App) {
    let facts = collect_runtime_facts(shell, cx);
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
            super::events::on_store_changed(shell, cx);
            ctx.note_tabs(out.controlled_tabs, cx);
            apply_post_effects(shell, &out.effects, cx);
            ctx.ok(out.value);
        }
        Err(err) => ctx.err(err),
    }
}

fn dispatch_workspace_cleanup(
    ctx: &DispatchContext,
    shell: &Entity<Shell>,
    cx: &mut App,
) -> Result<(), ControlError> {
    let (window, space, after) = {
        let b = &shell.read(cx).store;
        let window = resolve_public_window(b, str_opt(&ctx.params, "windowId"))?;
        let space = resolve_public_space(
            b,
            Some(str_opt(&ctx.params, "spaceId").unwrap_or(&b.windows[&window].space_id)),
        )?;
        let after = ctx.params.get("inactiveForMs").and_then(Value::as_f64);
        if after.is_some_and(|ms| ms < 0.) {
            return Err(ControlError::bad_request(
                "inactiveForMs must be nonnegative.",
            ));
        }
        (window, space, after)
    };
    let source = if after == Some(0.) {
        bay_state::model::CleanupSource::Clear
    } else {
        bay_state::model::CleanupSource::Inactive
    };
    let reply = ctx.responder();
    shell.update(cx, |shell, _| {
        let wid = window.clone();
        shell.queue_archive(
            &window,
            &space,
            source,
            None,
            after,
            Some(Box::new(move |count| {
                reply.ok(json!({ "cleaned": count, "windowId": wid }));
            })),
        );
    });
    Ok(())
}

fn collect_runtime_facts(shell: &Entity<Shell>, cx: &App) -> HashMap<String, TabRuntimeFacts> {
    let sh = shell.read(cx);
    sh.store
        .tabs
        .iter()
        .filter(|(_, tab)| is_public_tab(&sh.store, tab))
        .map(|(id, _)| (id.clone(), tab_facts(sh, id)))
        .collect()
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
    let f = |k| obj.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    Some(UsageSnapshot {
        browser_mb: f("memory_browser_mb"),
        renderer_mb: f("memory_renderer_mb"),
        gpu_mb: f("memory_gpu_mb"),
        total_mb: f("memory_total_mb"),
        renderers: obj
            .get("memory_renderers")
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32,
        cpu_pct: f("memory_cpu_pct"),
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

fn dispatch_command_run(
    ctx: &DispatchContext,
    shell: &Entity<Shell>,
    cx: &mut App,
) -> Result<Value, ControlError> {
    use bay_runtime::control::commands_policy::CommandTarget;
    let spec = check_command(req_str(&ctx.params, "command")?)?;
    if !crate::commands::runs(spec.name) {
        return Err(ControlError::refused(format!(
            "Command '{}' is not available on this platform.",
            spec.name
        )));
    }
    let command = spec.decode(&ctx.params)?;
    let target = CommandTarget::resolve(&shell.read(cx).store, &ctx.params)?;
    let window_id = target.window();
    shell.update(cx, |sh, cx| {
        target.activate(&mut sh.store)?;
        let result = crate::commands::run_control(sh, window_id, command, cx);
        sh.changed(cx);
        result
    })?;
    let active = shell.read(cx).store.active_tab_id(window_id, None);
    ctx.note_tabs(
        target.tab().map(str::to_owned).into_iter().chain(active),
        cx,
    );
    Ok(json!({ "ok": true, "command": spec.name, "windowId": window_id }))
}

fn confirm_destructive(
    reply: Responder,
    shell: Entity<Shell>,
    mut options: ConfirmOptions,
    declined: Value,
    cx: &mut App,
    on_confirm: impl FnOnce(Responder, Entity<Shell>, &mut App) + 'static,
) {
    options.cancel_title = Some("Cancel".to_owned());
    options.destructive = true;
    crate::prompts::confirm(options, cx, move |confirmed, _, cx| {
        if !reply.active(&shell, cx) {
            return reply.err(ControlError::control_off());
        }
        if !confirmed {
            return reply.ok(declined);
        }
        on_confirm(reply, shell, cx);
    });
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

fn dispatch_space_delete(
    ctx: &DispatchContext,
    shell: Entity<Shell>,
    cx: &mut App,
) -> Result<(), ControlError> {
    let sid = req_str(&ctx.params, "spaceId")?;
    let (space_id, space_name, is_last) = {
        let store = &shell.read(cx).store;
        let id = resolve_public_space(store, Some(sid))?;
        let name = store
            .spaces
            .get(&id)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| id.clone());
        (id, name, store.space_order.len() <= 1)
    };
    if is_last {
        return Err(ControlError::refused(
            "Cannot delete the last remaining space.",
        ));
    }
    confirm_destructive(
        ctx.responder(),
        shell,
        ConfirmOptions::new(
            &format!("Delete “{space_name}”?"),
            "A command in the terminal asked to delete this space and all of its tabs. This action can’t be undone.",
            "Delete Space",
        ),
        json!({ "deleted": false, "spaceId": space_id }),
        cx,
        move |reply, shell, cx| {
            let mut result = Err(ControlError::failed("Couldn’t delete the space."));
            update_store(&shell, cx, |b| result = delete_space(b, &space_id));
            reply.complete(result);
        },
    );
    Ok(())
}

fn dispatch_history_clear(
    ctx: &DispatchContext,
    shell: Entity<Shell>,
    cx: &mut App,
) -> Result<(), ControlError> {
    use bay_runtime::control::history_clear::ClearHistory;
    let request = ClearHistory::parse(&shell.read(cx).store, &ctx.params)?;
    let (tx, rx) = futures::channel::oneshot::channel();
    request.start(|profile, types, since| {
        bay_platform::privacy::clear_browsing_data(profile, types, since, move |failed| {
            let _ = tx.send(failed.is_empty());
        });
    });
    let reply = ctx.responder();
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
            if !reply.active(&shell, cx) {
                return reply.err(ControlError::control_off());
            }
            reply.complete(result);
        });
    })
    .detach();
    Ok(())
}

fn dispatch_history_search(
    ctx: &DispatchContext,
    shell: Entity<Shell>,
    cx: &mut App,
) -> Result<(), ControlError> {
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
    let domains = bool_opt(&ctx.params, "domains").unwrap_or(false);

    // Collect distinct non-private engine profiles to query.
    let profiles: Vec<(String, String)> = {
        let store = &shell.read(cx).store;
        let name_of = |id: &str| {
            store
                .spaces
                .get(id)
                .map(|s| s.name.clone())
                .unwrap_or_else(|| id.to_owned())
        };
        if let Some(sid) = str_opt(&ctx.params, "spaceId") {
            let id = resolve_public_space(store, Some(sid))?;
            vec![(store.engine_profile(&id), name_of(&id))]
        } else {
            let mut seen = std::collections::HashSet::new();
            store
                .space_order
                .iter()
                .filter_map(|sid| {
                    let prof = store.engine_profile(sid);
                    seen.insert(prof.clone()).then(|| (prof, name_of(sid)))
                })
                .collect()
        }
    };

    if profiles.is_empty() {
        ctx.ok(json!({ "entries": [], "domains": domains }));
        return Ok(());
    }

    let cutoff_ms = days.map(|d| now_ms() - d * 86_400_000.0);
    let max_urls = if query.is_some() || domains {
        (limit * 8).clamp(500, 10_000)
    } else {
        limit.clamp(200, 5_000)
    };
    let recent = HistoryQuery {
        max_urls: Some(max_urls as u32),
        max_visits: Some(10),
        since_ms: cutoff_ms,
    };

    let (tx, mut rx) = futures::channel::mpsc::unbounded::<(String, Vec<HistoryPage>)>();
    for (profile, space_name) in profiles {
        let tx = tx.clone();
        shell
            .read(cx)
            .engine
            .ask(&profile, recent.clone(), move |answer| {
                // A profile whose history can't be read adds nothing.
                if let Ok(history) = answer {
                    let _ = tx.unbounded_send((space_name, history.entries));
                }
            });
    }
    drop(tx);

    let reply = ctx.responder();
    reply.spawn_reply(
        shell,
        async move {
            use futures::StreamExt;
            let mut rows = Vec::new();
            while let Some((space_name, entries)) = rx.next().await {
                for page in entries {
                    let last_visit = page.visits.iter().copied().reduce(f64::max).unwrap_or(0.0);
                    if cutoff_ms.is_some_and(|c| last_visit < c) {
                        continue;
                    }
                    if let Some(ref q) = query
                        && !page.url.to_ascii_lowercase().contains(q)
                        && !page.title.to_ascii_lowercase().contains(q)
                    {
                        continue;
                    }
                    rows.push((
                        page.url,
                        page.title,
                        last_visit,
                        page.visits.len(),
                        space_name.clone(),
                    ));
                }
            }
            rows
        },
        cx,
        move |raw_rows, _, _, _| Ok(format_history_rows(raw_rows, domains, limit)),
    );
    Ok(())
}

fn format_history_rows(
    raw_rows: Vec<(String, String, f64, usize, String)>,
    domains: bool,
    limit: usize,
) -> Value {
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
            let Some(host) = url::Url::parse(&url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_owned))
                .filter(|h| !h.is_empty())
            else {
                continue;
            };
            by_domain
                .entry(host)
                .and_modify(|e| {
                    e.0 += visits;
                    e.1 += 1;
                    e.2 = e.2.max(ts);
                })
                .or_insert((visits, 1, ts));
        }
        let mut list: Vec<_> = by_domain.into_iter().collect();
        list.sort_by(|a, b| b.1.0.cmp(&a.1.0).then_with(|| b.1.2.total_cmp(&a.1.2)));
        list.truncate(limit);
        let entries: Vec<Value> = list
            .into_iter()
            .map(|(domain, (visits, urls, last_visit))| {
                json!({ "domain": domain, "visits": visits, "urls": urls, "lastVisit": last_visit })
            })
            .collect();
        json!({ "entries": entries, "domains": true })
    } else {
        let mut list: Vec<_> = by_url.into_iter().collect();
        list.sort_by(|a, b| b.1.1.total_cmp(&a.1.1));
        list.truncate(limit);
        let entries: Vec<Value> = list
            .into_iter()
            .map(|(url, (title, last_visit, visits, space))| {
                json!({ "url": url, "title": title, "lastVisit": last_visit, "visits": visits, "space": space })
            })
            .collect();
        json!({ "entries": entries, "domains": false })
    }
}

fn dispatch_download_action(
    ctx: &DispatchContext,
    shell: &Entity<Shell>,
    cx: &mut App,
) -> Result<(), ControlError> {
    let id = req_str(&ctx.params, "id")?.to_owned();
    let dl = shell
        .read(cx)
        .store
        .downloads
        .iter()
        .find(|d| {
            d.id == id
                && d.profile
                    .as_deref()
                    .is_none_or(|p| !p.starts_with("incognito"))
        })
        .cloned()
        .ok_or_else(|| {
            ControlError::bad_request(format!("No non-private download '{id}' exists."))
        })?;
    match ctx.method.as_str() {
        "downloads.pause" => download_command(ctx.responder(), shell, &dl, "pause", cx),
        "downloads.resume" => download_command(ctx.responder(), shell, &dl, "resume", cx),
        "downloads.cancel" => download_command(ctx.responder(), shell, &dl, "cancel", cx),
        "downloads.reveal" => {
            if dl.path.is_empty() {
                return Err(ControlError::failed("Download has no saved file path."));
            }
            cx.reveal_path(std::path::Path::new(&dl.path));
            ctx.ok(json!({ "revealed": true, "id": id }));
        }
        _ => return Err(ControlError::unknown_method(&ctx.method)),
    }
    Ok(())
}

/// Answers once the engine has paused, resumed or canceled the download.
fn download_command(
    reply: Responder,
    shell: &Entity<Shell>,
    dl: &Download,
    command: &str,
    cx: &mut App,
) {
    let host = crate::pages_host::host(shell);
    let id = dl.id.clone();
    let done = Box::new(move |result: Result<(), String>, _: &mut App| {
        reply.complete(
            result
                .map(|()| json!({ "ok": true, "id": id }))
                .map_err(ControlError::failed),
        );
    });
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

fn password_summary(list: Value, exceptions: Option<Origins>) -> Result<Value, ControlError> {
    let saved =
        PasswordsList::read(list).map_err(|_| ControlError::failed("Couldn’t count passwords."))?;
    let mut summary = json!({"count":saved.passwords.len()});
    if let Some(never_saved) = exceptions {
        summary["neverSavedCount"] = json!(never_saved.origins.len());
    }
    Ok(summary)
}

fn dispatch_sites(
    ctx: &DispatchContext,
    shell: Entity<Shell>,
    cx: &mut App,
) -> Result<(), ControlError> {
    site_request(&ctx.method, &ctx.params)?;
    let profile = resolve_profile(&shell, &ctx.params, cx)?;
    let reply = ctx.responder();

    match ctx.method.as_str() {
        "sites.origins" => reply.engine_call(shell, &profile, SiteSettingsOrigins {}, Ok, cx),
        "sites.get" => {
            let origin = req_str(&ctx.params, "origin")?.to_owned();
            reply.engine_call(
                shell,
                &profile,
                SiteSettingsGet {
                    origin: origin.clone(),
                    kind: None,
                },
                move |answer| {
                    let settings = answer
                        .get("settings")
                        .ok_or_else(|| ControlError::failed("Missing site settings."))?;
                    Ok(json!({ "origin": origin, "settings": settings }))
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
                return Err(ControlError::bad_request(
                    "sites.set requires origin, type, and value.",
                ));
            };
            if !matches!(val, "default" | "allow" | "block" | "ask") {
                return Err(ControlError::bad_request(
                    "value must be 'default', 'allow', 'block', or 'ask'.",
                ));
            }
            reply.engine_ok(
                shell,
                &profile,
                SiteSettingsSet {
                    origin: origin.to_owned(),
                    kind: kind.to_owned(),
                    value: val.to_owned(),
                },
                json!({ "ok": true, "origin": origin, "type": kind, "value": val }),
                cx,
            );
        }
        "sites.reset" => {
            let origin = req_str(&ctx.params, "origin")?;
            reply.engine_ok(
                shell,
                &profile,
                SiteSettingsReset {
                    origin: origin.to_owned(),
                },
                json!({ "ok": true, "origin": origin }),
                cx,
            );
        }
        "sites.zoomList" => reply.engine_call(shell, &profile, ZoomList { tab: None }, Ok, cx),
        "sites.setZoom" => {
            let host = req_str(&ctx.params, "host")?;
            let level = ctx
                .params
                .get("level")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite())
                .ok_or_else(|| ControlError::bad_request("Parameter 'level' must be a number."))?;
            reply.engine_ok(
                shell,
                &profile,
                ZoomSet {
                    host: host.to_owned(),
                    level,
                    tab: None,
                },
                json!({ "ok": true, "host": host, "level": level }),
                cx,
            );
        }
        "sites.clearData" => {
            let origin = req_str(&ctx.params, "origin")?.to_owned();
            reply.engine_call(
                shell,
                &profile,
                SiteDataClear {
                    origin: origin.clone(),
                },
                move |answer| cleared_site(answer, &origin),
                cx,
            );
        }
        "sites.clearBrowsingData" => {
            let arr = ctx
                .params
                .get("types")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    ControlError::bad_request(
                        "Parameter 'types' must be an array of data type names.",
                    )
                })?;
            let types: Vec<String> = arr
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect();
            if types.is_empty() {
                return Err(ControlError::bad_request(
                    "Parameter 'types' must not be empty.",
                ));
            }
            let since = ctx.params.get("sinceMs").and_then(Value::as_f64);
            let refs: Vec<&str> = types.iter().map(String::as_str).collect();
            let (tx, rx) = futures::channel::oneshot::channel::<bool>();
            bay_platform::privacy::clear_browsing_data(&profile, &refs, since, move |failed| {
                let _ = tx.send(failed.is_empty());
            });
            reply.spawn_reply(
                shell,
                async move { rx.await.unwrap_or(false) },
                cx,
                move |ok, _, _, _| {
                    ok.then(|| json!({ "cleared": true, "types": types }))
                        .ok_or_else(|| ControlError::failed("Bay couldn’t clear browsing data."))
                },
            );
        }
        "passwords.summary" => {
            let (tx, rx) = futures::channel::oneshot::channel();
            let (tx_never, rx_never) = futures::channel::oneshot::channel();
            let engine = &shell.read(cx).engine;
            engine.send(
                PasswordsList {}.to(profile.as_str()),
                Box::new(move |answer| {
                    let _ = tx.send(answer);
                }),
            );
            engine.ask(&profile, PasswordsExceptions {}, move |answer| {
                let _ = tx_never.send(answer.ok());
            });
            reply.spawn_reply(
                shell,
                async move { (rx.await.ok(), rx_never.await.ok().flatten()) },
                cx,
                |(list, exceptions), this, _, _| {
                    engine_answer(&this.method, list)
                        .and_then(|list| password_summary(list, exceptions))
                },
            );
        }
        "autofill.summary" => {
            // Strictly metadata counts only — never expose card numbers or personal info!
            let (tx_a, rx_a) = futures::channel::oneshot::channel::<usize>();
            let (tx_c, rx_c) = futures::channel::oneshot::channel::<usize>();
            let engine = &shell.read(cx).engine;
            engine.ask(&profile, AutofillAddresses {}, move |answer| {
                let _ = tx_a.send(answer.map_or(0, |saved| saved.addresses.len()));
            });
            engine.ask(&profile, AutofillCards {}, move |answer| {
                let _ = tx_c.send(answer.map_or(0, |saved| saved.cards.len()));
            });
            reply.spawn_reply(
                shell,
                async move { (rx_a.await.unwrap_or(0), rx_c.await.unwrap_or(0)) },
                cx,
                |(addr_count, card_count), _, _, _| {
                    Ok(json!({ "addressCount": addr_count, "cardCount": card_count }))
                },
            );
        }
        _ => return Err(ControlError::unknown_method(&ctx.method)),
    }
    Ok(())
}

fn dispatch_shields(
    ctx: &DispatchContext,
    shell: Entity<Shell>,
    cx: &mut App,
) -> Result<(), ControlError> {
    let p = &ctx.params;
    enum Echo {
        Answer,
        Args,
        Custom(Value),
    }
    let (cmd, args, echo) = match ctx.method.as_str() {
        "shields.status" => ("state", json!({}), Echo::Answer),
        "shields.setEnabled" => (
            "setEnabled",
            json!({ "enabled": req_bool(p, "enabled")? }),
            Echo::Args,
        ),
        "shields.setList" => {
            let (Some(id), Some(enabled)) = (str_opt(p, "id"), bool_opt(p, "enabled")) else {
                return Err(ControlError::bad_request(
                    "shields.setList requires id and enabled.",
                ));
            };
            (
                "setList",
                json!({ "id": id, "enabled": enabled }),
                Echo::Args,
            )
        }
        "shields.addList" => {
            let (Some(url), Some(title)) = (str_opt(p, "url"), str_opt(p, "title")) else {
                return Err(ControlError::bad_request(
                    "shields.addList requires url and title.",
                ));
            };
            (
                "addList",
                json!({ "url": url, "title": title }),
                Echo::Answer,
            )
        }
        "shields.removeList" => {
            let id = req_str(p, "id")?;
            (
                "removeList",
                json!({ "id": id }),
                Echo::Custom(json!({ "removed": true, "id": id })),
            )
        }
        "shields.setAllowed" => {
            let (Some(host), Some(allowed)) = (str_opt(p, "host"), bool_opt(p, "allowed")) else {
                return Err(ControlError::bad_request(
                    "shields.setAllowed requires host and allowed.",
                ));
            };
            (
                "setAllowed",
                json!({ "host": host, "allowed": allowed }),
                Echo::Args,
            )
        }
        "shields.userFilters" => ("userFilters", json!({}), Echo::Answer),
        "shields.setUserFilters" => {
            let text = p
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| ControlError::bad_request("Parameter 'text' must be a string."))?;
            (
                "setUserFilters",
                json!({ "text": text }),
                Echo::Custom(json!({ "ok": true })),
            )
        }
        _ => return Err(ControlError::unknown_method(&ctx.method)),
    };
    let echo = match echo {
        Echo::Answer => None,
        Echo::Args => Some(args.clone()),
        Echo::Custom(v) => Some(v),
    };

    let (tx, rx) = futures::channel::oneshot::channel::<Value>();
    bay_platform::privacy::content_blocker(cmd, args, move |answer| {
        let _ = tx.send(answer);
    });
    ctx.responder().spawn_reply(
        shell,
        async move { rx.await.unwrap_or_else(|_| json!({ "error": "cancelled" })) },
        cx,
        move |answer, _, _, _| {
            if let Some(error) = answer.get("error").and_then(Value::as_str) {
                return Err(ControlError::failed(error));
            }
            Ok(echo.unwrap_or(answer))
        },
    );
    Ok(())
}

fn dispatch_extensions(
    ctx: &DispatchContext,
    shell: Entity<Shell>,
    cx: &mut App,
) -> Result<(), ControlError> {
    if ctx.method == "extensions.executeAction" {
        let ext_id = req_str(&ctx.params, "id")?.to_owned();
        let window_id =
            resolve_public_window(&shell.read(cx).store, str_opt(&ctx.params, "windowId"))?;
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
        return Ok(());
    }

    let profile = resolve_profile(&shell, &ctx.params, cx)?;
    let reply = ctx.responder();
    match ctx.method.as_str() {
        "extensions.list" => reply.engine_call(shell, &profile, ExtensionsList {}, Ok, cx),
        "extensions.setEnabled" => {
            let (Some(id), Some(enabled)) =
                (str_opt(&ctx.params, "id"), bool_opt(&ctx.params, "enabled"))
            else {
                return Err(ControlError::bad_request(
                    "extensions.setEnabled requires id and enabled.",
                ));
            };
            reply.engine_ok(
                shell,
                &profile,
                ExtensionsSetEnabled {
                    id: id.to_owned(),
                    enabled,
                },
                json!({ "ok": true, "id": id, "enabled": enabled }),
                cx,
            );
        }
        "extensions.configure" => {
            let id = req_str(&ctx.params, "id")?;
            let site_access = str_opt(&ctx.params, "siteAccess")
                .map(|access| {
                    site_access_named(access).ok_or_else(|| {
                        ControlError::bad_request(
                            "siteAccess must be ON_ALL_SITES, ON_SPECIFIC_SITES, or ON_CLICK.",
                        )
                    })
                })
                .transpose()?;
            reply.engine_ok(
                shell,
                &profile,
                ExtensionsConfigure {
                    id: id.to_owned(),
                    pinned: bool_opt(&ctx.params, "pinned"),
                    site_access,
                    ..Default::default()
                },
                json!({ "ok": true, "id": id }),
                cx,
            );
        }
        "extensions.reload" => {
            let id = req_str(&ctx.params, "id")?;
            reply.engine_ok(
                shell,
                &profile,
                ExtensionsReload { id: id.to_owned() },
                json!({ "ok": true, "id": id }),
                cx,
            );
        }
        _ => return Err(ControlError::unknown_method(&ctx.method)),
    }
    Ok(())
}

fn dispatch_extension_uninstall(
    ctx: &DispatchContext,
    shell: Entity<Shell>,
    cx: &mut App,
) -> Result<(), ControlError> {
    let id = req_str(&ctx.params, "id")?.to_owned();
    let profile = resolve_profile(&shell, &ctx.params, cx)?;
    confirm_destructive(
        ctx.responder(),
        shell,
        ConfirmOptions::new(
            "Uninstall extension?",
            &format!("A command in the terminal asked to uninstall the extension “{id}”."),
            "Uninstall",
        ),
        json!({ "uninstalled": false, "id": id }),
        cx,
        move |reply, shell, cx| {
            let ok = json!({ "uninstalled": true, "id": id });
            reply.engine_ok(shell, &profile, ExtensionsUninstall { id }, ok, cx);
        },
    );
    Ok(())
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

fn dispatch_media(
    ctx: &DispatchContext,
    shell: &Entity<Shell>,
    cx: &mut App,
) -> Result<(), ControlError> {
    match ctx.method.as_str() {
        "media.list" => {
            let sh = shell.read(cx);
            ctx.ok(json!({ "media": sh.media.state.describe_public(&sh.store) }));
        }
        "media.control" => {
            let (Some(tab_id), Some(action)) = (
                str_opt(&ctx.params, "tabId"),
                str_opt(&ctx.params, "action"),
            ) else {
                return Err(ControlError::bad_request(
                    "media.control requires tabId and action.",
                ));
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
                return Err(ControlError::bad_request(
                    "Unsupported media action (use play, pause, nexttrack, previoustrack, seekforward, seekbackward, or seekto).",
                ));
            }
            let seconds = ctx
                .params
                .get("seconds")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let sh = shell.read(cx);
            let live = media_target(&sh.store, tab_id, sh.live(tab_id))?;
            bay_platform::media::command(live.page(), action, seconds);
            ctx.note_tabs([tab_id.to_owned()], cx);
            ctx.ok(json!({ "ok": true, "tabId": tab_id, "action": action }));
        }
        "media.pauseAll" => {
            let wid =
                resolve_public_window(&shell.read(cx).store, str_opt(&ctx.params, "windowId"))?;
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
            let tab_id = req_str(&ctx.params, "tabId")?.to_owned();
            let mode = str_opt(&ctx.params, "mode").unwrap_or("toggle");
            if !matches!(mode, "toggle" | "enter" | "exit") {
                return Err(ControlError::bad_request(
                    "mode must be 'toggle', 'enter', or 'exit'.",
                ));
            }
            let sh = shell.read(cx);
            let live = media_target(&sh.store, &tab_id, sh.live(&tab_id))?;
            match mode {
                "enter" => {
                    let (tx, rx) = futures::channel::oneshot::channel();
                    bay_platform::media::request_pip(live.page(), move |ok| {
                        let _ = tx.send(ok);
                    });
                    ctx.responder().spawn_reply(
                        shell.clone(),
                        async move { rx.await.unwrap_or(false) },
                        cx,
                        move |ok, this, _, cx| {
                            if !ok {
                                return Err(ControlError::failed(
                                    "Couldn’t enter Picture in Picture.",
                                ));
                            }
                            this.note_tabs([tab_id.clone()], cx);
                            Ok(json!({ "ok": true, "tabId": tab_id }))
                        },
                    );
                    return Ok(());
                }
                "exit" => bay_platform::media::exit_pip(live.page()),
                _ => shell.update(cx, |sh, cx| {
                    sh.with_media(|m| bay_media::toggle_pip(m, &tab_id));
                    sh.changed(cx);
                }),
            }
            ctx.note_tabs([tab_id.clone()], cx);
            ctx.ok(json!({ "ok": true, "tabId": tab_id }));
        }
        "media.cast" => {
            let action = str_opt(&ctx.params, "action").ok_or_else(|| {
                ControlError::bad_request("Parameter 'action' ('toggle' or 'stop') is required.")
            })?;
            let wid =
                resolve_public_window(&shell.read(cx).store, str_opt(&ctx.params, "windowId"))?;
            match action {
                "toggle" => {
                    shell.update(cx, |sh, cx| {
                        sh.with_media(|m| bay_media::toggle_cast(m, Some(&wid)));
                        sh.changed(cx);
                    });
                    ctx.ok(json!({ "ok": true, "windowId": wid }));
                }
                "stop" => {
                    let route_id = str_opt(&ctx.params, "routeId").ok_or_else(|| {
                        ControlError::bad_request("media.cast stop requires routeId.")
                    })?;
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
                _ => {
                    return Err(ControlError::bad_request(
                        "action must be 'toggle' or 'stop'.",
                    ));
                }
            }
        }
        _ => return Err(ControlError::unknown_method(&ctx.method)),
    }
    Ok(())
}

fn saved(saved: bool, reply: Value) -> Result<Value, ControlError> {
    saved
        .then_some(reply)
        .ok_or_else(|| ControlError::failed("Couldn’t save the change."))
}

fn dispatch_boosts(method: &str, params: &Value, cx: &mut App) -> Result<Value, ControlError> {
    bay_library::library::start(cx);
    match method {
        "boosts.list" => {
            let Some(st) = bay_library::library::state(cx) else {
                return Ok(json!({ "enabled": false, "boosts": [] }));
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
            Ok(json!({ "enabled": st.boosts.on(), "boosts": rows }))
        }
        "boosts.setGlobal" => {
            let enabled = req_bool(params, "enabled")?;
            let committed = bay_library::library::try_change_boosts(cx, |doc| {
                doc.set_on(enabled);
                true
            });
            saved(committed, json!({ "enabled": enabled }))
        }
        "boosts.setEnabled" => {
            let (Some(id), Some(enabled)) = (
                str_opt(params, "id").map(str::to_owned),
                bool_opt(params, "enabled"),
            ) else {
                return Err(ControlError::bad_request(
                    "boosts.setEnabled requires id and enabled.",
                ));
            };
            let now = now_ms();
            let committed = bay_library::library::try_change_boosts(cx, |doc| {
                doc.set_enabled(&id, enabled, now)
            });
            saved(
                committed,
                json!({ "ok": true, "id": id, "enabled": enabled }),
            )
        }
        "boosts.delete" => {
            let id = req_str(params, "id")?.to_owned();
            let committed = bay_library::library::try_change_boosts(cx, |doc| doc.delete(&id));
            saved(committed, json!({ "deleted": true, "id": id }))
        }
        _ => Err(ControlError::unknown_method(method)),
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

fn dispatch_easels(
    method: &str,
    params: &Value,
    shell: &Entity<Shell>,
    cx: &mut App,
) -> Result<Value, ControlError> {
    bay_library::library::start(cx);
    match method {
        "easels.list" => {
            let Some(st) = bay_library::library::state(cx) else {
                return Ok(json!({ "easels": [], "mediaCount": 0 }));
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
            Ok(json!({ "easels": easels, "mediaCount": st.data.media.len() }))
        }
        "easels.create" => {
            let title = str_opt(params, "title")
                .unwrap_or("Untitled Easel")
                .to_owned();
            let open = bool_opt(params, "open").unwrap_or(false);
            let (space_id, id, now) = {
                let store = &shell.read(cx).store;
                (
                    easel_space(store, params)?,
                    store.new_id("easel"),
                    store.now(),
                )
            };
            let committed = bay_library::library::change(cx, |data| {
                data.create_easel(id.clone(), &space_id, &title, now);
                true
            });
            let created = saved_easel(
                bay_library::library::state(cx).map(|st| &*st.data),
                &id,
                committed,
            )?;
            let url = easel_url(&id);
            if open
                && let Ok(wid) =
                    resolve_public_window(&shell.read(cx).store, str_opt(params, "windowId"))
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
            Ok(json!({ "easel": created, "url": url }))
        }
        "easels.rename" => {
            let (Some(id), Some(title)) = (
                str_opt(params, "id").map(str::to_owned),
                str_opt(params, "title").map(str::to_owned),
            ) else {
                return Err(ControlError::bad_request(
                    "easels.rename requires id and title.",
                ));
            };
            let st = bay_library::library::state(cx)
                .filter(|s| s.error.is_none())
                .ok_or_else(|| ControlError::failed("Couldn’t read the library."))?;
            let committed = if rename_needed(&st.data, &id, &title)? {
                bay_library::library::change(cx, |data| data.rename_easel(&id, &title, now_ms()))
            } else {
                true
            };
            saved(committed, json!({ "ok": true, "id": id }))
        }
        "easels.duplicate" => {
            let id = req_str(params, "id")?.to_owned();
            let (new_id, now) = {
                let store = &shell.read(cx).store;
                (store.new_id("easel"), store.now())
            };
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
            saved_easel(
                bay_library::library::state(cx).map(|st| &*st.data),
                &new_id,
                committed,
            )
            .map(|easel| json!({ "easel": easel }))
        }
        "easels.delete" => {
            let id = req_str(params, "id")?.to_owned();
            let committed = bay_library::library::change(cx, |data| data.delete_easel(&id));
            saved(committed, json!({ "deleted": true, "id": id }))
        }
        "easels.export" => {
            let id = req_str(params, "id")?;
            let easel = bay_library::library::state(cx)
                .and_then(|st| st.data.easels.get(id))
                .and_then(|e| serde_json::to_value(e).ok())
                .ok_or_else(|| ControlError::bad_request(format!("No easel '{id}' exists.")))?;
            Ok(json!({ "easel": easel }))
        }
        _ => Err(ControlError::unknown_method(method)),
    }
}

fn live_folder(params: &Value) -> Result<&str, ControlError> {
    let id = req_str(params, "folderId")?;
    if bay_live_ui::folder_name(id).is_none() {
        return Err(ControlError::bad_request("No such folder."));
    }
    Ok(id)
}

fn dispatch_live(
    method: &str,
    params: &Value,
    shell: &Entity<Shell>,
    cx: &mut App,
) -> Result<Value, ControlError> {
    match method {
        "live.list" => {
            let req_space = str_opt(params, "spaceId");
            let folders: Vec<Value> = bay_live_ui::read(|state| {
                state
                    .folder_order
                    .iter()
                    .filter_map(|id| state.folders.get(id))
                    .filter(|f| req_space.is_none_or(|s| f.space_id == s))
                    .map(|f| {
                        json!({
                            "id": f.id,
                            "spaceId": f.space_id,
                            "name": f.name,
                            "icon": f.icon,
                            "collapsed": f.collapsed,
                            "sources": f.sources,
                            "itemCount": state.items_of(&f.id).len(),
                            "createdAt": f.created_at,
                        })
                    })
                    .collect()
            });
            Ok(json!({ "folders": folders }))
        }
        "live.items" => {
            let fid = req_str(params, "folderId")?;
            let items = bay_live_ui::read(|state| {
                state.folders.contains_key(fid).then(|| {
                    state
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
                        .collect::<Vec<Value>>()
                })
            })
            .ok_or_else(|| ControlError::bad_request(format!("No live folder '{fid}' exists.")))?;
            Ok(json!({ "folderId": fid, "items": items }))
        }
        "live.refresh" => {
            if let Some(fid) = str_opt(params, "folderId") {
                bay_live_ui::refresh_folder(fid, cx);
                Ok(json!({ "refreshed": true, "folderId": fid }))
            } else if let Some(source) = str_opt(params, "source") {
                bay_live_ui::refresh_source(source, cx);
                Ok(json!({ "refreshed": true, "source": source }))
            } else {
                let ids: Vec<String> = bay_live_ui::read(|st| st.folder_order.clone());
                for fid in &ids {
                    bay_live_ui::refresh_folder(fid, cx);
                }
                Ok(json!({ "refreshed": true, "count": ids.len() }))
            }
        }
        "live.rename" => {
            let fid = live_folder(params)?;
            let name = str_opt(params, "name")
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| ControlError::bad_request("Enter a folder name."))?;
            let wid = resolve_public_window(&shell.read(cx).store, str_opt(params, "windowId"))
                .unwrap_or_default();
            bay_live_ui::rename_folder(&bay_live_ui::host(cx), &wid, fid, name, cx);
            Ok(json!({ "ok": true, "folderId": fid }))
        }
        "live.delete" => {
            let fid = live_folder(params)?;
            bay_live_ui::delete_folder(&bay_live_ui::host(cx), fid, cx);
            Ok(json!({ "deleted": true, "folderId": fid }))
        }
        _ => Err(ControlError::unknown_method(method)),
    }
}

fn dispatch_sync(method: &str) -> Result<Value, ControlError> {
    match method {
        "sync.status" => {
            let ui = crate::sync::ui();
            Ok(json!({
                "enabled": ui.enabled,
                "status": format!("{:?}", ui.status),
                "lastSyncedAt": ui.last_synced_at,
                "pending": ui.pending,
                "error": ui.error,
                "deviceCount": ui.devices.len(),
                "relay": ui.relay,
            }))
        }
        "sync.now" => {
            let Some(handle) = crate::sync::handle() else {
                return Ok(json!({ "triggered": false }));
            };
            if !handle.ui().enabled {
                return Err(ControlError::refused("Bay Sync is not enabled."));
            }
            drop(handle.sync_now());
            Ok(json!({ "triggered": true }))
        }
        _ => Err(ControlError::unknown_method(method)),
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

fn bool_opt(v: &Value, key: &str) -> Option<bool> {
    v.get(key).and_then(Value::as_bool)
}

fn req_str<'a>(v: &'a Value, key: &str) -> Result<&'a str, ControlError> {
    str_opt(v, key)
        .ok_or_else(|| ControlError::bad_request(format!("Parameter '{key}' is required.")))
}

fn req_bool(v: &Value, key: &str) -> Result<bool, ControlError> {
    bool_opt(v, key)
        .ok_or_else(|| ControlError::bad_request(format!("Parameter '{key}' must be a boolean.")))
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
        let login = |username| json!({"origin":"https://a.test","username":username});
        let list = json!({"passwords":[login("ada"),login("bob")]});
        assert_eq!(
            password_summary(list.clone(), None).unwrap(),
            json!({"count":2})
        );
        let never_saved = PasswordsExceptions::read(json!({"origins":["https://b.test"]})).unwrap();
        assert_eq!(
            password_summary(list, Some(never_saved)).unwrap(),
            json!({"count":2,"neverSavedCount":1})
        );
        assert!(password_summary(json!({"ok":true}), None).is_err());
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
