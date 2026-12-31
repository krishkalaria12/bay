//! The desktop owns approvals, invocation identity and all effects. The child owns JS only.
use super::*;
#[path = "resources.rs"]
pub(super) mod resources;
use bay_plugins::{capabilities::CapabilityKind as Kind, files::Package};
use bay_runtime::plugin_resources::{
    Resources,
    inspector::{self, Inspector},
};
use bay_runtime::{
    plugin_install, plugin_policy as policy,
    plugin_process::{HostEvent, PluginHost, Turn},
};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) struct Instance {
    pub(super) host: Arc<PluginHost>,
    pub(super) resources: Arc<Resources>,
    picker: Option<(u64, String)>,
    pub(super) package: Package,
    activations: BTreeMap<u64, String>,
    pub(super) scope: Option<(String, String)>,
    journal: policy::Journal,
    subscribed: bool,
    last: Option<u64>,
    event_pending: Option<u64>,
    dirty: Option<Value>,
    pub(super) hooks: BTreeSet<String>,
    tools: BTreeSet<String>,
    inspector: Inspector,
    heap: u64,
}

impl Instance {
    fn log(&mut self, line: String) {
        self.inspector.log(&line);
    }
    pub(super) fn approved(&self) -> bool {
        approvals().is_some_and(|path| plugin_install::still_approved(&path, &self.package))
    }
    fn flush_event(&mut self, desktop: &dyn super::PluginHost) {
        if self.event_pending.is_none()
            && let Some(event) = self.dirty.as_ref()
            && let Ok(n) = self.host.send(json!({"kind":"event","event":event}), false)
        {
            self.event_pending = Some(n);
            self.dirty = None;
            desktop.count("plugin_changes_sent");
        }
    }
}

pub(super) fn diagnostics(id: &str) -> Vec<String> {
    MODEL.with_borrow(|m| {
        let Some(p) = m.running.get(id).and_then(|l| l.portable.as_ref()) else {
            return vec![];
        };
        let (timers, workers, processes, streams) = p.resources.counts();
        let mut lines = vec![
            format!(
                "{timers} timers · {workers} workers · {processes} programs · {streams} streams"
            ),
            format!("{} page attachments", usize::from(page::attached(id))),
            format!("Host PID {} · {} KiB heap", p.host.pid(), p.heap / 1024),
            format!(
                "{} subscriptions · {} hooks · {} tools",
                usize::from(p.subscribed),
                p.hooks.len(),
                p.tools.len()
            ),
        ];
        lines.extend(p.resources.diagnostics());
        lines.extend(super::integrations::diagnostics(id));
        lines.extend(super::ui::diagnostics(id));
        lines.extend(p.inspector.diagnostics());
        lines
    })
}

fn executable() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if cfg!(target_os = "macos") {
        return Ok(exe);
    }
    Ok(exe
        .parent()
        .ok_or("Missing app folder")?
        .join("bay-cli")
        .join(if cfg!(windows) { "bay.exe" } else { "bay" }))
}

pub(super) fn start(
    id: &str,
    generation: u64,
    package: Package,
    cx: &mut App,
) -> Result<(), String> {
    let source = plugin_install::portable_entry(
        &root().ok_or("No plugin root")?,
        &approvals().ok_or("No grant directory")?,
        &package,
    )
    .map_err(|e| e.0)?;

    let desktop = MODEL
        .with_borrow(|m| m.desktop.clone())
        .ok_or("Browser not ready")?;
    let scope = plugin_browser::scope(desktop.store(cx)).ok();
    let resources = Arc::new(Resources::new(
        package.manifest.clone(),
        scope.as_ref().map_or("", |(_, profile)| profile.as_str()),
        super::resource_root()?,
        executable()?,
    ));
    let cleanup = resources.clone();
    let (host, receiver) =
        PluginHost::spawn_with_cleanup(&executable()?, generation, &source, move || cleanup.stop())
            .inspect_err(|_| desktop.count("plugin_host_failed"))?;
    let events = resources.tasks.events();
    let sensitive = inspector::private(&package.manifest);
    let epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    with_live(id, generation, |live| {
        live.portable = Some(Instance {
            host: Arc::new(host),
            resources,
            picker: None,
            package,
            activations: BTreeMap::new(),
            scope,
            journal: policy::Journal::new(format!("{epoch}-{generation}")),
            subscribed: false,
            last: None,
            event_pending: None,
            dirty: None,
            hooks: Default::default(),
            tools: Default::default(),
            inspector: Default::default(),
            heap: 0,
        })
    })
    .ok_or("Plugin stopped")?;
    let owner = id.to_owned();
    cx.spawn(async move |_| {
        while let Ok(event) = events.recv().await {
            if !resources::deliver(&owner, generation, event) {
                break;
            }
        }
    })
    .detach();
    let id = id.to_owned();
    cx.spawn(async move |cx| {
        while let Ok(event) = receiver.recv().await {
            if !current(&id, generation) {
                return;
            }
            match event {
                HostEvent::Call {
                    turn,
                    method,
                    args,
                    reply,
                } => {
                    let started = Instant::now();
                    let (answer, verified) =
                        dispatch(&desktop, &id, &turn, &method, args, cx).await;
                    with_live(&id, generation, |live| {
                        if let Some(p) = &mut live.portable {
                            p.inspector
                                .access(&method, answer.is_ok(), started.elapsed());
                            if let Err(e) = &answer
                                && !sensitive
                            {
                                p.inspector.log(e);
                            }
                        }
                    });
                    if valid_reply(&id, &turn, verified) {
                        reply.respond(answer);
                    }
                }
                HostEvent::Done {
                    turn,
                    result,
                    error,
                    logs,
                    heap_bytes,
                } => {
                    if turn.generation != generation {
                        continue;
                    }
                    // A plugin can copy secrets into arbitrary logs and exception text.
                    let error = error.map(|e| {
                        if sensitive {
                            "Plugin failed (private diagnostics)".into()
                        } else {
                            inspector::plain(&e)
                        }
                    });
                    if turn.user_activation {
                        super::ui::finish_prompt(&desktop, &id, &turn, error.is_none(), cx);
                        resources::finish_picker(&desktop, &id, &turn, error.is_none(), cx);
                    }
                    with_live(&id, generation, |live| {
                        if let Some(p) = &mut live.portable {
                            p.heap = heap_bytes;
                            for line in logs.into_iter().rev().take(32).rev().filter(|_| !sensitive)
                            {
                                p.log(line);
                            }
                            if let Some(e) = &error {
                                p.log(e.clone());
                            }
                            if p.event_pending == Some(turn.id) {
                                p.event_pending = None;
                            }
                            p.flush_event(desktop.as_ref());
                        }
                    });
                    if turn.kind != "event" || error.is_some() {
                        cx.update(|cx| cx.refresh_windows());
                    }
                    if turn.id == 0 {
                        if let Some(error) = error {
                            stop_one(&id, Status::Failed, Some(&error));
                        } else {
                            cx.update(|cx| on_message(&id, Message::Ready, cx));
                        }
                    } else {
                        let answer = error.map_or(Ok(result), Err);
                        cx.update(|cx| on_message(&id, Message::Done { n: turn.id, answer }, cx));
                    }
                }
                HostEvent::Failed {
                    generation: g,
                    error,
                } => {
                    if g == generation {
                        desktop.count("plugin_host_failed");
                        stop_one(&id, Status::Failed, Some(&inspector::plain(&error)));
                    }
                    cx.update(|cx| cx.refresh_windows());
                    return;
                }
            }
        }
        if current(&id, generation) {
            desktop.count("plugin_host_failed");
            stop_one(&id, Status::Failed, Some("The plugin process exited"));
            cx.update(|cx| cx.refresh_windows());
        }
    })
    .detach();
    Ok(())
}

pub(super) fn valid(id: &str, turn: &Turn) -> bool {
    valid_reply(id, turn, false)
}

fn valid_reply(id: &str, turn: &Turn, approval_verified: bool) -> bool {
    with_live(id, turn.generation, |l| {
        l.portable.as_ref().is_some_and(|p| {
            p.host.is_current(turn)
                && (matches!(turn.kind.as_str(), "start" | "event" | "settings")
                    || l.runs.contains_key(&turn.id))
                && (approval_verified || p.approved())
        })
    })
    .unwrap_or(false)
}

pub(super) async fn invoke(
    id: &str,
    generation: u64,
    payload: Value,
    personal: bool,
    timeout: u64,
    cx: &mut AsyncApp,
) -> Answer {
    let (send, receive) = oneshot::channel();
    let budget = Duration::from_millis(timeout.min(1000));
    let n = with_live(id, generation, |live| -> Result<_, String> {
        let p = live.portable.as_mut().ok_or("Plugin stopped")?;
        if !p.approved() {
            return Err("Approval revoked".into());
        }
        let window = payload["args"]["windowId"].as_str().map(str::to_owned);
        let n = p.host.send_with_timeout(payload, personal, budget)?;
        if personal && let Some(window) = window {
            p.activations.insert(n, window);
        }
        live.runs.insert(n, send);
        Ok(n)
    })
    .ok_or("Plugin stopped")??;
    let pending = Pending { id, generation, n };
    let answer = match futures::future::select(receive, cx.background_executor().timer(budget))
        .await
    {
        futures::future::Either::Left((r, _)) => r.unwrap_or_else(|_| Err("Plugin stopped".into())),
        _ => Err("Plugin deadline exceeded".into()),
    };
    drop(pending);
    if !with_live(id, generation, |live| {
        live.portable.as_ref().is_some_and(Instance::approved)
    })
    .unwrap_or(false)
    {
        return Err("Stale plugin result".into());
    }
    if answer.is_err() {
        cx.update(|cx| super::ui::failed(id, generation, cx));
    }
    answer
}

struct Pending<'a> {
    id: &'a str,
    generation: u64,
    n: u64,
}
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        with_live(self.id, self.generation, |l| {
            if let Some(p) = &mut l.portable {
                p.activations.remove(&self.n);
            }
            l.runs.remove(&self.n)
        });
    }
}

pub(super) fn settings(id: &str, generation: u64, data: &Value) -> bool {
    with_live(id, generation, |l| {
        let Some(p) = &mut l.portable else {
            return false;
        };
        if p.approved()
            && let Err(e) = p
                .host
                .send(json!({"kind":"settings","settings":data}), false)
        {
            p.log(e);
        }
        true
    })
    .unwrap_or(true)
}

/// No wakeups while idle. Coalesce notifications while a handler is busy.
pub(super) fn changed(host: &dyn super::PluginHost, cx: &App) {
    let store = host.store(cx);
    page::prune(host, cx);
    super::ui::prune(store);
    if !MODEL.with_borrow(|m| {
        m.running
            .values()
            .any(|l| l.portable.as_ref().is_some_and(|p| p.subscribed))
    }) {
        return;
    }
    let Ok(scope) = plugin_browser::scope(store) else {
        return;
    };
    let Ok(hash) = plugin_browser::change_fingerprint(store) else {
        return;
    };
    MODEL.with_borrow_mut(|m| {
        for live in m.running.values_mut() {
            let Some(p) = live.portable.as_mut() else {
                continue;
            };
            if !p.subscribed
                || p.scope.as_ref() != Some(&scope)
                || p.last == Some(hash)
                || !p.approved()
            {
                continue;
            }
            p.last = Some(hash);
            if p.dirty.is_some() {
                host.count("plugin_changes_coalesced");
            }
            p.dirty = Some(p.journal.changed());
            p.flush_event(host);
        }
    });
}

async fn dispatch(
    desktop: &Desktop,
    id: &str,
    turn: &Turn,
    method: &str,
    args: Value,
    cx: &mut AsyncApp,
) -> (Answer, bool) {
    if !valid(id, turn) || turn.kind == "tool" {
        return (Err("Stale or delegated call".into()), false);
    }
    if method.starts_with("ui.") {
        return (
            cx.update(|cx| super::ui::dispatch(desktop, id, turn, method, args, cx)),
            true,
        );
    }
    if method == "integrations.register" {
        return (
            super::integrations::register(desktop, id, turn, args, cx).await,
            false,
        );
    }
    if matches!(
        method.split_once('.').map(|p| p.0),
        Some(
            "files"
                | "storage"
                | "secrets"
                | "clipboard"
                | "network"
                | "process"
                | "workers"
                | "timers"
        )
    ) {
        return resources::dispatch(desktop, id, turn, method, args, cx).await;
    }
    (
        dispatch_host(desktop, id, turn, method, args, cx).await,
        false,
    )
}

async fn dispatch_host(
    desktop: &Desktop,
    id: &str,
    turn: &Turn,
    method: &str,
    args: Value,
    cx: &mut AsyncApp,
) -> Answer {
    let manifest = manifest_of(id)?;
    let name = args["name"].as_str().unwrap_or_default();
    match method {
        "settings.get" => return Ok(settings_of(&manifest, cx).await),
        "hooks.register" | "tools.register" => {
            let hook = method == "hooks.register";
            let kind = if hook {
                Kind::HooksRegister
            } else {
                Kind::ToolsRegister
            };
            if (hook && !matches!(name, "links.decide" | "address.suggest"))
                || !policy::named(&manifest, kind, name)
            {
                return Err("Registration not approved".into());
            }
            return instance(id, turn, |p| {
                if hook {
                    p.hooks.insert(name.into());
                } else {
                    p.tools.insert(name.into());
                }
                Ok(Value::Null)
            });
        }
        "tools.call" => {
            let target = args["plugin"].as_str().ok_or("Missing tool recipient")?;
            let recipient = manifest_of(target)?;
            if !policy::tool(&manifest, &recipient, name) {
                return Err("Tool not approved".into());
            }
            let generation = MODEL
                .with_borrow(|m| {
                    let live = m.running.get(target)?;
                    let p = live.portable.as_ref()?;
                    (live.ready && p.tools.contains(name)).then_some(live.generation)
                })
                .ok_or("Tool unavailable")?;
            return invoke(
                target,
                generation,
                json!({"kind":"tool","id":name,"args":args["args"]}),
                false,
                200,
                cx,
            )
            .await;
        }
        _ => {}
    }
    let kind = match method {
        "browser.snapshot" | "events.subscribe" | "events.since" => Kind::BrowserRead,
        "browser.mutate" if turn.user_activation => Kind::BrowserMutate,
        "page.control" if turn.user_activation => Kind::PageControl,
        _ => return Err("Unknown call or missing user activation".into()),
    };
    let scope = cx.update(|cx| plugin_browser::scope(desktop.store(cx)))?;
    if !policy::browser(&manifest, kind, &scope) {
        return Err("Browser scope not approved".into());
    }
    let allowed = if matches!(method, "browser.snapshot" | "browser.mutate") {
        allows_window(id, turn, &scope, &manifest)
    } else {
        with_live(id, turn.generation, |l| {
            l.portable
                .as_ref()
                .is_some_and(|p| p.scope.as_ref() == Some(&scope))
        })
        .unwrap_or(false)
    };
    if !allowed {
        return Err("The window or profile changed. Reload the plugin.".into());
    }
    match method {
        "browser.snapshot" => cx.update(|cx| plugin_browser::snapshot(desktop.store(cx))),
        "browser.mutate" => cx.update(|cx| {
            if !valid(id, turn) || plugin_browser::scope(desktop.store(cx))? != scope {
                return Err("Stale plugin action".into());
            }
            desktop.mutate(args, cx)
        }),
        "page.control" => page::control(desktop, id, turn, args, cx).await,
        "events.subscribe" if name == "browser.changed" => {
            let hash = cx.update(|cx| plugin_browser::change_fingerprint(desktop.store(cx)))?;
            instance(id, turn, |p| {
                p.last = Some(hash);
                p.subscribed = true;
                Ok(Value::Null)
            })
        }
        "events.since" => instance(id, turn, |p| Ok(p.journal.since(args["cursor"].as_str()))),
        _ => Err("Unsupported subscription".into()),
    }
}

fn instance(id: &str, turn: &Turn, action: impl FnOnce(&mut Instance) -> Answer) -> Answer {
    with_live(id, turn.generation, |live| {
        action(live.portable.as_mut().ok_or("No portable runtime")?)
    })
    .ok_or("Plugin stopped")?
}

/// The prefix is an explicit choice of provider. Never broadcast typed text.
pub fn provider(store: &Browser, window: &str, text: &str) -> Option<(String, u64, String)> {
    let (id, query) = text.strip_prefix('!')?.split_once(' ')?;
    let scope = plugin_browser::scope(store).ok()?;
    if scope.0 != window || query.is_empty() || query.len() > 512 {
        return None;
    }
    MODEL.with_borrow(|m| {
        let live = m.running.get(id)?;
        let p = live.portable.as_ref()?;
        (live.ready
            && p.scope.as_ref() == Some(&scope)
            && p.hooks.contains("address.suggest")
            && p.approved())
        .then(|| (id.to_owned(), live.generation, query.to_owned()))
    })
}

pub async fn suggest(
    id: &str,
    generation: u64,
    query: &str,
    cx: &mut AsyncApp,
) -> Result<Vec<bay_core::input::suggest::Suggestion>, String> {
    let answer = invoke(
        id,
        generation,
        json!({"kind":"hook","id":"address.suggest","args":{"query":query}}),
        false,
        180,
        cx,
    )
    .await?;
    let rows = match answer {
        Value::Array(rows) => rows,
        // A handler that returns nothing has nothing to suggest.
        Value::Null => vec![],
        _ => return Err("Suggestions must be a list".into()),
    };
    Ok(rows
        .iter()
        .take(5)
        .filter_map(|row| {
            let url = row["url"].as_str()?;
            let title = row["title"].as_str()?.trim();
            if !protocol::web_address(url)
                || url.len() > 4096
                || title.is_empty()
                || title.len() > 160
                || title.chars().any(char::is_control)
            {
                return None;
            }
            Some(bay_core::input::suggest::Suggestion::Result {
                title: title.into(),
                url: url.into(),
                detail: format!("{id} · {url}"),
                image: None,
            })
        })
        .collect())
}

/// Discard the process heap, queued callbacks, cursors, diagnostics and attachments.
/// Profile deletion separately removes persisted data. History changes only invalidate live state.
pub fn purge_profile(profile: &str) -> bool {
    let profile = if profile.is_empty() {
        bay_state::store::DEFAULT_SPACE_ID
    } else {
        profile
    };
    let ids = MODEL.with_borrow(|m| {
        m.running
            .iter()
            .filter_map(|(id, l)| {
                let p = l.portable.as_ref()?;
                p.scope
                    .as_ref()
                    .filter(|(_, bound)| bound == profile)
                    .map(|_| id.clone())
            })
            .collect::<Vec<_>>()
    });
    for id in &ids {
        stop_one(id, Status::Off, None);
    }
    !ids.is_empty()
}

pub(super) fn allows_window(
    id: &str,
    turn: &Turn,
    scope: &(String, String),
    manifest: &Manifest,
) -> bool {
    with_live(id, turn.generation, |live| {
        live.portable.as_ref().is_some_and(|p| {
            let origin = p.activations.get(&turn.id);
            if origin.is_some_and(|w| w != &scope.0) {
                return false;
            }
            p.scope.as_ref() == Some(scope)
                || (turn.user_activation
                    && origin == Some(&scope.0)
                    && p.scope.as_ref().is_some_and(|s| s.1 == scope.1)
                    && policy::named(manifest, Kind::UiReplace, "root"))
        })
    })
    .unwrap_or(false)
}
