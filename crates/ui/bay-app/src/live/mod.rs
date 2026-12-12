//! Live folders in the app (activity/index.ts, activityEngine.ts, activityService.ts, activityStore.ts): the folders'
//! state, saved to live.json, their refresh (one at a time per folder, every source asked on its own), the sweep that
//! asks for the stale ones, and the watch on the store (a tab left, a space gone, a tab pinned). The logic is
//! bay_live's; this runs it on the app's executor, the engine's network and the secret store.

pub mod accounts;
mod avatars;
pub mod block;
pub mod card;
mod connection;
mod http;
pub mod icons;
pub mod keyboard;
pub mod menus;
pub mod motion;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use bay_live::net::Endpoints;
use bay_live::refresh::{self, Before};
use bay_live::rows::{BlockLayout, BlockView, block_layout};
use bay_live::sources::{self, SourceEnv};
use bay_live::store::{FolderPatch, LIVE_DOC};
use bay_live::{FolderKind, LiveError, LiveErrorKind, LiveItem, LiveState};
use bay_secrets::Secrets;
use bay_state::Browser;
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use futures::channel::oneshot;
use futures::future::{AbortHandle, Abortable};
use gpui::{App, AsyncApp, Entity};
use serde_json::{Value, json};

use crate::app::{Shell, data_dir, update_store};

/// How many of a folder's sources are asked at once.
const SOURCE_CONCURRENCY: usize = 4;
/// How soon a change is written (the store's debounce).
const SAVE_AFTER: Duration = Duration::from_millis(800);
/// How soon after the store moves the app looks at it for what changes the folders (tabs left, spaces gone): changes
/// closer together are looked at once.
const WATCH_AFTER: Duration = Duration::from_millis(250);

type SecretJob = Box<dyn FnOnce() + Send>;

/// Secret-store reads and writes, off the UI thread in strict FIFO order.
#[derive(Clone, Default)]
pub(crate) struct SecretQueue(Option<UnboundedSender<SecretJob>>);

impl gpui::Global for SecretQueue {}

impl SecretQueue {
    /// Starts the queue's worker on the app's executor.
    pub(crate) fn start(cx: &mut App) -> Self {
        if let Some(queue) = cx.try_global::<Self>() {
            return queue.clone();
        }
        let (tx, mut jobs) = unbounded::<SecretJob>();
        cx.spawn(async move |cx| {
            while let Some(job) = jobs.next().await {
                cx.background_executor().spawn(async move { job() }).await;
            }
        })
        .detach();
        let queue = Self(Some(tx));
        cx.set_global(queue.clone());
        queue
    }

    /// Runs `job` in its turn (at once, off the UI thread, before the queue starts). The answer is cancelled when the
    /// queue has stopped.
    pub(crate) fn run<T: Send + 'static>(
        &self,
        executor: &gpui::BackgroundExecutor,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> oneshot::Receiver<T> {
        let (reply, answer) = oneshot::channel();
        let job: SecretJob = Box::new(move || {
            let _ = reply.send(job());
        });
        match &self.0 {
            Some(tx) => {
                let _ = tx.unbounded_send(job);
            }
            None => executor.spawn(async move { job() }).detach(),
        }
        answer
    }
}

/// The live folders' state and what their refresh and connections keep.
pub struct Model {
    pub state: LiveState,
    pub endpoints: Endpoints,
    secrets: Secrets,
    secret_jobs: SecretQueue,
    /// The folders refreshing now: a second ask while one runs is the same refresh.
    running: HashSet<String>,
    refreshes: HashMap<String, AbortHandle>,
    /// The sources each folder heard from last, so an item that arrives quietly is not shown as new.
    fetched_sources: HashMap<String, HashSet<String>>,
    /// Each account's generation: a disconnect moves it, so a late answer cannot bring the account back.
    account_gens: HashMap<String, Arc<AtomicU64>>,
    connections: HashMap<String, connection::Attempt>,
    blocked_secrets: HashSet<String>,
    /// A failed initial load must never be saved back as empty defaults.
    load_error: Option<String>,
    dirty_since: Option<Instant>,
    /// The folders whose completed footer the pointer is on.
    pub completed_open: HashSet<String>,
    /// Each window's shown tab when last looked, and when each folder was last nudged.
    last_active: HashMap<String, String>,
    last_nudge: HashMap<String, i64>,
    last_focused: Option<String>,
    /// The sign-in an account is having (GitHub's device flow, Google's tab).
    pub flow: Option<accounts::Flow>,
    next_id: u64,
    /// Wakes the watch: the store or the folders moved.
    wake: Option<UnboundedSender<()>>,
}

thread_local! {
    static MODEL: RefCell<Option<Model>> = const { RefCell::new(None) };
}

/// Now, in milliseconds.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Works on the model (None before the app started it).
pub fn with<R>(f: impl FnOnce(&mut Model) -> R) -> Option<R> {
    MODEL.with_borrow_mut(|m| m.as_mut().map(f))
}

/// Reads the folders' state (the defaults before the app started).
pub fn read<R>(f: impl FnOnce(&LiveState) -> R) -> R {
    MODEL.with_borrow(|m| match m {
        Some(m) => f(&m.state),
        None => f(&LiveState::default()),
    })
}

/// Changes the folders' state: it's saved soon, and the windows draw it.
pub fn change<R>(cx: &mut App, f: impl FnOnce(&mut LiveState) -> R) -> Option<R> {
    let out = with(|m| {
        let out = f(&mut m.state);
        m.dirtied();
        out
    });
    cx.refresh_windows();
    out
}

fn read_doc() -> Result<Option<String>, String> {
    let dir = data_dir().ok_or_else(|| "The document folder isn't available".to_owned())?;
    dir.read(LIVE_DOC).map_err(|error| error.to_string())
}

fn save_state(state: &LiveState) -> Result<(), String> {
    let text = read_doc()?;
    let saved = state
        .save_into_checked(text.as_deref())
        .map_err(str::to_owned)?;
    let dir = data_dir().ok_or_else(|| "The document folder isn't available".to_owned())?;
    dir.write(LIVE_DOC, &saved)
        .map_err(|error| error.to_string())
}

/// Writes live.json now: this state's keys, every other one (the calendar's) as the file has it.
pub fn flush() {
    let Some(result) = with(|m| {
        if let Some(error) = &m.load_error {
            return Err(error.clone());
        }
        save_state(&m.state)
    }) else {
        return;
    };
    with(|m| {
        // Keep a failed write pending, with a fresh debounce instead of an already expired deadline.
        m.dirty_since = result
            .as_ref()
            .err()
            .filter(|_| m.load_error.is_none())
            .map(|_| Instant::now());
    });
    if let Err(error) = result {
        eprintln!("bay: live.json couldn't be saved: {error}");
    }
}

impl Model {
    /// The state changed: it's saved once it has been still for a moment.
    fn dirtied(&mut self) {
        if self.dirty_since.is_none() {
            self.dirty_since = Some(Instant::now());
            if let Some(wake) = &self.wake {
                let _ = wake.unbounded_send(());
            }
        }
    }

    /// When the watch next has work: the save, or the sweep while there are folders.
    fn next_wake(&self, last_sweep: Instant) -> Option<Instant> {
        let save = self.dirty_since.map(|at| at + SAVE_AFTER);
        let sweep = (!self.state.folder_order.is_empty())
            .then(|| last_sweep + Duration::from_millis(refresh::SWEEP_MS));
        save.into_iter().chain(sweep).min()
    }

    fn new_id(&mut self, prefix: &str) -> String {
        self.next_id += 1;
        format!("{prefix}-{:x}-{:x}", now(), self.next_id)
    }

    pub fn account_gen(&self, source: &str) -> u64 {
        self.account_gens
            .get(source)
            .map_or(0, |epoch| epoch.load(Ordering::SeqCst))
    }

    pub fn bump_account(&mut self, source: &str) {
        self.account_epoch(source).fetch_add(1, Ordering::SeqCst);
    }

    fn account_epoch(&mut self, source: &str) -> Arc<AtomicU64> {
        self.account_gens
            .entry(source.to_owned())
            .or_default()
            .clone()
    }

    fn account_current(&self, source: &str, generation: u64) -> bool {
        self.account_gen(source) == generation
            && self.state.accounts.contains_key(source)
            && !self.blocked_secrets.contains(source)
    }
}

/// Starts the live folders: their state from live.json, the first refresh once the app settles, the sweep, the save
/// and the watch on the store.
pub fn start(shell: &Entity<Shell>, cx: &mut App) {
    let mock = std::env::var("BAY_LIVE_MOCK").ok();
    let (wake, mut woken) = unbounded::<()>();
    let secret_jobs = SecretQueue::start(cx);
    let loaded = read_doc().and_then(|text| {
        if let Some(text) = &text {
            serde_json::from_str::<serde_json::Map<String, Value>>(text)
                .map_err(|error| format!("live.json isn't a readable object: {error}"))?;
        }
        Ok(text)
    });
    if let Err(error) = &loaded {
        eprintln!("bay: live.json couldn't be loaded; saving is disabled until restart: {error}");
    }
    MODEL.with_borrow_mut(|m| {
        *m = Some(Model {
            state: LiveState::load(loaded.as_ref().ok().and_then(|text| text.as_deref())),
            endpoints: Endpoints::with_mock(mock.as_deref()),
            secrets: Secrets::for_process(),
            secret_jobs,
            running: HashSet::new(),
            refreshes: HashMap::new(),
            fetched_sources: HashMap::new(),
            account_gens: HashMap::new(),
            connections: HashMap::new(),
            blocked_secrets: HashSet::new(),
            load_error: loaded.err(),
            dirty_since: None,
            completed_open: HashSet::new(),
            last_active: HashMap::new(),
            last_nudge: HashMap::new(),
            last_focused: None,
            flow: None,
            next_id: 0,
            wake: Some(wake.clone()),
        })
    });
    let mut seen = shell.read(cx).revision();
    cx.observe(shell, move |shell, cx| {
        let revision = shell.read(cx).revision();
        if revision != seen {
            seen = revision;
            let _ = wake.unbounded_send(());
        }
    })
    .detach();
    let shell = shell.clone();
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(Duration::from_millis(refresh::FIRST_REFRESH_MS))
            .await;
        cx.update(|cx| {
            for id in read(|s| s.folder_order.clone()) {
                refresh_folder(&id, cx);
            }
        });
        // Asleep until the store or the folders move, a save waits or the sweep is due (only with folders).
        let mut last_sweep = Instant::now();
        loop {
            cx.update(|cx| {
                if with(|m| m.dirty_since.is_some_and(|at| at.elapsed() >= SAVE_AFTER))
                    == Some(true)
                {
                    flush();
                }
                watch_store(&shell, cx);
                // The sweep asks for the folders that are stale, on the sweep's grid.
                if last_sweep.elapsed() >= Duration::from_millis(refresh::SWEEP_MS) {
                    last_sweep = Instant::now();
                    for id in read(|s| refresh::due_folders(s, now())) {
                        refresh_folder(&id, cx);
                    }
                }
            });
            let woke = match with(|m| m.next_wake(last_sweep)).flatten() {
                Some(at) => {
                    let timer = cx
                        .background_executor()
                        .timer(at.saturating_duration_since(Instant::now()));
                    matches!(
                        futures::future::select(timer, woken.next()).await,
                        futures::future::Either::Right(_)
                    )
                }
                None => match woken.next().await {
                    Some(()) => true,
                    None => return,
                },
            };
            if woke {
                cx.background_executor().timer(WATCH_AFTER).await;
                while woken.try_recv().is_ok() {}
            }
        }
    })
    .detach();
}

/// What the store's changes do to the folders (activityService's subscriptions): a tab whose folder went or that was
/// pinned leaves its folder, a space that went takes its folders, a window that comes forward asks for its stale
/// folders, and leaving an item's tab refreshes its folder a moment later.
fn watch_store(shell: &Entity<Shell>, cx: &mut App) {
    let (orphans, gone_spaces, active, focused) = {
        let b = &shell.read(cx).store;
        read(|s| motion::prune(b, s));
        let folders = read(|s| {
            s.folders
                .iter()
                .map(|(id, f)| (id.clone(), f.space_id.clone()))
                .collect::<BTreeMap<_, _>>()
        });
        let orphans: Vec<String> = b
            .tabs
            .values()
            .filter(|t| {
                t.live_item
                    .as_ref()
                    .is_some_and(|l| !folders.contains_key(&l.folder_id) || t.pinned_page())
            })
            .map(|t| t.id.clone())
            .collect();
        let gone_spaces: Vec<String> = folders
            .iter()
            .filter(|(_, space)| !b.spaces.contains_key(*space))
            .map(|(id, _)| id.clone())
            .collect();
        let active: Vec<(String, String)> = b
            .window_order
            .iter()
            .filter_map(|w| Some((w.clone(), b.active_tab_id(w, None)?)))
            .collect();
        (orphans, gone_spaces, active, b.ui.focused_window_id.clone())
    };
    if !orphans.is_empty() {
        update_store(shell, cx, |b| {
            for id in &orphans {
                if let Some(t) = b.tabs.get_mut(id) {
                    t.live_item = None;
                }
            }
        });
    }
    if !gone_spaces.is_empty() {
        change(cx, |s| {
            for id in &gone_spaces {
                s.remove_folder(id);
            }
        });
        gone_spaces.iter().for_each(|id| cancel_refresh(id));
    }
    // The tab a window showed before, when it was an item's: its folder refreshes a moment later.
    let mut nudge = Vec::new();
    let previous: Vec<(String, String)> = with(|m| {
        let before = m.last_active.clone();
        m.last_active = active.iter().cloned().collect();
        before.into_iter().collect()
    })
    .unwrap_or_default();
    {
        let b = &shell.read(cx).store;
        for (w, before) in previous {
            if active.iter().any(|(aw, at)| *aw == w && *at == before) {
                continue;
            }
            if let Some(folder) = b
                .tabs
                .get(&before)
                .and_then(|t| t.live_item.as_ref())
                .map(|l| l.folder_id.clone())
            {
                nudge.push(folder);
            }
        }
    }
    for folder in nudge {
        let due = with(|m| {
            let last = m.last_nudge.get(&folder).copied().unwrap_or(0);
            let due = now() - last >= refresh::NUDGE_EVERY_MS;
            if due {
                m.last_nudge.insert(folder.clone(), now());
            }
            due
        });
        if due == Some(true) {
            cx.spawn(async move |cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(refresh::NUDGE_DELAY_MS))
                    .await;
                cx.update(|cx| refresh_folder(&folder, cx));
            })
            .detach();
        }
    }
    // A window came forward: the folders a minute old or more refresh.
    let came_forward = with(|m| {
        let changed = focused.is_some() && m.last_focused != focused;
        m.last_focused = focused.clone();
        changed
    });
    if came_forward == Some(true) {
        let stale: Vec<String> = read(|s| {
            s.folder_order
                .iter()
                .filter(|id| refresh::due(s, id, refresh::STALE_ON_FOCUS_MS, now()))
                .cloned()
                .collect()
        });
        for id in stale {
            refresh_folder(&id, cx);
        }
    }
}

/// Reads an account's secret off the UI thread through the FIFO secret queue.
async fn read_secret(source: &str, generation: u64, cx: &AsyncApp) -> Option<String> {
    let (secrets, account, queue, epoch) = with(|m| {
        m.account_current(source, generation).then(|| {
            (
                m.secrets.clone(),
                m.endpoints.secret_account(source),
                m.secret_jobs.clone(),
                m.account_epoch(source),
            )
        })
    })??;
    queue
        .run(cx.background_executor(), move || {
            if epoch.load(Ordering::SeqCst) != generation {
                return None;
            }
            let secret = secrets.account(&account);
            (epoch.load(Ordering::SeqCst) == generation)
                .then_some(secret)
                .flatten()
        })
        .await
        .ok()
        .flatten()
}

/// Queues a secret-store write or delete off the UI thread in strict FIFO order.
pub(super) fn queue_secret_write(
    source: &str,
    secret: Option<String>,
    cx: &mut App,
) -> Option<oneshot::Receiver<bool>> {
    let (secrets, account, queue) = with(|m| {
        (
            m.secrets.clone(),
            m.endpoints.secret_account(source),
            m.secret_jobs.clone(),
        )
    })?;
    Some(queue.run(cx.background_executor(), move || {
        secrets.set_account(&account, secret.as_deref())
    }))
}

/// What a source's fetch reaches: its secret, refreshed for Google Drive.
async fn source_secret(source: &str, http: &http::EngineHttp, cx: &AsyncApp) -> Option<String> {
    let (generation, endpoints, client) = with(|m| {
        m.account_current(source, m.account_gen(source)).then(|| {
            (
                m.account_gen(source),
                m.endpoints.clone(),
                m.state.config.google_client_id.clone(),
            )
        })
    })??;
    let secret = read_secret(source, generation, cx).await?;
    if with(|m| m.account_current(source, generation)) != Some(true) {
        return None;
    }
    if source != "gdrive" {
        return Some(secret);
    }
    match bay_live::connect::google_token(http, &endpoints, &secret, &client, now()).await {
        Ok((token, kept)) => {
            if with(|m| m.account_current(source, generation)) != Some(true) {
                return None;
            }
            if let Some(kept) = kept {
                let write = cx.update(|cx| {
                    let (secrets, account, queue, epoch) = with(|m| {
                        m.account_current(source, generation).then(|| {
                            (
                                m.secrets.clone(),
                                m.endpoints.secret_account(source),
                                m.secret_jobs.clone(),
                                m.account_epoch(source),
                            )
                        })
                    })
                    .flatten()?;
                    Some(queue.run(cx.background_executor(), move || {
                        epoch.load(Ordering::SeqCst) == generation
                            && secrets.set_account(&account, Some(&kept))
                    }))
                });
                if let Some(write) = write {
                    let _ = write.await;
                }
            }
            (with(|m| m.account_current(source, generation)) == Some(true)).then_some(token)
        }
        Err(_) => None,
    }
}

/// A plugin's live source's items (pluginSource): its plugin answers, through its sandbox.
async fn plugin_items(source: &str, cx: &mut AsyncApp) -> Result<Vec<LiveItem>, LiveError> {
    let off = || LiveError::new(LiveErrorKind::NotConfigured, "The plugin is off");
    let (plugin, name) = crate::plugins::parse_source_id(source).ok_or_else(off)?;
    if !crate::plugins::enabled(plugin) {
        return Err(off());
    }
    let items = crate::plugins::source_items(plugin, name, cx)
        .await
        .map_err(LiveError::other)?;
    Ok(items
        .into_iter()
        .map(|item| LiveItem {
            id: format!("{source}:{}", item.id),
            source: source.to_owned(),
            url: item.url,
            title: item.title,
            subtitle: item.subtitle.unwrap_or_default(),
            icon: item.icon,
            updated_at: item.updated_at.map_or_else(now, |at| at as i64),
            section: None,
            pr: None,
            doc: None,
        })
        .collect())
}

/// Cancels the whole refresh, including queued sources and the missing-item pass.
pub fn cancel_refresh(folder: &str) {
    let abort = with(|m| {
        m.running.remove(folder);
        if let Some(status) = m.state.status.get_mut(folder) {
            status.state = bay_live::FolderState::Idle;
        }
        m.refreshes.remove(folder)
    })
    .flatten();
    if let Some(abort) = abort {
        abort.abort();
    }
    http::cancel_folder(folder);
}

/// Disconnecting a source cancels the refreshes that still hold its old account snapshot.
pub fn cancel_source_refreshes(source: &str) {
    let folders = read(|s| {
        s.folders
            .values()
            .filter(|f| f.sources.iter().any(|id| id == source))
            .map(|f| f.id.clone())
            .collect::<Vec<_>>()
    });
    for folder in folders {
        cancel_refresh(&folder);
    }
}

/// Refreshes a folder (refreshFolder): the sources are asked, and the answers land in the state. One already
/// refreshing is left to finish.
pub fn refresh_folder(folder_id: &str, cx: &mut App) {
    let id = folder_id.to_owned();
    let begun = with(|m| {
        if !m.state.folders.contains_key(&id) || !m.running.insert(id.clone()) {
            return None;
        }
        let before = Before::begin(&mut m.state, &id);
        let (abort, registration) = AbortHandle::new_pair();
        m.refreshes.insert(id.clone(), abort);
        Some((before, m.state.folders[&id].clone(), registration))
    })
    .flatten();
    let Some((before, folder, registration)) = begun else {
        return;
    };
    cx.refresh_windows();
    cx.spawn(async move |cx| {
        let _ = Abortable::new(
            async {
                let (endpoints, accounts, config) = with(|m| {
                    (
                        m.endpoints.clone(),
                        m.state.accounts.clone(),
                        m.state.config.clone(),
                    )
                })
                .unwrap_or_default();
                let generations = with(|m| {
                    m.account_gens
                        .iter()
                        .map(|(source, epoch)| (source.clone(), epoch.load(Ordering::SeqCst)))
                        .collect::<HashMap<_, _>>()
                })
                .unwrap_or_default();
                let asks = folder.sources.iter().map(|source| {
                    let (endpoints, accounts, config, folder) =
                        (&endpoints, &accounts, &config, &folder);
                    let generation = generations.get(source).copied().unwrap_or(0);
                    let mut cx = cx.clone();
                    async move {
                        if with(|m| m.account_gen(source)) != Some(generation)
                            || !read(|s| {
                                s.folders
                                    .get(&folder.id)
                                    .is_some_and(|f| f.sources.contains(source))
                            })
                        {
                            return (
                                source.clone(),
                                Err(LiveError::other("The folder was removed")),
                            );
                        }
                        if source.starts_with("plugin:") {
                            return (source.clone(), plugin_items(source, &mut cx).await);
                        }
                        let http = http::EngineHttp::folder(&folder.id, source);
                        let secret = source_secret(source, &http, &cx).await;
                        if with(|m| m.account_gen(source)) != Some(generation) {
                            return (
                                source.clone(),
                                Err(LiveError::other("The account was disconnected")),
                            );
                        }
                        let env = SourceEnv {
                            http: &http,
                            endpoints,
                            secret,
                            accounts,
                            config,
                        };
                        let items = sources::fetch(source, folder, &env).await;
                        // Disconnected meanwhile: its requests were cancelled.
                        let gone = with(|m| m.account_gen(source)) != Some(generation);
                        let items = if gone {
                            Err(LiveError::new(
                                LiveErrorKind::NotConfigured,
                                "Not signed in",
                            ))
                        } else {
                            items
                        };
                        (source.clone(), items)
                    }
                });
                let results: Vec<_> = futures::stream::iter(asks)
                    .buffered(SOURCE_CONCURRENCY)
                    .collect()
                    .await;
                let fetched = refresh::collect(&before, results);
                let missing = refresh::missing(&before, &fetched);
                let mut gone = BTreeMap::new();
                for (source, items) in missing {
                    if !read(|s| s.folders.contains_key(&id)) {
                        return;
                    }
                    let http = http::EngineHttp::folder(&id, &source);
                    let secret = source_secret(&source, &http, cx).await;
                    let env = SourceEnv {
                        http: &http,
                        endpoints: &endpoints,
                        secret,
                        accounts: &accounts,
                        config: &config,
                    };
                    if let Ok(resolved) = sources::resolve_gone(&source, &items, &env).await {
                        gone.extend(resolved);
                    }
                }
                let leaving = cx
                    .update(|cx| {
                        let settled = with(|m| {
                            m.running.remove(&id);
                            m.refreshes.remove(&id);
                            let last = m.fetched_sources.get(&id).cloned();
                            let settled = refresh::settle(
                                &mut m.state,
                                &id,
                                &before,
                                fetched,
                                &gone,
                                last.as_ref(),
                                now(),
                            )?;
                            if let Some(answered) = settled.answered.clone() {
                                m.fetched_sources.insert(id.clone(), answered);
                            }
                            m.dirtied();
                            Some(m.state.completion_tickets(&id, &settled.leaving))
                        })
                        .flatten();
                        cx.refresh_windows();
                        settled
                    })
                    .unwrap_or_default();
                // The items that left show it for a moment, then they're gone.
                if !leaving.is_empty() {
                    cx.background_executor()
                        .timer(Duration::from_millis(refresh::COMPLETION_MS))
                        .await;
                    cx.update(|cx| {
                        change(cx, |s| s.finish_completing_tickets(&id, &leaving));
                    });
                }
            },
            registration,
        )
        .await;
    })
    .detach();
}

/// Refreshes the folders that have a source (refreshSource): a plugin said it has news.
pub fn refresh_source(source: &str, cx: &mut App) {
    let folders: Vec<String> = read(|s| {
        s.folder_order
            .iter()
            .filter(|id| {
                s.folders
                    .get(*id)
                    .is_some_and(|f| f.sources.iter().any(|x| x == source))
            })
            .cloned()
            .collect()
    });
    for id in folders {
        refresh_folder(&id, cx);
    }
}

// MARK: Folder actions

/// A new folder of a kind in the window's space, with the connected sources (newLiveFolder); it refreshes at once.
pub fn new_folder(
    shell: &Entity<Shell>,
    window_id: &str,
    kind: FolderKind,
    cx: &mut App,
) -> Option<String> {
    let space = {
        let b = &shell.read(cx).store;
        let w = b.windows.get(window_id).filter(|w| !w.incognito)?;
        w.space_id.clone()
    };
    let id = with(|m| m.new_id("lf"))?;
    let id = change(cx, |s| {
        let sources = s.new_folder_sources(kind);
        s.create_folder(id, &space, kind, sources, now())
    })?;
    refresh_folder(&id, cx);
    Some(id)
}

/// Deletes a folder and the tabs opened from it (deleteLiveFolder).
pub fn delete_folder(shell: &Entity<Shell>, folder_id: &str, cx: &mut App) {
    let id = folder_id.to_owned();
    update_store(shell, cx, |b| {
        let tabs: Vec<String> = b
            .tabs
            .values()
            .filter(|t| t.live_item.as_ref().is_some_and(|l| l.folder_id == id))
            .map(|t| t.id.clone())
            .collect();
        if !tabs.is_empty() {
            b.close_tabs(&tabs);
        }
    });
    change(cx, |s| s.remove_folder(folder_id));
    cancel_refresh(folder_id);
}

pub fn update_folder(folder_id: &str, patch: FolderPatch, cx: &mut App) {
    let request_changed = read(|s| {
        s.folders
            .get(folder_id)
            .is_some_and(|f| patch.changes_request(f))
    });
    if request_changed {
        cancel_refresh(folder_id);
    }
    change(cx, |s| s.update_folder(folder_id, patch));
    if request_changed {
        refresh_folder(folder_id, cx);
    }
}

/// The window's tab for an item of a folder, if it has one.
pub fn item_tab(b: &Browser, window_id: &str, folder_id: &str, item_id: &str) -> Option<String> {
    b.view_tab_ids(window_id, None).into_iter().find(|id| {
        b.tabs
            .get(id)
            .and_then(|t| t.live_item.as_ref())
            .is_some_and(|l| l.folder_id == folder_id && l.item_id == item_id)
    })
}

/// Opens an item (openLiveItem): read now, its tab shown when the window has one, else a new tab in the folder.
pub fn open_item(
    shell: &Entity<Shell>,
    window_id: &str,
    folder_id: &str,
    item: &LiveItem,
    background: bool,
    cx: &mut App,
) {
    change(cx, |s| {
        s.mark_read(folder_id, Some(std::slice::from_ref(&item.id)))
    });
    let (w, f, i, url) = (
        window_id.to_owned(),
        folder_id.to_owned(),
        item.id.clone(),
        item.url.clone(),
    );
    update_store(shell, cx, |b| {
        if let Some(existing) = item_tab(b, &w, &f, &i) {
            if !background {
                b.activate(&existing, Some(&w));
            }
            return;
        }
        let Some(tab) = b.new_tab(
            &w,
            bay_state::store::NewTab {
                url: Some(url),
                background,
                ..Default::default()
            },
        ) else {
            return;
        };
        if let Some(t) = b.tabs.get_mut(&tab) {
            t.live_item = Some(bay_state::model::LiveItem {
                folder_id: f,
                item_id: i,
                extra: Default::default(),
            });
        }
    });
}

/// Opens a page in a new tab of the window (a failing check, a conflict's page).
pub fn open_url(shell: &Entity<Shell>, window_id: &str, url: &str, cx: &mut App) {
    let (w, url) = (window_id.to_owned(), url.to_owned());
    update_store(shell, cx, |b| {
        let _ = b.new_tab(
            &w,
            bay_state::store::NewTab {
                url: Some(url),
                ..Default::default()
            },
        );
    });
}

// MARK: The sidebar

/// The block a folder has in the window's sidebar, with its folds in flight.
pub fn block_of(
    b: &Browser,
    window_id: &str,
    space_id: Option<&str>,
    folder_id: &str,
) -> BlockLayout {
    motion::layout(
        window_id,
        folder_id,
        raw_block_of(b, window_id, space_id, folder_id),
    )
}

/// The folder's settled geometry, for keyboard order and motion targets.
pub(super) fn raw_block_of(
    b: &Browser,
    window_id: &str,
    space_id: Option<&str>,
    folder_id: &str,
) -> BlockLayout {
    let Some(w) = b.windows.get(window_id) else {
        return BlockLayout::default();
    };
    let space = space_id.unwrap_or(&w.space_id);
    let view = b.view_tab_ids(window_id, Some(space));
    let active = b.active_tab_id(window_id, Some(space));
    MODEL.with_borrow(|m| {
        let Some(m) = m else {
            return BlockLayout::default();
        };
        let items: HashSet<&str> = m
            .state
            .items_of(folder_id)
            .iter()
            .map(|i| i.id.as_str())
            .collect();
        let strays: Vec<String> = view
            .iter()
            .filter(|id| {
                b.tabs
                    .get(*id)
                    .and_then(|t| t.live_item.as_ref())
                    .is_some_and(|l| {
                        l.folder_id == folder_id && !items.contains(l.item_id.as_str())
                    })
            })
            .cloned()
            .collect();
        let active_live = active
            .as_ref()
            .and_then(|id| b.tabs.get(id))
            .and_then(|t| t.live_item.as_ref())
            .filter(|l| l.folder_id == folder_id);
        let active_stray = active
            .as_deref()
            .filter(|id| strays.iter().any(|s| s == id));
        block_layout(
            &m.state,
            folder_id,
            &BlockView {
                strays: &strays,
                active_item: active_live.map(|l| l.item_id.as_str()),
                active_stray,
                completed_open: m.completed_open.contains(folder_id),
                now: now(),
            },
        )
    })
}

/// The live folders a window's sidebar shows for a space, with each block's height (LiveFolders): none in a private
/// window.
pub fn sidebar_blocks(b: &Browser, window_id: &str, space_id: Option<&str>) -> Vec<(String, f64)> {
    let Some(w) = b.windows.get(window_id).filter(|w| !w.incognito) else {
        return Vec::new();
    };
    let space = space_id.unwrap_or(&w.space_id).to_owned();
    let ids: Vec<String> = read(|s| {
        s.space_folders(&space)
            .iter()
            .map(|f| f.id.clone())
            .collect()
    });
    ids.into_iter()
        .map(|id| {
            let height = block_of(b, window_id, Some(&space), &id).height;
            (id, height)
        })
        .collect()
}

/// The name a folder's rename starts from.
pub fn folder_name(folder_id: &str) -> Option<String> {
    read(|s| s.folders.get(folder_id).map(|f| f.name.clone()))
}

/// A folder renamed in place; an empty name changes nothing.
pub fn rename_folder(
    shell: &Entity<Shell>,
    window: &str,
    folder_id: &str,
    name: &str,
    cx: &mut App,
) {
    let name = name.trim();
    let before = folder_name(folder_id);
    if !name.is_empty() && before.as_deref().is_some_and(|old| old != name) {
        update_store(shell, cx, |b| {
            b.push_sidebar_undo(
                window,
                "liveFolderName",
                json!({"id":folder_id,"name":before}),
            )
        });
        update_folder(
            folder_id,
            FolderPatch {
                name: Some(name.to_owned()),
                ..Default::default()
            },
            cx,
        );
    }
}

/// Reverses a live folder's edit from the window's shared Undo stack.
pub fn undo(kind: &str, data: &Value, cx: &mut App) {
    if kind == "liveFolderName"
        && let (Some(id), Some(name)) = (
            data.get("id").and_then(Value::as_str),
            data.get("name").and_then(Value::as_str),
        )
    {
        update_folder(
            id,
            FolderPatch {
                name: Some(name.to_owned()),
                ..Default::default()
            },
            cx,
        );
    }
}

// MARK: The dev harness

/// The harness's reads (`{"app": "live", "get": "state"}`): the state as saved, with its run-only parts.
pub fn dev_read(command: &Value) -> Value {
    if command.get("get").and_then(Value::as_str) == Some("avatars") {
        return avatars::describe();
    }
    if command.get("get").and_then(Value::as_str) != Some("state") {
        return Value::Null;
    }
    MODEL.with_borrow(|m| {
        let Some(m) = m else {
            return Value::Null;
        };
        let mut saved = serde_json::to_value(&m.state).unwrap_or_default();
        saved["status"] = serde_json::to_value(&m.state.status).unwrap_or_default();
        saved["completing"] = serde_json::to_value(&m.state.completing).unwrap_or_default();
        saved["showAll"] = serde_json::to_value(&m.state.show_all).unwrap_or_default();
        saved["running"] = json!(m.running.iter().collect::<Vec<_>>());
        saved["requests"] = json!(http::running());
        saved["flow"] = m
            .flow
            .as_ref()
            .map_or(Value::Null, accounts::Flow::describe);
        saved["mock"] = json!(m.endpoints.mock);
        saved
    })
}

/// The harness's actions (`{"app": "live", "run": …}`): create, refresh, open, menu choices, connect and disconnect
/// (against the mock in tests), the connect sheet, the completed footer.
pub fn dev(command: Value, shell: &Entity<Shell>, cx: &mut App) {
    let s = |k: &str| {
        command
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let window = shell
        .read(cx)
        .store
        .resolve_window_id(command.get("window").and_then(Value::as_str));
    match s("run").as_str() {
        "loadAvatar" => {
            avatars::image(&s("uri"), cx);
        }
        "create" => {
            let kind = if s("kind") == "documents" {
                FolderKind::Documents
            } else {
                FolderKind::PullRequests
            };
            if let Some(w) = window {
                new_folder(shell, &w, kind, cx);
            }
        }
        "refresh" => refresh_folder(&s("folder"), cx),
        "rename" => {
            if let Some(w) = window {
                rename_folder(shell, &w, &s("folder"), &s("name"), cx);
            }
        }
        "icon" => {
            if let Some(w) = window {
                icons::open(shell, &w, &s("folder"), cx);
            }
        }
        "chooseIcon" => {
            if let Some(w) = window {
                icons::choose(shell, &w, &s("icon"), cx);
            }
        }
        "open" => {
            if let (Some(w), Some(item)) = (
                window,
                read(|st| st.find_item(&s("folder"), &s("item")).cloned()),
            ) {
                let background = command.get("background").and_then(Value::as_bool) == Some(true);
                open_item(shell, &w, &s("folder"), &item, background, cx);
            }
        }
        "folderMenu" => {
            if let Some(w) = window {
                menus::run_folder_choice(shell, &w, &s("folder"), &s("choice"), cx);
            }
        }
        "itemMenu" => {
            if let Some(w) = window
                && let Some(item) = read(|st| st.find_item(&s("folder"), &s("item")).cloned())
            {
                menus::run_item_choice(shell, &w, &s("folder"), &item, &s("choice"), cx);
            }
        }
        "connect" => {
            let fields: Vec<String> = command
                .get("fields")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            accounts::connect(&s("source"), fields, cx, |result, _| {
                if let Err(error) = result {
                    eprintln!("bay-dev live connect: {error}");
                }
            });
        }
        "disconnect" => accounts::disconnect(&s("source"), cx),
        "completedOpen" => {
            let open = command.get("open").and_then(Value::as_bool) == Some(true);
            with(|m| {
                if open {
                    m.completed_open.insert(s("folder"));
                } else {
                    m.completed_open.remove(&s("folder"));
                }
            });
            cx.refresh_windows();
        }
        "sheet" => crate::settings_host::open_live_connect(shell, &s("source"), cx),
        "flush" => flush(),
        other => eprintln!("bay-dev live: no action called {other}"),
    }
}
