//! `bay on EVENT -- COMMAND`: run an ordinary program when something happens in the running Bay.
//!
//! Mirrors apps/cli/src/hooks.ts. The events come from the bay command's own DevTools connection, so they see
//! only web page tabs, never Bay's own views.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use clap::ValueEnum;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::mpsc;

use crate::browser::{Session, TargetInfo, is_page};
use crate::cdp::Cdp;
use crate::output::complain;
use crate::urlmatch::{MatchPattern, matches, parse, split};

pub const ON_DESCRIPTION: &str = "Run a program whenever something happens in the running Bay, until Bay quits or you stop it.

Events:
  tab-opened      a web page tab opens (or a tab comes to a web page from one of Bay's own)
  tab-navigated   a tab goes to another address
  page-loaded     a tab's page finishes loading
  tab-closed      a tab closes

The program gets BAY_EVENT, BAY_TAB_ID, BAY_URL and BAY_TITLE in its environment, and the same as one line of JSON on
stdin. It runs as you, outside Bay, and only watches: it can't stop or change the page. Up to --parallel run at once.

Exit status: 0 stopped (or, with --once, the program's own), 1 bad arguments, 2 Bay can't be reached or quit, 130
interrupted. Needs Settings › Extensions & Apps › Let the bay command control Bay, as bay exec does.";

pub const MAX_WAITING: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum HookEvent {
    TabOpened,
    TabNavigated,
    PageLoaded,
    TabClosed,
}

impl HookEvent {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TabOpened => "tab-opened",
            Self::TabNavigated => "tab-navigated",
            Self::PageLoaded => "page-loaded",
            Self::TabClosed => "tab-closed",
        }
    }
}

impl std::fmt::Display for HookEvent {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Fired {
    pub event: HookEvent,
    pub tab_id: String,
    pub url: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookInput {
    pub env: [(&'static str, String); 4],
    pub stdin: String,
}

pub fn hook_input(fired: &Fired) -> HookInput {
    HookInput {
        env: [
            ("BAY_EVENT", fired.event.as_str().to_owned()),
            ("BAY_TAB_ID", fired.tab_id.clone()),
            ("BAY_URL", fired.url.clone()),
            ("BAY_TITLE", fired.title.clone()),
        ],
        stdin: format!(
            "{}\n",
            serde_json::to_string(fired).unwrap_or_else(|_| "{}".to_owned())
        ),
    }
}

#[derive(Debug, Clone)]
pub struct HookFilter(Option<MatchPattern>);

impl HookFilter {
    pub fn matches_url(&self, url: &str) -> bool {
        match &self.0 {
            None => true,
            Some(spec) => matches(spec, split(url).as_ref()),
        }
    }
}

/// `--match`: a Chrome match pattern (`https://*.example.com/*`), or every page without one.
pub fn hook_filter(pattern: Option<&str>) -> Result<HookFilter, String> {
    match pattern {
        None => Ok(HookFilter(None)),
        Some(pattern) => Ok(HookFilter(Some(parse(pattern)?))),
    }
}

#[derive(Debug, Clone)]
struct KnownTab {
    url: String,
    title: String,
}

/// The browser's DevTools events as hook events. It knows the web page tabs (seeded with the ones open when it
/// starts, which fire nothing) and which attached session is which tab's.
#[derive(Default)]
pub struct HookTracker {
    pages: HashMap<String, KnownTab>,
    sessions: HashMap<String, String>,
}

impl HookTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn seed(&mut self, targets: &[TargetInfo]) {
        for target in targets {
            if is_page(target) {
                self.pages.insert(
                    target.target_id.clone(),
                    KnownTab {
                        url: target.url.clone(),
                        title: target.title.clone(),
                    },
                );
            }
        }
    }

    /// The tabs it knows, to attach to for page loads.
    pub fn tab_ids(&self) -> Vec<String> {
        self.pages.keys().cloned().collect()
    }

    pub fn attached(&mut self, session_id: &str, tab_id: &str) {
        self.sessions
            .insert(session_id.to_owned(), tab_id.to_owned());
    }

    pub fn feed(&mut self, method: &str, params: &Value, session_id: Option<&str>) -> Vec<Fired> {
        match method {
            "Target.targetCreated" | "Target.targetInfoChanged" => {
                let Some(info) = params
                    .get("targetInfo")
                    .and_then(|value| serde_json::from_value::<TargetInfo>(value.clone()).ok())
                else {
                    return Vec::new();
                };

                // A tab that leaves the web (for Bay's own pages) is out of sight, as if closed; it comes back as opened.
                if !is_page(&info) {
                    self.pages.remove(&info.target_id);
                    return Vec::new();
                }

                let previous = self.pages.insert(
                    info.target_id.clone(),
                    KnownTab {
                        url: info.url.clone(),
                        title: info.title.clone(),
                    },
                );
                let fired = Fired {
                    event: HookEvent::TabOpened,
                    tab_id: info.target_id,
                    url: info.url,
                    title: info.title,
                };

                match previous {
                    None => vec![fired],
                    Some(known) if known.url != fired.url => vec![Fired {
                        event: HookEvent::TabNavigated,
                        ..fired
                    }],
                    Some(_) => Vec::new(),
                }
            }
            "Target.targetDestroyed" => {
                let Some(tab_id) = params.get("targetId").and_then(Value::as_str) else {
                    return Vec::new();
                };
                let Some(known) = self.pages.remove(tab_id) else {
                    return Vec::new();
                };

                vec![Fired {
                    event: HookEvent::TabClosed,
                    tab_id: tab_id.to_owned(),
                    url: known.url,
                    title: known.title,
                }]
            }
            "Target.detachedFromTarget" => {
                if let Some(id) = params.get("sessionId").and_then(Value::as_str) {
                    self.sessions.remove(id);
                }

                Vec::new()
            }
            "Page.loadEventFired" => {
                let Some(session_id) = session_id else {
                    return Vec::new();
                };
                let Some(tab_id) = self.sessions.get(session_id) else {
                    return Vec::new();
                };
                let Some(known) = self.pages.get(tab_id) else {
                    return Vec::new();
                };

                vec![Fired {
                    event: HookEvent::PageLoaded,
                    tab_id: tab_id.clone(),
                    url: known.url.clone(),
                    title: known.title.clone(),
                }]
            }
            _ => Vec::new(),
        }
    }
}

type SpawnFuture = Pin<Box<dyn Future<Output = Result<i32, String>> + Send>>;
type SpawnFn = Arc<dyn Fn(Vec<String>, HookInput) -> SpawnFuture + Send + Sync>;
type WarnFn = Arc<dyn Fn(&str) + Send + Sync>;

pub struct HookOptions {
    pub event: HookEvent,
    pub match_filter: HookFilter,
    pub command: Vec<String>,
    pub once: bool,
    pub parallel: usize,
    pub spawn: Option<SpawnFn>,
    pub warn: Option<WarnFn>,
}

/// What the hooks need of a DevTools connection, so tests can supply a fake session.
pub trait HookCdp: Send + Sync + 'static {
    fn get_targets(
        &self,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<TargetInfo>, String>> + Send + '_>>;
    fn call(
        &self,
        method: String,
        params: Value,
        session: Option<String>,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send + '_>>;
    fn subscribe(&self) -> mpsc::UnboundedReceiver<Value>;
    fn closed(&self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>>;
}

struct SessionCdp {
    session: Arc<Session>,
    cdp: Cdp,
    _guard: Mutex<Option<crate::cdp::EventSubscription>>,
}

impl SessionCdp {
    fn new(session: Arc<Session>) -> Self {
        let cdp = session.cdp.clone();

        Self {
            session,
            cdp,
            _guard: Mutex::new(None),
        }
    }
}

impl HookCdp for SessionCdp {
    fn get_targets(
        &self,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<TargetInfo>, String>> + Send + '_>> {
        Box::pin(async move { self.session.get_targets().await.map_err(|error| error.0) })
    }

    fn call(
        &self,
        method: String,
        params: Value,
        session: Option<String>,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send + '_>> {
        Box::pin(async move {
            self.cdp
                .call(&method, &params, session.as_deref(), 15_000)
                .await
                .map_err(|error| error.message())
        })
    }

    fn subscribe(&self) -> mpsc::UnboundedReceiver<Value> {
        let (guard, receiver) = self.cdp.subscribe();
        *self
            ._guard
            .lock()
            .expect("the guard slot is never poisoned") = Some(guard);
        receiver
    }

    fn closed(&self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            self.cdp.closed().await;
        })
    }
}

async fn spawn_hook(command: Vec<String>, input: HookInput) -> Result<i32, String> {
    let Some((program, args)) = command.split_first() else {
        return Err("missing command".to_owned());
    };

    let mut child = Command::new(program)
        .args(args)
        .envs(input.env)
        .stdin(Stdio::piped())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| error.to_string())?;

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input.stdin.as_bytes()).await;
    }

    let status = child.wait().await.map_err(|error| error.to_string())?;

    Ok(status.code().unwrap_or(1))
}

#[derive(Debug, PartialEq, Eq)]
pub enum WatchOutcome {
    /// `--once` finished with the hook's exit status.
    Once(i32),
    /// The DevTools connection closed.
    ConnectionLost,
    /// Interrupted (SIGINT or SIGTERM).
    Interrupted,
}

/// Runs hooks for the session's events until the connection ends or, with `--once`, the first hook does.
pub async fn watch_hooks(
    session: Arc<Session>,
    options: HookOptions,
) -> Result<WatchOutcome, String> {
    watch_hooks_with(Arc::new(SessionCdp::new(session)), options).await
}

pub async fn watch_hooks_with(
    backend: Arc<dyn HookCdp>,
    options: HookOptions,
) -> Result<WatchOutcome, String> {
    let spawn: SpawnFn = options
        .spawn
        .unwrap_or_else(|| Arc::new(|command, input| Box::pin(spawn_hook(command, input))));
    let warn: WarnFn = options.warn.unwrap_or_else(|| {
        Arc::new(|message| {
            complain(&format!("bay on: {message}"));
        })
    });

    let tracker = Arc::new(Mutex::new(HookTracker::new()));
    let mut events = backend.subscribe();

    let targets = backend.get_targets().await?;
    tracker
        .lock()
        .expect("the tracker is never poisoned")
        .seed(&targets);
    backend
        .call(
            "Target.setDiscoverTargets".to_owned(),
            json!({"discover": true}),
            None,
        )
        .await?;

    if options.event == HookEvent::PageLoaded {
        let ids = tracker
            .lock()
            .expect("the tracker is never poisoned")
            .tab_ids();
        let attaches = ids
            .into_iter()
            .map(|tab_id| attach_tab(Arc::clone(&backend), Arc::clone(&tracker), tab_id));

        futures_util::future::join_all(attaches).await;
    }

    let mut waiting: VecDeque<Fired> = VecDeque::new();
    let mut running: usize = 0;
    let (done_tx, mut done_rx) = mpsc::unbounded_channel::<i32>();
    let closed = backend.closed();
    tokio::pin!(closed);
    let ctrl_c = crate::signals::interrupted();
    tokio::pin!(ctrl_c);

    loop {
        while running < options.parallel && !waiting.is_empty() && (!options.once || running == 0) {
            let Some(fired) = waiting.pop_front() else {
                break;
            };

            running += 1;
            let command = options.command.clone();
            let spawn = Arc::clone(&spawn);
            let warn = Arc::clone(&warn);
            let done_tx = done_tx.clone();

            tokio::spawn(async move {
                let program = command.first().cloned().unwrap_or_default();
                let status = match spawn(command, hook_input(&fired)).await {
                    Ok(status) => status,
                    Err(error) => {
                        warn(&format!("couldn't run {program}: {error}"));
                        127
                    }
                };
                let _ = done_tx.send(status);
            });

            if options.once {
                break;
            }
        }

        tokio::select! {
            _ = &mut closed => return Ok(WatchOutcome::ConnectionLost),
            result = &mut ctrl_c => {
                let _ = result;
                return Ok(WatchOutcome::Interrupted);
            }
            Some(status) = done_rx.recv() => {
                running = running.saturating_sub(1);

                if options.once {
                    return Ok(WatchOutcome::Once(status));
                }
            }
            maybe_event = events.recv() => {
                let Some(event) = maybe_event else {
                    return Ok(WatchOutcome::ConnectionLost);
                };
                let Some(method) = event.get("method").and_then(Value::as_str) else {
                    continue;
                };
                let params = event.get("params").filter(|value| value.is_object()).cloned().unwrap_or_else(|| json!({}));
                let session_id = event.get("sessionId").and_then(Value::as_str);

                let fired_list = tracker
                    .lock()
                    .expect("the tracker is never poisoned")
                    .feed(method, &params, session_id);

                for fired in fired_list {
                    if options.event == HookEvent::PageLoaded && fired.event == HookEvent::TabOpened {
                        let backend = Arc::clone(&backend);
                        let tracker = Arc::clone(&tracker);
                        let tab_id = fired.tab_id.clone();

                        tokio::spawn(async move {
                            attach_tab(backend, tracker, tab_id).await;
                        });
                    }

                    if fired.event != options.event || !options.match_filter.matches_url(&fired.url) {
                        continue;
                    }

                    if waiting.len() >= MAX_WAITING {
                        warn(&format!(
                            "{MAX_WAITING} hooks are waiting; skipped {} for {}",
                            fired.event.as_str(),
                            fired.url
                        ));
                        continue;
                    }

                    waiting.push_back(fired);
                }
            }
        }
    }
}

async fn attach_tab(backend: Arc<dyn HookCdp>, tracker: Arc<Mutex<HookTracker>>, tab_id: String) {
    let Ok(reply) = backend
        .call(
            "Target.attachToTarget".to_owned(),
            json!({"targetId": tab_id, "flatten": true}),
            None,
        )
        .await
    else {
        return;
    };
    let Some(session_id) = reply.get("sessionId").and_then(Value::as_str) else {
        return;
    };

    tracker
        .lock()
        .expect("the tracker is never poisoned")
        .attached(session_id, &tab_id);
    let _ = backend
        .call(
            "Page.enable".to_owned(),
            json!({}),
            Some(session_id.to_owned()),
        )
        .await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;
    use tokio::sync::Notify;

    fn info(target_id: &str, url: &str, title: &str, target_type: &str) -> Value {
        json!({"targetInfo": {"targetId": target_id, "type": target_type, "url": url, "title": title}})
    }

    #[test]
    fn tracker_fires_opened_navigated_loaded_and_closed_once_each() {
        let mut tracker = HookTracker::new();
        tracker.seed(&[TargetInfo {
            target_id: "old".to_owned(),
            target_type: "page".to_owned(),
            url: "https://old.example/".to_owned(),
            title: "Old".to_owned(),
            attached: None,
        }]);

        assert_eq!(
            tracker.feed(
                "Target.targetCreated",
                &info("A", "https://a.example/", "A", "page"),
                None
            ),
            vec![Fired {
                event: HookEvent::TabOpened,
                tab_id: "A".to_owned(),
                url: "https://a.example/".to_owned(),
                title: "A".to_owned(),
            }]
        );
        // A title change alone fires nothing.
        assert!(
            tracker
                .feed(
                    "Target.targetInfoChanged",
                    &info("A", "https://a.example/", "A!", "page"),
                    None
                )
                .is_empty()
        );
        assert_eq!(
            tracker.feed(
                "Target.targetInfoChanged",
                &info("A", "https://a.example/next", "Next", "page"),
                None
            )[0]
            .event,
            HookEvent::TabNavigated
        );
        tracker.attached("s1", "A");
        assert_eq!(
            tracker.feed("Page.loadEventFired", &json!({}), Some("s1")),
            vec![Fired {
                event: HookEvent::PageLoaded,
                tab_id: "A".to_owned(),
                url: "https://a.example/next".to_owned(),
                title: "Next".to_owned(),
            }]
        );
        assert_eq!(
            tracker.feed("Target.targetDestroyed", &json!({"targetId": "A"}), None)[0].event,
            HookEvent::TabClosed
        );
        assert!(
            tracker
                .feed("Target.targetDestroyed", &json!({"targetId": "A"}), None)
                .is_empty()
        );
        assert_eq!(
            tracker.feed("Target.targetDestroyed", &json!({"targetId": "old"}), None)[0].url,
            "https://old.example/"
        );
    }

    #[test]
    fn tracker_ignores_bay_views_and_other_targets() {
        let mut tracker = HookTracker::new();

        assert!(
            tracker
                .feed(
                    "Target.targetCreated",
                    &info("W", "https://w.example/", "", "service_worker"),
                    None
                )
                .is_empty()
        );
        assert!(
            tracker
                .feed(
                    "Target.targetCreated",
                    &info("N", "bay://newtab", "", "page"),
                    None
                )
                .is_empty()
        );
        // The new tab page goes to the web: it opens as far as hooks know.
        assert_eq!(
            tracker.feed(
                "Target.targetInfoChanged",
                &info("N", "https://n.example/", "", "page"),
                None
            )[0]
            .event,
            HookEvent::TabOpened
        );
        assert!(
            tracker
                .feed("Page.loadEventFired", &json!({}), Some("unknown"))
                .is_empty()
        );
    }

    #[test]
    fn match_filter_uses_chrome_match_patterns() {
        let only = hook_filter(Some("https://*.example.com/*")).unwrap();

        assert!(only.matches_url("https://docs.example.com/a"));
        assert!(!only.matches_url("https://example.org/"));
        assert!(hook_filter(None).unwrap().matches_url("about:blank"));
        assert!(hook_filter(Some("example.com")).is_err());
    }

    struct FakeBackend {
        sent: Mutex<Vec<(String, Option<String>)>>,
        called: Notify,
        sender: Mutex<Option<mpsc::UnboundedSender<Value>>>,
        closed_flag: std::sync::atomic::AtomicBool,
        closed_notify: Notify,
        seq: AtomicUsize,
    }

    impl FakeBackend {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                sent: Mutex::new(Vec::new()),
                called: Notify::new(),
                sender: Mutex::new(None),
                closed_flag: std::sync::atomic::AtomicBool::new(false),
                closed_notify: Notify::new(),
                seq: AtomicUsize::new(0),
            })
        }

        async fn wait_for_call(&self, method: &str) -> Option<String> {
            loop {
                let notified = self.called.notified();
                if let Some((_, session)) = self
                    .sent
                    .lock()
                    .unwrap()
                    .iter()
                    .find(|(m, _)| m == method)
                    .cloned()
                {
                    return session;
                }
                notified.await;
            }
        }

        fn emit(&self, method: &str, params: Value, session_id: Option<&str>) {
            let mut event = json!({"method": method, "params": params});

            if let Some(session_id) = session_id {
                event["sessionId"] = json!(session_id);
            }

            if let Some(sender) = self.sender.lock().unwrap().as_ref() {
                let _ = sender.send(event);
            }
        }

        fn close(&self) {
            self.closed_flag.store(true, Ordering::SeqCst);
            self.closed_notify.notify_waiters();
        }
    }

    impl HookCdp for FakeBackend {
        fn get_targets(
            &self,
        ) -> Pin<Box<dyn Future<Output = Result<Vec<TargetInfo>, String>> + Send + '_>> {
            Box::pin(async {
                Ok(vec![TargetInfo {
                    target_id: "old".to_owned(),
                    target_type: "page".to_owned(),
                    url: "https://old.example/".to_owned(),
                    title: "Old".to_owned(),
                    attached: None,
                }])
            })
        }

        fn call(
            &self,
            method: String,
            _params: Value,
            session: Option<String>,
        ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send + '_>> {
            let n = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
            self.sent.lock().unwrap().push((method.clone(), session));
            self.called.notify_waiters();

            Box::pin(async move {
                if method == "Target.attachToTarget" {
                    Ok(json!({"sessionId": format!("s-{n}")}))
                } else {
                    Ok(json!({}))
                }
            })
        }

        fn subscribe(&self) -> mpsc::UnboundedReceiver<Value> {
            let (tx, rx) = mpsc::unbounded_channel();
            *self.sender.lock().unwrap() = Some(tx);
            rx
        }

        fn closed(&self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
            Box::pin(async move {
                if self.closed_flag.load(Ordering::SeqCst) {
                    return;
                }

                self.closed_notify.notified().await;
            })
        }
    }

    #[tokio::test]
    async fn watch_hooks_runs_matching_events_until_closed() {
        let backend = FakeBackend::new();
        let (run_tx, mut run_rx) = mpsc::unbounded_channel::<String>();

        let task = tokio::spawn({
            let backend = Arc::clone(&backend);
            async move {
                watch_hooks_with(
                    backend,
                    HookOptions {
                        event: HookEvent::TabOpened,
                        match_filter: hook_filter(Some("https://*.example/*")).unwrap(),
                        command: vec!["hook".to_owned()],
                        once: false,
                        parallel: 2,
                        spawn: Some(Arc::new(move |_cmd, input| {
                            let run_tx = run_tx.clone();
                            Box::pin(async move {
                                let url = input
                                    .env
                                    .iter()
                                    .find(|(k, _)| *k == "BAY_URL")
                                    .map(|(_, v)| v.clone())
                                    .unwrap();
                                let _ = run_tx.send(url);
                                Ok(0)
                            })
                        })),
                        warn: None,
                    },
                )
                .await
            }
        });

        backend.wait_for_call("Target.setDiscoverTargets").await;
        backend.emit(
            "Target.targetCreated",
            info("B", "https://b.other/", "", "page"),
            None,
        );
        backend.emit(
            "Target.targetCreated",
            info("A", "https://a.example/", "", "page"),
            None,
        );
        assert_eq!(run_rx.recv().await.as_deref(), Some("https://a.example/"));
        backend.close();

        assert_eq!(task.await.unwrap().unwrap(), WatchOutcome::ConnectionLost);
        assert!(run_rx.try_recv().is_err());
        let methods: Vec<String> = backend
            .sent
            .lock()
            .unwrap()
            .iter()
            .map(|(m, _)| m.clone())
            .collect();
        assert_eq!(methods, vec!["Target.setDiscoverTargets".to_owned()]);
    }

    #[tokio::test]
    async fn once_does_not_start_another_hook_while_the_first_is_running() {
        let backend = FakeBackend::new();
        let (started, mut starts) = mpsc::unbounded_channel();
        let finish = Arc::new(tokio::sync::Notify::new());
        let task = tokio::spawn({
            let backend = Arc::clone(&backend);
            let finish = Arc::clone(&finish);
            async move {
                watch_hooks_with(
                    backend,
                    HookOptions {
                        event: HookEvent::TabOpened,
                        match_filter: hook_filter(None).unwrap(),
                        command: vec!["fixture-hook".into()],
                        once: true,
                        parallel: 4,
                        spawn: Some(Arc::new(move |_, _| {
                            let started = started.clone();
                            let finish = Arc::clone(&finish);
                            Box::pin(async move {
                                let _ = started.send(());
                                finish.notified().await;
                                Ok(7)
                            })
                        })),
                        warn: None,
                    },
                )
                .await
            }
        });
        backend.wait_for_call("Target.setDiscoverTargets").await;
        backend.emit(
            "Target.targetCreated",
            info("first", "https://first.example/", "", "page"),
            None,
        );
        starts.recv().await.unwrap();
        backend.emit(
            "Target.targetCreated",
            info("second", "https://second.example/", "", "page"),
            None,
        );
        assert!(
            tokio::time::timeout(Duration::from_millis(20), starts.recv())
                .await
                .is_err()
        );
        finish.notify_one();
        assert_eq!(task.await.unwrap().unwrap(), WatchOutcome::Once(7));
    }

    #[tokio::test]
    async fn page_loaded_attaches_and_once_returns_program_status() {
        let backend = FakeBackend::new();

        let task = tokio::spawn({
            let backend = Arc::clone(&backend);
            async move {
                watch_hooks_with(
                    backend,
                    HookOptions {
                        event: HookEvent::PageLoaded,
                        match_filter: hook_filter(None).unwrap(),
                        command: vec!["hook".to_owned()],
                        once: true,
                        parallel: 4,
                        spawn: Some(Arc::new(|_, _| Box::pin(async { Ok(3) }))),
                        warn: None,
                    },
                )
                .await
            }
        });

        let session = backend
            .wait_for_call("Page.enable")
            .await
            .expect("Page.enable should be sent");
        backend.emit("Page.loadEventFired", json!({}), Some(&session));

        assert_eq!(task.await.unwrap().unwrap(), WatchOutcome::Once(3));
    }
}
