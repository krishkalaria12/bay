//! Desktop plugin lifecycle, sandbox messages and user contributions.
pub mod add;

mod calls;
pub mod control;
mod development;
pub mod distribution;
mod integrations;
pub mod mods;
mod page;
mod portable;
pub mod ui;
mod viewport;
pub use portable::{provider, purge_profile, suggest};
use ui::{shortcut, shortcut_names};
pub use viewport::page_event;
pub mod recovery;
mod run;
pub mod search;
use crate::{panel, toolbar};
pub use run::run_in_plugin;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use bay_live::FolderKind;
use bay_live::sources::{SourceInfo, set_plugin_sources};
use bay_platform::services::{self, Event, Verb};
use bay_plugins::manifest::Manifest;
use bay_plugins::protocol::{self, LinkDecision, Message};

use bay_runtime::plugin_host::{self as host, Saved};
pub use bay_runtime::plugin_host::{PluginStatus as Status, key, parse_source_id, source_id};
use bay_secrets::Secrets;
use bay_widgets::MenuItem;
use futures::StreamExt;
use futures::channel::{mpsc, oneshot};
use gpui::{App, AsyncApp};
use serde_json::{Map, Value, json};

use bay_host::AppHost;
use bay_platform::shell::PageView;
use bay_runtime::plugin_browser;
use bay_state::Browser;
use std::rc::Rc;

/// The desktop supplies live browser objects. A warm tab has no usable page,
/// and host-owned overlays take precedence over a plugin's tab surface.
pub trait PluginHost: AppHost {
    fn window_handle(&self, id: &str, cx: &App) -> Option<gpui::AnyWindowHandle>;
    fn page<'a>(&self, tab: &str, cx: &'a App) -> Option<(&'a PageView, (u64, u64))>;
    fn tab_surface(&self, tab: &str, cx: &App) -> Option<(gpui::NativeView, String)>;
    fn embed(
        &self,
        token: u64,
        profile: &str,
        document: &str,
        window: &mut gpui::Window,
        cx: &mut App,
    ) -> Option<(PageView, gpui::NativeView)>;
    fn mutate(&self, args: Value, cx: &mut App) -> Answer;
    /// Adds one to a diagnostics count, which only the app may send, and only with consent.
    fn count(&self, event: &'static str);
}
type Desktop = Rc<dyn PluginHost>;

const READY_MS: u64 = 10_000;
const RUN_MS: u64 = 30_000;
const DECIDE_MS: u64 = 400;
const MAX_FETCHES: usize = 8;
const NOTIFY_EVERY: Duration = Duration::from_secs(10);
/// Why a plugin that's on doesn't run while Bay's kill switch holds.
pub const HALTED: &str = "Bay turned plugins off for this release (Settings › Advanced says why)";

type Answer = Result<Value, String>;

/// A plugin in the plugins folder (PluginEntry).
#[derive(Clone, Debug)]
pub struct Entry {
    pub manifest: Manifest,
    pub catalog: bool,
    pub enabled: bool,
    pub status: Status,
    pub error: Option<String>,
}

struct Running {
    portable: Option<portable::Instance>,
    package: bay_plugins::files::Package,
    generation: u64,
    ready: bool,
    waiting: Vec<oneshot::Sender<bool>>,
    runs: BTreeMap<u64, oneshot::Sender<Answer>>,
    next: u64,
    fetches: usize,
    requests: Vec<bay_platform::net::RequestToken>,
    /// Runs the person started (a command, an item): bay.tabs.open works only during one.
    personal: usize,
    notified_at: Option<Instant>,
}

#[derive(Default)]
struct Model {
    refresh_source: Option<fn(&str, &mut App)>,
    desktop: Option<Desktop>,
    saved: Saved,
    /// A failed initial read blocks changes so empty defaults cannot replace the existing document.
    saved_error: Option<String>,
    loaded: bool,
    entries: Vec<Entry>,
    /// Folders in the plugins folder Bay can't run, and why.
    problems: Vec<(String, String)>,
    /// By key (`plugin/id`): what a button shows now, and a sidebar view's items.
    toolbar: BTreeMap<String, Value>,
    views: BTreeMap<String, Vec<Value>>,
    running: BTreeMap<String, Running>,
    action_revision: u64,
    generation: u64,
    halted: bool,
    deleting: BTreeSet<String>,
    secret_jobs: bay_platform::secret_queue::SecretQueue,
    secret_gens: BTreeMap<(String, String), u64>,
}

thread_local! { static MODEL: RefCell<Model> = RefCell::default(); }

use bay_platform::data_dir;

/// Bay's plugins folder: Plugins beside the documents (PluginFolder.root).
pub fn root() -> Option<PathBuf> {
    data_dir().map(|dir| dir.root().join("Plugins"))
}

/// Host-only approval journals, beside rather than inside Plugins.
fn approvals() -> Option<PathBuf> {
    data_dir().map(|dir| dir.root().join(bay_runtime::plugin_install::APPROVALS_DIR))
}

pub fn resource_root() -> Result<PathBuf, String> {
    data_dir()
        .map(|dir| dir.root().join("PluginData"))
        .ok_or_else(|| "Plugin storage unavailable".into())
}

pub fn shutdown() {
    development::stop();
    mods::shutdown();
    recovery::clean_exit();
    let ids = MODEL.with_borrow(|m| m.running.keys().cloned().collect::<Vec<_>>());
    for id in ids {
        stop_one(&id, Status::Off, None);
    }
}

fn secret_account(plugin: &str, key: &str) -> String {
    format!("plugin:{plugin}:{key}")
}

/// Runs secret-store work in the plugins' queue.
fn secret_job<T: Send + 'static>(
    job: impl FnOnce() -> T + Send + 'static,
    cx: &App,
) -> oneshot::Receiver<T> {
    let queue = MODEL.with_borrow(|m| m.secret_jobs.clone());
    queue.run(cx.background_executor(), job)
}

fn writable() -> Result<(), String> {
    MODEL.with_borrow(|m| m.saved_error.clone().map_or(Ok(()), Err))
}

/// Persist the candidate before exposing it to the plugin, its settings pane or native side effects.
fn change_saved<R>(edit: impl FnOnce(&mut Saved) -> Result<R, String>) -> Result<R, String> {
    MODEL.with_borrow_mut(|m| {
        if let Some(error) = &m.saved_error {
            return Err(error.clone());
        }
        let mut next = m.saved.clone();
        let value = edit(&mut next)?;
        let dir = data_dir().ok_or("The plugin data folder isn’t available")?;
        let text = serde_json::to_string(&next).map_err(|e| e.to_string())?;
        dir.write(host::DOC, &text)
            .map_err(|e| format!("Couldn’t save plugins.json: {e}"))?;
        m.saved = next;
        Ok(value)
    })
}

fn post(id: &str, message: &Value) {
    services::call(
        Verb::PluginsPost,
        &json!({ "id": id, "message": message.to_string() }),
        |_| {},
    );
}

fn set_entry(m: &mut Model, id: &str, status: Option<Status>, error: Option<Option<String>>) {
    if let Some(entry) = m.entries.iter_mut().find(|e| e.manifest.id == id) {
        if let Some(status) = status {
            entry.status = status;
        }
        if let Some(error) = error {
            entry.error = error;
        }
    }
}

/// Stops a plugin's sandbox: what it was running fails, and its buttons and views go (stopOne).
fn stop_one(id: &str, status: Status, error: Option<&str>) {
    ui::stop(id);
    panel::stop(id);
    integrations::stop(id);
    page::stop(id);
    if let Some(root) = root() {
        bay_plugins::files::stop_files(&root, id);
    }
    let live = MODEL.with_borrow_mut(|m| {
        let live = m.running.remove(id);
        m.action_revision += 1;
        let mine = format!("{id}/");
        m.toolbar.retain(|k, _| !k.starts_with(&mine));
        m.views.retain(|k, _| !k.starts_with(&mine));
        set_entry(m, id, Some(status), Some(error.map(str::to_owned)));
        live
    });
    if let Some(live) = live {
        live.requests
            .into_iter()
            .for_each(bay_platform::net::cancel_request);
        if let Some(instance) = live.portable {
            instance.resources.stop();
            instance.host.stop();
        } else {
            services::call(Verb::PluginsStop, &json!({ "id": id }), |_| {});
        }
        for (_, run) in live.runs {
            let _ = run.send(Err(error.unwrap_or("The plugin stopped").to_owned()));
        }
        for wake in live.waiting {
            let _ = wake.send(false);
        }
    }
}

/// Works on a running plugin while it's still the run of `generation`.
fn with_live<R>(id: &str, generation: u64, f: impl FnOnce(&mut Running) -> R) -> Option<R> {
    MODEL.with_borrow_mut(|m| {
        m.running
            .get_mut(id)
            .filter(|p| p.generation == generation)
            .map(f)
    })
}

fn current(id: &str, generation: u64) -> bool {
    MODEL.with_borrow(|m| {
        m.running
            .get(id)
            .is_some_and(|p| p.generation == generation)
    })
}

fn removing(id: &str) -> bool {
    MODEL.with_borrow(|m| m.saved.removing.contains(id))
}

fn start_one(manifest: Manifest, cx: &mut App) {
    // A mod has nothing to run; mods::refresh gives it its status.
    if manifest.is_mod() || removing(&manifest.id) {
        return;
    }
    let id = manifest.id.clone();
    if recovery::safe_mode() {
        return stop_one(&id, Status::Off, Some(recovery::PAUSED));
    }
    let checked = root()
        .zip(approvals())
        .ok_or_else(|| {
            bay_plugins::manifest::Refusal("The plugin approval folder isn’t available".into())
        })
        .and_then(|(root, approvals)| {
            bay_runtime::plugin_install::executable(&root, &approvals, &manifest)
                .map(|package| (root, package))
        });
    let (root, package) = match checked {
        Ok(checked) => checked,
        Err(error) => return stop_one(&id, Status::Failed, Some(&error.0)),
    };
    if MODEL.with_borrow(|m| m.halted) {
        return stop_one(&id, Status::Off, Some(HALTED));
    }
    stop_one(&id, Status::Starting, None);
    let v2 = manifest.manifest_version == 2;
    if !v2 && !bay_platform::capabilities::CURRENT.plugin_processes {
        return stop_one(
            &id,
            Status::Failed,
            Some("The legacy plugin runtime is unavailable"),
        );
    }
    if !v2 && let Err(error) = bay_plugins::files::approve_files(&root, &package) {
        return stop_one(&id, Status::Failed, Some(&error.0));
    }
    let generation = MODEL.with_borrow_mut(|m| {
        m.generation += 1;
        m.running.insert(
            id.clone(),
            Running {
                portable: None,
                package: bay_plugins::files::Package {
                    manifest,
                    digest: package.digest.clone(),
                },
                generation: m.generation,
                ready: false,
                waiting: Vec::new(),
                runs: BTreeMap::new(),
                next: 0,
                fetches: 0,
                requests: Vec::new(),
                personal: 0,
                notified_at: None,
            },
        );
        m.generation
    });
    if v2 {
        if let Err(error) = portable::start(&id, generation, package, cx) {
            stop_one(&id, Status::Failed, Some(&error));
        }
        return;
    }
    let started = id.clone();
    services::call(
        Verb::PluginsStart,
        &json!({ "id": id, "generation": generation }),
        move |answer| {
            if answer != Value::Bool(true) && current(&started, generation) {
                stop_one(&started, Status::Failed, Some("This Bay can’t run plugins"));
            }
        },
    );
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(Duration::from_millis(READY_MS))
            .await;
        let late = MODEL.with_borrow(|m| {
            m.running
                .get(&id)
                .is_some_and(|p| p.generation == generation && !p.ready)
        });
        if late {
            stop_one(&id, Status::Failed, Some("The plugin’s script didn’t load"));
            cx.update(|cx| cx.refresh_windows());
        }
    })
    .detach();
}

/// Lists the plugins folder again: new plugins come in off, changed ones restart, removed ones stop (reloadPlugins).
pub fn reload(cx: &mut App) {
    let recovery = root()
        .zip(approvals())
        .map_or_else(Vec::new, |(root, approvals)| {
            bay_runtime::plugin_install::recover_all(&root, &approvals)
        });
    let (manifests, mut problems) =
        root().map_or_else(Default::default, |r| bay_plugins::files::manifests(&r));
    problems.extend(recovery);
    let grants = approvals();
    let gone: Vec<String> = MODEL.with_borrow(|m| {
        m.running
            .keys()
            .filter(|id| !manifests.iter().any(|p| p.id == **id))
            .cloned()
            .collect()
    });
    for id in gone {
        stop_one(&id, Status::Off, None);
    }
    MODEL.with_borrow_mut(|m| {
        let entries = manifests
            .iter()
            .map(|manifest| {
                let was = m.entries.iter().find(|e| e.manifest.id == manifest.id);
                Entry {
                    catalog: grants.as_deref().is_some_and(|dir| {
                        bay_runtime::plugin_catalog::installed(dir, &manifest.id)
                    }),
                    manifest: manifest.clone(),
                    enabled: if manifest.is_mod() {
                        mods::enabled_in_prefs(&manifest.id)
                    } else {
                        m.saved.enabled.get(&manifest.id) == Some(&true)
                    },
                    status: was
                        .filter(|w| w.manifest == *manifest)
                        .map_or(Status::Off, |w| w.status),
                    error: was.and_then(|w| w.error.clone()),
                }
            })
            .collect();
        m.entries = entries;
        m.problems = problems;
        m.loaded = true;
    });
    mods::refresh();
    for manifest in manifests.into_iter().filter(|m| !m.is_mod()) {
        let (enabled, halted, live) = MODEL.with_borrow(|m| {
            (
                m.saved.enabled.get(&manifest.id) == Some(&true),
                m.halted,
                m.running
                    .get(&manifest.id)
                    .map(|p| p.package.manifest == manifest),
            )
        });
        if removing(&manifest.id) {
            stop_one(
                &manifest.id,
                Status::Failed,
                Some("Removal pending. Unlock the secret store and retry Remove."),
            );
        } else if !enabled {
            stop_one(&manifest.id, Status::Off, None);
        } else if halted {
            stop_one(&manifest.id, Status::Off, Some(HALTED));
        } else if recovery::safe_mode() {
            stop_one(&manifest.id, Status::Off, Some(recovery::PAUSED));
        } else if live != Some(true) {
            start_one(manifest, cx);
        }
    }
    development::start(cx);
    cx.refresh_windows();
}

/// Starts the plugin service: its saved state, the sandboxes' messages, and the plugins that are on.
pub fn start(
    desktop: Desktop,
    halted: bool,
    mods_halted: bool,
    refresh_source: fn(&str, &mut App),
    cx: &mut App,
) {
    recovery::install(cx);
    set_plugin_sources(live_source);
    let observer = desktop.clone();
    desktop
        .subscribe(
            cx,
            Box::new(move |cx| portable::changed(observer.as_ref(), cx)),
        )
        .detach();
    let saved = data_dir()
        .ok_or_else(|| "The plugin data folder isn’t available".to_owned())
        .and_then(|d| d.read(host::DOC).map_err(|e| e.to_string()))
        .and_then(|text| Saved::read(text.as_deref()).map_err(|e| e.to_string()));
    let (saved, saved_error) = match saved {
        Ok(saved) => (saved, None),
        Err(error) => (
            Saved::default(),
            Some(format!("Couldn’t read plugins.json: {error}")),
        ),
    };
    let secret_jobs = bay_platform::secret_queue::SecretQueue::start(cx);
    MODEL.with_borrow_mut(|m| {
        m.desktop = Some(desktop);
        m.saved = saved;
        m.saved_error = saved_error;
        m.halted = halted;
        m.secret_jobs = secret_jobs;
        m.refresh_source = Some(refresh_source);
    });
    mods::start(mods_halted);
    let (to, mut events) = mpsc::unbounded();
    for event in [Event::PluginsMessage, Event::PluginsExit] {
        let to = to.clone();
        services::subscribe(event, move |payload| {
            let _ = to.unbounded_send((event, payload));
        });
    }
    cx.spawn(async move |cx| {
        while let Some((event, payload)) = events.next().await {
            cx.update(|cx| hear(event, &payload, cx));
        }
    })
    .detach();
    reload(cx);
    let left = root().map_or_else(Vec::new, |root| {
        MODEL.with_borrow(|m| m.saved.half_removed(&root))
    });
    for id in left {
        delete(&id, cx);
    }
}

/// A kill switch turned plugins off or on again: they stop or start, and what the person chose stays saved.
pub fn set_halted(halted: bool, cx: &mut App) {
    let changed = MODEL.with_borrow_mut(|m| std::mem::replace(&mut m.halted, halted) != halted);
    if changed && MODEL.with_borrow(|m| m.desktop.is_some()) {
        reload(cx);
    }
}

fn hear(event: Event, payload: &Value, cx: &mut App) {
    let Some(id) = payload.get("id").and_then(Value::as_str) else {
        return;
    };
    if !MODEL.with_borrow(|m| {
        m.running
            .get(id)
            .is_some_and(|p| p.portable.is_none() && host::current_event(payload, p.generation))
    }) {
        return;
    }
    match event {
        Event::PluginsExit => {
            let reason = payload
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("stopped");
            stop_one(
                id,
                Status::Failed,
                Some(&format!("The plugin’s page {reason}")),
            );
            cx.refresh_windows();
        }
        Event::PluginsMessage => {
            if let Some(message) = payload
                .get("message")
                .and_then(Value::as_str)
                .and_then(protocol::message)
            {
                on_message(id, message, cx);
            }
        }
        _ => {}
    }
}

fn on_message(id: &str, message: Message, cx: &mut App) {
    match message {
        Message::Ready => {
            let waiting = MODEL.with_borrow_mut(|m| {
                let live = m.running.get_mut(id).filter(|p| !p.ready)?;
                live.ready = true;
                m.action_revision += 1;
                let waiting = std::mem::take(&mut live.waiting);
                set_entry(m, id, Some(Status::Running), None);
                Some(waiting)
            });
            if waiting.is_some() {
                integrations::ready(id, cx);
            }
            for wake in waiting.into_iter().flatten() {
                let _ = wake.send(true);
            }
            cx.refresh_windows();
        }
        Message::Log { level, text } if level == "error" => {
            let text: String = text.chars().take(2000).collect();
            MODEL.with_borrow_mut(|m| set_entry(m, id, None, Some(Some(text))));
            cx.refresh_windows();
        }
        Message::Log { .. } => {}
        Message::Done { n, answer } => {
            let run = MODEL.with_borrow_mut(|m| m.running.get_mut(id)?.runs.remove(&n));
            if let Some(run) = run {
                let _ = run.send(answer);
            }
        }
        Message::Call { n, method, args } => {
            let Some((manifest, generation)) = MODEL.with_borrow(|m| {
                m.running
                    .get(id)
                    .map(|p| (p.package.manifest.clone(), p.generation))
            }) else {
                return;
            };
            let id = id.to_owned();
            match protocol::check(&manifest, &method, &args) {
                Err(error) => post(
                    &id,
                    &json!({ "t": "reply", "n": n, "ok": false, "e": error }),
                ),
                Ok(call) => {
                    cx.spawn(async move |cx| {
                        let answer = calls::execute(&id, generation, &manifest, call, cx).await;
                        if current(&id, generation) {
                            post(
                                &id,
                                &match answer {
                                    Ok(v) => json!({ "t": "reply", "n": n, "ok": true, "v": v }),
                                    Err(e) => json!({ "t": "reply", "n": n, "ok": false, "e": e }),
                                },
                            );
                        }
                    })
                    .detach();
                }
            }
        }
    }
}

/// A plugin's settings as it reads them: its defaults, what the person set, and its secrets (settingsOf).
async fn settings_of(manifest: &Manifest, cx: &AsyncApp) -> Value {
    let (mine, secrets, queue) = MODEL.with_borrow(|m| {
        (
            m.saved
                .settings
                .get(&manifest.id)
                .cloned()
                .unwrap_or_default(),
            m.saved
                .secrets
                .get(&manifest.id)
                .cloned()
                .unwrap_or_default(),
            m.secret_jobs.clone(),
        )
    });
    let secret_keys: Vec<(String, String)> = manifest
        .settings
        .iter()
        .filter(|setting| {
            manifest.manifest_version == 1 && setting.is_secret() && secrets.contains(&setting.key)
        })
        .map(|setting| {
            (
                setting.key.clone(),
                secret_account(&manifest.id, &setting.key),
            )
        })
        .collect();
    let loaded_secrets: BTreeMap<String, String> = if secret_keys.is_empty() {
        BTreeMap::new()
    } else {
        let store = Secrets::for_process();
        queue
            .run(cx.background_executor(), move || {
                secret_keys
                    .into_iter()
                    .filter_map(|(key, account)| store.account(&account).map(|value| (key, value)))
                    .collect()
            })
            .await
            .unwrap_or_default()
    };
    let mut values = Map::new();
    for setting in &manifest.settings {
        let value = protocol::saved_setting(
            setting,
            mine.get(&setting.key),
            loaded_secrets.get(&setting.key).map(String::as_str),
        );
        values.insert(setting.key.clone(), value);
    }
    Value::Object(values)
}

fn settings_changed(id: &str, cx: &mut App) {
    let live = MODEL.with_borrow(|m| {
        m.running
            .get(id)
            .filter(|p| p.ready)
            .map(|p| (p.package.manifest.clone(), p.generation))
    });
    if let Some((manifest, generation)) = live {
        let id = id.to_owned();
        cx.spawn(async move |cx| {
            let data = settings_of(&manifest, cx).await;
            if current(&id, generation) {
                if portable::settings(&id, generation, &data) {
                    return;
                }
                post(
                    &id,
                    &json!({ "t": "event", "name": "settings", "data": data }),
                );
            }
        })
        .detach();
    }
    cx.refresh_windows();
}

// MARK: What the windows read

/// The plugins in the folder, as the pane lists them.
pub fn entries() -> Vec<Entry> {
    MODEL.with_borrow(|m| m.entries.clone())
}

/// Whether the folder was read yet.
pub fn loaded() -> bool {
    MODEL.with_borrow(|m| m.loaded)
}

/// The folders in the plugins folder Bay can't run, and why.
pub fn problems() -> Vec<(String, String)> {
    MODEL.with_borrow(|m| {
        let mut problems = m.problems.clone();
        if let Some(error) = &m.saved_error {
            problems.push((host::DOC.to_owned(), error.clone()));
        }
        problems
    })
}

/// The plugins whose contributions show: turned on, and not failed (activePlugins).
pub fn active() -> Vec<Manifest> {
    MODEL.with_borrow(|m| {
        m.entries
            .iter()
            .filter(|e| {
                e.enabled && !m.halted && !recovery::safe_mode() && e.status != Status::Failed
            })
            .map(|e| e.manifest.clone())
            .collect()
    })
}

/// What a toolbar button shows now (bay.toolbar.set), by key.
pub fn toolbar_state(key: &str) -> Option<Value> {
    MODEL.with_borrow(|m| m.toolbar.get(key).cloned())
}

/// A sidebar view's items, by key; None until the plugin sets them.
pub fn view_items(key: &str) -> Option<Vec<Value>> {
    MODEL.with_borrow(|m| m.views.get(key).cloned())
}

/// A setting's value as the pane shows it: what the person set, or its default.
pub fn setting(id: &str, declaration: &bay_plugins::manifest::Setting) -> Value {
    MODEL.with_borrow(|m| {
        protocol::saved_setting(
            declaration,
            m.saved
                .settings
                .get(id)
                .and_then(|values| values.get(&declaration.key)),
            None,
        )
    })
}

/// Whether a secret setting has a value in the keychain.
pub fn secret_set(id: &str, key: &str) -> bool {
    MODEL.with_borrow(|m| m.saved.secret_set(id, key))
}

/// Whether Bay's kill switch has plugins off.
pub fn halted() -> bool {
    MODEL.with_borrow(|m| m.halted)
}

fn manifest_of(id: &str) -> Result<Manifest, String> {
    MODEL
        .with_borrow(|m| {
            m.entries
                .iter()
                .find(|e| e.manifest.id == id)
                .map(|e| e.manifest.clone())
        })
        .ok_or_else(|| "No such plugin".to_owned())
}

// MARK: What the windows do

/// Turns a plugin on (starting it with its current files, even if its manifest didn't change) or off.
pub fn set_enabled(id: &str, enabled: bool, cx: &mut App) {
    if removing(id) {
        return;
    }
    if manifest_of(id).is_ok_and(|m| m.is_mod()) {
        return mods::set_enabled(id, enabled, cx);
    }
    if let Err(error) = change_saved(|saved| {
        saved.enabled.insert(id.to_owned(), enabled);
        Ok(())
    }) {
        eprintln!("bay: plugin {id} wasn't changed: {error}");
        return;
    }
    stop_one(id, Status::Off, None);
    reload(cx);
}

/// Removes a plugin, its files, settings, secrets and storage (deletePlugin).
pub fn delete(id: &str, cx: &mut App) {
    if !bay_plugins::manifest::valid_id(id) || MODEL.with_borrow(|m| m.deleting.contains(id)) {
        return;
    }
    let keys = MODEL.with_borrow(|m| {
        m.saved
            .secrets
            .get(id)
            .into_iter()
            .flatten()
            .cloned()
            .chain(
                m.secret_gens
                    .keys()
                    .filter(|(plugin, _)| plugin == id)
                    .map(|(_, key)| key.clone()),
            )
            .collect::<BTreeSet<_>>()
    });
    if let Err(error) = change_saved(|saved| {
        saved.begin_removal(id, &keys);
        Ok(())
    }) {
        eprintln!("bay: plugin {id} wasn't removed: {error}");
        return;
    }
    if manifest_of(id).is_ok_and(|m| m.is_mod()) {
        mods::forget(id);
    }
    stop_one(id, Status::Off, None);
    let accounts = MODEL.with_borrow_mut(|m| {
        m.deleting.insert(id.to_owned());
        keys.into_iter()
            .map(|key| {
                *m.secret_gens
                    .entry((id.to_owned(), key.clone()))
                    .or_default() += 1;
                secret_account(id, &key)
            })
            .collect::<Vec<_>>()
    });
    let answer = secret_job(
        move || {
            let store = Secrets::for_process();
            accounts
                .iter()
                .all(|account| store.set_account(account, None))
        },
        cx,
    );
    let id = id.to_owned();
    let base = resource_root();
    cx.spawn(async move |cx| {
        let cleared = answer.await == Ok(true);
        let owner = id.clone();
        let removed =
            cleared
                && cx
                    .background_executor()
                    .spawn(async move {
                        base.and_then(|base| bay_plugins::disk::uninstall(&base, &owner))
                    })
                    .await
                    .is_ok();
        MODEL.with_borrow_mut(|m| m.deleting.remove(&id));
        // The approval and the folder go before the mark: until both are gone, the removal can be asked for again.
        if removed && let Some((root, grants)) = root().zip(approvals()) {
            let gone = bay_runtime::plugin_install::uninstall(&root, &grants, &id)
                .map_err(|e| e.0)
                .and_then(|()| {
                    change_saved(|saved| {
                        saved.forget(&id);
                        Ok(())
                    })
                });
            if let Err(error) = gone {
                eprintln!("bay: plugin {id} removal failed: {error}");
            }
        }
        cx.update(reload);
    })
    .detach();
}

/// Saves a setting the person changed (setPluginSetting); the plugin hears its settings again.
pub fn set_setting(id: &str, key: &str, value: Value, cx: &mut App) -> Result<(), String> {
    let manifest = manifest_of(id)?;
    let value = manifest
        .settings
        .iter()
        .find(|s| s.key == key)
        .and_then(|s| protocol::setting_value(s, &value))
        .ok_or("That isn’t a value this setting takes")?;
    change_saved(|saved| {
        saved
            .settings
            .entry(id.to_owned())
            .or_default()
            .insert(key.to_owned(), value);
        Ok(())
    })?;
    settings_changed(id, cx);
    Ok(())
}

/// Keeps a secret setting in the keychain; None forgets it (setPluginSecret).
pub fn set_secret(
    id: &str,
    key: &str,
    secret: Option<&str>,
    cx: &mut App,
) -> Result<oneshot::Receiver<bool>, String> {
    writable()?;
    if removing(id) {
        return Err("Removal pending".into());
    }
    let manifest = manifest_of(id)?;
    if !manifest
        .settings
        .iter()
        .any(|s| s.key == key && s.is_secret())
    {
        return Err("No such secret".into());
    }
    let secret = secret.filter(|s| !s.is_empty()).map(str::to_owned);
    let has_secret = secret.is_some();
    let (id, key) = (id.to_owned(), key.to_owned());
    let generation = MODEL.with_borrow_mut(|m| {
        let slot = m.secret_gens.entry((id.clone(), key.clone())).or_default();
        *slot += 1;
        *slot
    });
    let account = secret_account(&id, &key);
    let store = Secrets::for_process();
    let answer = secret_job(move || store.set_account(&account, secret.as_deref()), cx);
    let (complete, result) = oneshot::channel();
    cx.spawn(async move |cx| {
        if answer.await != Ok(true) {
            let _ = complete.send(false);
            cx.update(|cx| cx.refresh_windows());
            return;
        }
        cx.update(|cx| {
            let current = MODEL.with_borrow(|m| {
                let current = m.secret_gens.get(&(id.clone(), key.clone())) == Some(&generation);
                let exists = m.entries.iter().any(|e| e.manifest.id == id);
                current && exists
            });
            if current {
                match change_saved(|saved| {
                    saved.mark_secret(&id, &key, has_secret);
                    Ok(())
                }) {
                    Ok(()) => {
                        settings_changed(&id, cx);
                        let _ = complete.send(true);
                    }
                    Err(error) => eprintln!("bay: plugin {id}'s {key} wasn't saved: {error}"),
                }
            }
        });
    })
    .detach();
    Ok(result)
}

/// Where a command was run from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    CommandBar,
    Toolbar,
    TabMenu,
}

impl Source {
    fn name(self) -> &'static str {
        match self {
            Source::CommandBar => "commandBar",
            Source::Toolbar => "toolbar",
            Source::TabMenu => "tabMenu",
        }
    }
}

/// Runs one of a plugin's commands on the window's page, or on `tab_id` from the tab menu (runPluginCommandIn).
pub fn run_command(
    window_id: &str,
    plugin: &str,
    command: &str,
    from: Source,
    tab_id: Option<&str>,
    cx: &mut App,
) {
    let Ok(manifest) = manifest_of(plugin) else {
        return;
    };
    if !manifest
        .contributes
        .commands
        .iter()
        .any(|c| c.id == command)
    {
        return;
    }
    if manifest.manifest_version == 2
        && !MODEL.with_borrow(|m| {
            m.desktop.as_ref().is_some_and(|s| {
                plugin_browser::scope(s.store(cx)).is_ok_and(|scope| scope.0 == window_id)
            })
        })
    {
        return;
    }
    let tab = if manifest.permissions.tabs {
        MODEL
            .with_borrow(|m| m.desktop.clone())
            .map_or(Value::Null, |desktop| {
                calls::command_page(desktop.store(cx), window_id, tab_id)
            })
    } else {
        Value::Null
    };
    let Some(generation) = MODEL.with_borrow(|m| m.running.get(plugin).map(|p| p.generation))
    else {
        return;
    };
    let (plugin, command) = (plugin.to_owned(), command.to_owned());
    let mut args = json!({ "source": from.name(), "tab": tab });
    if manifest.manifest_version == 2 {
        args["windowId"] = json!(window_id);
    }
    cx.spawn(async move |cx| {
        if !current(&plugin, generation) {
            return;
        }
        if let Err(error) =
            run_in_plugin(&plugin, "command", &command, args, RUN_MS, true, cx).await
        {
            eprintln!("bay: plugin {plugin}: {error}");
        }
    })
    .detach();
}

/// Runs a menu's or the command bar's choice when it's a plugin's command, `plugin:<plugin>:<command>`; whether it was.
pub fn run_choice(
    window_id: &str,
    choice: &str,
    from: Source,
    tab_id: Option<&str>,
    cx: &mut App,
) -> bool {
    let Some((plugin, command)) = choice
        .strip_prefix("plugin:")
        .and_then(|rest| rest.split_once(':'))
    else {
        return false;
    };
    run_command(window_id, plugin, command, from, tab_id, cx);
    true
}

/// The active plugins' items for a tab's menu, after a separator (pluginTabItems); `run_choice` runs them.
pub fn tab_menu_items() -> Vec<MenuItem> {
    let items: Vec<MenuItem> = active()
        .iter()
        .flat_map(|p| {
            p.contributes.tab_menu.iter().map(|item| {
                let command = p.contributes.commands.iter().find(|c| c.id == item.command);
                MenuItem::action(source_id(&p.id, &item.command), &item.title)
                    .symbol(command.map_or("puzzlepiece.extension", |c| &c.icon))
            })
        })
        .collect();
    if items.is_empty() {
        return items;
    }
    std::iter::once(MenuItem::separator())
        .chain(items)
        .collect()
}

/// The active plugins' commands as the command bar lists them (barActions): id, title, symbol and the words they're
/// found by; a page's only with one. `run_choice` runs them.
pub fn bar_commands(has_page: bool) -> Vec<(String, String, String, Vec<String>)> {
    active()
        .into_iter()
        .flat_map(|p| {
            let (id, name) = (p.id, p.name);
            p.contributes
                .commands
                .into_iter()
                .filter(move |c| has_page || !c.page)
                .map(move |c| {
                    let mut words = c.keywords;
                    words.push(name.clone());
                    (source_id(&id, &c.id), c.title, c.icon, words)
                })
        })
        .collect()
}

/// The person chose an item of a plugin's sidebar view that has no address of its own (selectPluginItem).
pub fn select_item(plugin: &str, view: &str, item: &str, cx: &mut App) {
    let known = view_items(&key(plugin, view)).is_some_and(|items| {
        items
            .iter()
            .any(|i| i.get("id").and_then(Value::as_str) == Some(item))
    });
    if !known {
        return;
    }
    let (plugin, view) = (plugin.to_owned(), view.to_owned());
    let Some(generation) =
        MODEL.with_borrow(|m| m.running.get(&plugin).map(|live| live.generation))
    else {
        return;
    };
    let args = json!({ "item": item });
    cx.spawn(async move |cx| {
        if !current(&plugin, generation) {
            return;
        }
        if let Err(error) = run_in_plugin(&plugin, "item", &view, args, RUN_MS, true, cx).await {
            eprintln!("bay: plugin {plugin}: {error}");
        }
    })
    .detach();
}

/// A plugin's live source, fetched now (pluginSourceItems).
pub async fn source_items(
    plugin: &str,
    source: &str,
    cx: &mut AsyncApp,
) -> Result<Vec<protocol::LiveItem>, String> {
    if !manifest_of(plugin)?
        .contributes
        .live_sources
        .iter()
        .any(|s| s.id == source)
    {
        return Err("No such source".into());
    }
    let value = run_in_plugin(plugin, "source", source, json!({}), RUN_MS, false, cx).await?;
    protocol::live_items(&value)
}

/// A plugin's live source as live folders show it, while its plugin is in the folder (pluginSource).
fn live_source(id: &str) -> Option<SourceInfo> {
    let (plugin, source) = parse_source_id(id)?;
    MODEL.with_borrow(|m| {
        let manifest = &m.entries.iter().find(|e| e.manifest.id == plugin)?.manifest;
        let spec = manifest
            .contributes
            .live_sources
            .iter()
            .find(|s| s.id == source)?;
        Some(SourceInfo {
            id: id.to_owned().into(),
            name: format!("{} ({})", spec.name, manifest.name).into(),
            kind: if spec.kind == "pullRequests" {
                FolderKind::PullRequests
            } else {
                FolderKind::Documents
            },
            site: spec.site.clone().unwrap_or_default().into(),
        })
    })
}

/// The live sources the turned-on plugins add for a kind of folder (pluginSourcesFor).
pub fn sources_for(kind: FolderKind) -> Vec<String> {
    MODEL
        .with_borrow(|m| {
            m.entries
                .iter()
                .filter(|e| e.enabled)
                .flat_map(|e| {
                    let mine = e.manifest.contributes.live_sources.iter();
                    mine.map(|s| source_id(&e.manifest.id, &s.id))
                })
                .collect::<Vec<_>>()
        })
        .into_iter()
        .filter(|id| live_source(id).is_some_and(|s| s.kind == kind))
        .collect()
}

/// Whether a plugin is turned on.
pub fn enabled(id: &str) -> bool {
    MODEL.with_borrow(|m| {
        !m.halted
            && !recovery::safe_mode()
            && m.entries
                .iter()
                .any(|e| e.manifest.id == id && e.enabled && e.status != Status::Failed)
    })
}

/// The running plugins that decide links, in the plugins' order.
fn deciders() -> Vec<String> {
    MODEL.with_borrow(|m| {
        m.entries
            .iter()
            .filter(|e| {
                m.running.get(&e.manifest.id).is_some_and(|p| {
                    p.ready
                        && (e.manifest.permissions.links
                            || p.portable
                                .as_ref()
                                .is_some_and(|instance| instance.hooks.contains("links.decide")))
                })
            })
            .map(|e| e.manifest.id.clone())
            .collect()
    })
}

/// Whether a running plugin decides where links from other apps open.
pub fn decides_links() -> bool {
    !deciders().is_empty()
}

/// Asks the plugins that decide links where one from another app opens: the first answer, in the plugins' order, that
/// isn't null. Each has a moment to answer; one that's slow or fails leaves the link to Bay's rules.
pub async fn decide_link(link: Value, cx: &mut AsyncApp) -> Option<LinkDecision> {
    let asks = deciders().into_iter().map(|id| {
        let (link, mut cx) = (link.clone(), cx.clone());
        async move {
            run_in_plugin(&id, "links", "links", link, DECIDE_MS, false, &mut cx)
                .await
                .ok()
                .and_then(|answer| protocol::link_decision(&answer))
        }
    });
    let answers = futures::future::join_all(asks).await;
    answers.into_iter().flatten().next()
}

// MARK: Harness

/// What the service holds, for the harness: `{"app": "plugins"}`.
#[cfg(feature = "harness")]
pub fn describe() -> Value {
    let (tab_menu, bar) = (tab_menu_items().len(), bar_commands(true));
    let mods = mods::describe();
    MODEL.with_borrow(|m| {
        json!({
            "halted": m.halted,
            "safeMode": recovery::safe_mode(),
            "nativeViews":ui::describe(),
            "mods": mods,
            "loaded": m.loaded,
            "savedError": m.saved_error,
            "plugins": m.entries.iter().map(|e| json!({
                "id": e.manifest.id,
                "enabled": e.enabled,
                "status": format!("{:?}", e.status).to_lowercase(),
                "error": e.error.as_deref().map(|message| bay_runtime::plugin_resources::inspector::status(&e.manifest,message)),
                "diagnostics": portable::diagnostics(&e.manifest.id),
                "development": development::status(&e.manifest.id),
            })).collect::<Vec<_>>(),
            "problems": m.problems.iter().map(|(f, e)| json!({"folder": f, "error": e})).collect::<Vec<_>>(),
            "running": m.running.keys().collect::<Vec<_>>(),
            "toolbar": m.toolbar,
            "views": m.views,
            "storage": m.saved.storage,
            "secrets": m.saved.secrets,
            "panels": panel::describe(),
            "tabMenu": tab_menu,
            "commands": bar,
        })
    })
}

/// The harness's steps: `{"app": "plugins", "do": "reload" | "add" | "enable" | "remove" | "setting" | "secret" |
/// "command" | "button" | "select" | "closePanel" | "source", …}`; the last writes its answer to the log.
#[cfg(feature = "harness")]
pub fn dev(request: &Value, cx: &mut App) {
    let text = |k: &str| {
        request
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let (id, key) = (text("id"), text("key"));
    let window = text("window");
    let window = if window.is_empty() {
        MODEL
            .with_borrow(|m| m.desktop.clone())
            .and_then(|s| s.store(cx).ui.focused_window_id.clone())
            .unwrap_or_default()
    } else {
        window
    };
    let told = |outcome: Result<(), String>| {
        if let Err(error) = outcome {
            eprintln!("bay-dev plugins: {error}");
        }
    };
    match text("do").as_str() {
        "reload" => reload(cx),
        "restart" => recovery::restart(&id, cx),
        "mute" => told(ui::mute(
            &id,
            &text("key"),
            request["on"].as_bool().unwrap_or(true),
            cx,
        )),
        "mod" => mods::dev(request, &id, cx),
        "safeMode" => recovery::set_safe_mode(request["on"].as_bool().unwrap_or(true), cx),
        "catalogInstall" => distribution::select(&id, false, cx),
        "dev" => told(distribution::request("dev", &json!({"path":text("path")}), cx).map(|_| ())),
        "add" => distribution::folder(std::path::Path::new(&text("path")), cx),
        "enable" => set_enabled(&id, request.get("on") != Some(&Value::Bool(false)), cx),
        "remove" => delete(&id, cx),
        "setting" => told(set_setting(
            &id,
            &key,
            request.get("value").cloned().unwrap_or_default(),
            cx,
        )),
        "secret" => {
            told(set_secret(&id, &key, request.get("value").and_then(Value::as_str), cx).map(drop))
        }
        "command" => {
            let from = match text("from").as_str() {
                "tabMenu" => Source::TabMenu,
                _ => Source::CommandBar,
            };
            let tab = Some(text("tab")).filter(|t| !t.is_empty());
            run_choice(
                &window,
                &source_id(&id, &text("command")),
                from,
                tab.as_deref(),
                cx,
            );
        }
        "button" => toolbar::press(&window, &id, &text("button"), cx),
        "select" => select_item(&id, &text("view"), &text("item"), cx),
        "closePanel" => panel::close(&window, cx),
        "source" => {
            cx.spawn(async move |cx| {
                let answer = source_items(&id, &key, cx).await;
                eprintln!("bay-dev plugins source: {answer:?}");
            })
            .detach();
        }
        other => eprintln!("bay-dev plugins: no step {other:?}"),
    }
}
