//! The bay command's side of the app (components/cli automationService.ts, driverControl.ts, agentApprovals.ts and
//! userScripts.ts; CliModule.swift, CliInstaller.swift, UserScripts*.swift): the terminal control follows its setting
//! and is told the tab in use, an agent that asks is asked about in the window in use, Install runs the bundled
//! installer, and the Scripts folder's userscripts go into every space's profile. The decisions are bay-runtime's
//! (cli); Settings › Extensions & Apps draws them (settings_host/coding_agents.rs).

#[cfg(feature = "harness")]
mod dev;
mod dispatch;
mod driven;
mod events;
mod marks;
mod pill;
mod plugins;
mod scripts;
mod socket;

pub use driven::{moving as driving_moves, page_marks, ring as driven_ring};
pub use pill::layer as control_pill_layer;

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use bay_engine::api::calls::{CliAgentRevoke, CliAgents, CliAgentsList, Done};
use bay_engine::api::{Event, Refused, Service};
use bay_runtime::cli::INSTALL_DOC;
use bay_runtime::cli::agents::{self, Asked};
use bay_runtime::cli::control::{Control, describe_control, shown_cli_tab};
use bay_runtime::cli::install::{InstallResult, InstallState, Installer, bundle_resources};
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{App, BorrowAppContext, Entity, Global};
use serde_json::{Value, json};

use crate::app::{Shell, update_store};

#[cfg(feature = "harness")]
pub use dev::{describe, dev};

/// The setting, the tab in use and the spaces are looked at as the shell changes, a burst at a time, and this often
/// besides (a push that failed goes again).
const TICK: Duration = Duration::from_secs(2);
const SETTLE: Duration = Duration::from_millis(100);
const SETTING: &str = "cliControl";

/// Whether the bay command may drive the browser.
fn control_on(shell: &Entity<Shell>, cx: &App) -> bool {
    shell.read(cx).store.settings.flag(SETTING) == Some(true)
}

/// Turns the bay command's control off.
fn turn_control_off(shell: &Entity<Shell>, cx: &mut App) {
    update_store(shell, cx, |b| {
        b.update_settings([(SETTING.to_owned(), json!(false))])
    });
}

/// What comes back to the app's queue: the engine's reports and answers, the installer's lines.
enum Msg {
    Event(String, Value),
    Control {
        request: u64,
        answer: Value,
    },
    Active(Result<Value, Refused>),
    Agents(Result<CliAgents, Refused>),
    /// An answer about an agent went through, or didn't (it's asked about again).
    Answered {
        agent: String,
        answer: Result<Done, Refused>,
    },
    Line(String),
    Installed(InstallResult),
    ScriptsChanged,
}

/// The spaces sheet over Settings (CodingAgents SpacesSheet): an agent waiting, or one being given other spaces.
#[derive(Clone, Debug, PartialEq)]
pub struct SpacesSheet {
    pub agent: String,
    pub name: String,
    pub every: bool,
    pub ticked: Vec<String>,
}

struct CliState {
    shell: Entity<Shell>,
    sender: UnboundedSender<Msg>,
    control: Control,
    agents: CliAgents,
    asked: Asked,
    install: InstallState,
    installer: Installer,
    sheet: Option<SpacesSheet>,
    scripts: scripts::Runner,
    socket: socket::SocketRuntime,
}

impl Global for CliState {}

fn with<R>(cx: &mut App, f: impl FnOnce(&mut CliState) -> R) -> Option<R> {
    cx.has_global::<CliState>()
        .then(|| cx.update_global::<CliState, R>(|s, _| f(s)))
}

fn state(cx: &App) -> Option<&CliState> {
    cx.try_global::<CliState>()
}

/// The installer as this build runs it. A test instance or a development build is isolated: it installs only into the
/// BAY_CLI_HOME and BAY_CLI_BIN_DIR it's given, never the real command.
fn installer(data: Option<PathBuf>) -> Installer {
    Installer {
        resources: std::env::current_exe()
            .ok()
            .and_then(|exe| bundle_resources(&exe))
            .unwrap_or_default(),
        version: crate::platform::about::version().unwrap_or_default(),
        data: data.unwrap_or_default(),
        isolated: bay_runtime::cli::install::is_isolated(
            !crate::app::DATA_DIR_CHOSEN.load(std::sync::atomic::Ordering::Relaxed),
            std::env::var("BAY_BACKGROUND").is_ok_and(|v| v == "1"),
            !cfg!(debug_assertions),
        ),
        environment: std::env::vars().collect::<HashMap<_, _>>(),
    }
}

pub fn start(shell: &Entity<Shell>, cx: &mut App) {
    let (sender, mut inbound) = unbounded::<Msg>();
    let data = crate::app::data_dir().map(|dir| dir.root().to_path_buf());
    let installer = installer(data.clone());
    let saved = data.as_ref().and_then(|dir| {
        bay_state::DataDir::new(dir)
            .read(INSTALL_DOC)
            .ok()
            .flatten()
    });
    let install = InstallState::restore(installer.installed_version(), saved.as_deref());
    let scripts = scripts::Runner::new(data.as_deref());
    let socket = socket::SocketRuntime::new(data);
    cx.set_global(CliState {
        shell: shell.clone(),
        sender,
        control: Control::default(),
        agents: CliAgents::default(),
        asked: Asked::default(),
        install,
        installer,
        sheet: None,
        scripts,
        socket,
    });
    cx.spawn(async move |cx| {
        while let Some(msg) = inbound.next().await {
            cx.update(|cx| handle(msg, cx));
        }
    })
    .detach();
    events::emit("app.launched", json!({}), cx);
    let (kick, mut kicked) = unbounded::<()>();
    cx.observe(shell, move |shell, cx| {
        // A quick off/on must still invalidate grants and close the old CDP server.
        #[cfg(target_os = "macos")]
        if !control_on(&shell, cx) && state(cx).is_some_and(|s| s.socket.running()) {
            tick(cx);
        }
        events::on_store_changed(&shell, cx);
        if state(cx).is_some_and(|s| {
            s.control.needs_shell_updates(control_on(&shell, cx))
                || !s.agents.requests.is_empty()
                || s.asked.waiting()
        }) {
            let _ = kick.unbounded_send(());
        }
    })
    .detach();
    let cli_shell = shell.clone();
    cx.spawn(async move |cx| {
        // Initial tick once at startup; afterwards sleep with zero wakeups while CLI control is off.
        cx.background_executor().timer(SETTLE).await;
        cx.update(tick);
        loop {
            let active = cx.update(|cx| control_on(&cli_shell, cx));
            if active {
                let timer = cx.background_executor().timer(TICK);
                futures::future::select(timer, kicked.next()).await;
            } else if kicked.next().await.is_none() {
                break;
            }
            cx.background_executor().timer(SETTLE).await;
            while kicked.try_recv().is_ok() {}
            cx.update(tick);
        }
    })
    .detach();
    read_agents(cx);
}

/// An engine event the bay command's side hears ("cliControl", "cliAgents"): true when it was one.
pub fn engine_event(event: &Event, cx: &App) -> bool {
    if event.topic != "cliControl" && event.topic != "cliAgents" {
        return false;
    }
    if let Some(s) = state(cx) {
        let _ = s
            .sender
            .unbounded_send(Msg::Event(event.topic.clone(), event.payload.clone()));
    }
    true
}

/// Emits an out-of-band lifecycle event (`tab.crashed`, `media.started`, `app.*`, `system.*`, `user.*`)
/// to any native control socket event subscribers.
pub fn emit_control_event(event: &str, payload: Value, cx: &mut App) {
    events::emit(event, payload, cx);
}

/// An engine service call; `reply` gets its answer on the app's queue.
fn call<S: Service>(
    cx: &App,
    service: S,
    reply: impl FnOnce(Result<S::Answer, Refused>) -> Msg + 'static,
) {
    let Some(s) = state(cx) else { return };
    let sender = s.sender.clone();
    s.shell.read(cx).engine.ask("", service, move |answer| {
        let _ = sender.unbounded_send(reply(answer));
    });
}

fn read_agents(cx: &App) {
    call(cx, CliAgentsList {}, Msg::Agents);
}

/// The setting followed, the tab in use told, and the scripts applied again when the spaces or the setting changed.
fn tick(cx: &mut App) {
    let Some(shell) = state(cx).map(|s| s.shell.clone()) else {
        return;
    };
    let on = control_on(&shell, cx);
    socket::sync(on, cx);
    follow_engine(on, cx);
    let active = {
        let shell = shell.read(cx);
        shown_cli_tab(&shell.store, &|id| shell.page_facts(id))
    };
    if let Some(args) = with(cx, |s| s.control.push_active(active)).flatten() {
        call(cx, args, Msg::Active);
    }
    ask_waiting(cx);
    // A same-account write to Scripts/ must not trigger an install or reload
    // on macOS. An authenticated scripts.apply explicitly requests each pass.
    let targets = (on && !cfg!(target_os = "macos"))
        .then(|| bay_runtime::cli::scripts::targets(&shell.read(cx).store));
    if with(cx, |s| s.scripts.wanted(targets, &s.sender)).unwrap_or(false) {
        scripts::schedule(cx);
    }
}

fn handle(msg: Msg, cx: &mut App) {
    let Some(shell) = state(cx).map(|s| s.shell.clone()) else {
        return;
    };
    let on = control_on(&shell, cx);
    match msg {
        Msg::Event(topic, payload) if topic == "cliAgents" => {
            if let Ok(agents) = serde_json::from_value(payload) {
                agents_changed(agents, cx);
            }
        }
        Msg::Event(_, payload) => {
            if let Some(key) = payload["plugin"].as_str() {
                return plugins::claim(key, cx);
            }
            if let Some(report) = payload.get("driving") {
                return socket::note_driving(report, cx);
            }
            if with(cx, |s| s.control.reported(&payload, on)) == Some(true) {
                turn_control_off(&shell, cx);
            }
            let connections = state(cx)
                .and_then(|s| s.control.server.as_ref())
                .map_or(0, |srv| srv.connections);
            socket::note_devtools_connections(connections, cx);
            // A new server forgets the tab: it's told again at once.
            tick(cx);
        }
        Msg::Control { request, answer } => {
            if with(cx, |s| s.control.answered(request, &answer, on)) == Some(true) {
                turn_control_off(&shell, cx);
            }
            let connections = state(cx)
                .and_then(|s| s.control.server.as_ref())
                .map_or(0, |srv| srv.connections);
            socket::note_devtools_connections(connections, cx);
            tick(cx);
        }
        Msg::Active(answer) => {
            if !answer.is_ok_and(|status| status.get("state").is_some()) {
                with(cx, |s| s.control.push_failed());
            }
        }
        Msg::Agents(answer) => {
            if let Ok(agents) = answer {
                agents_changed(agents, cx);
            }
        }
        Msg::Answered { agent, answer } => {
            let refused = match answer {
                Ok(done) => (!done.ok).then(|| "refused".to_owned()),
                Err(refused) => Some(refused.message),
            };
            if let Some(why) = refused {
                eprintln!("bay: the answer about {agent} didn't go through: {why}");
                with(cx, |s| s.asked.failed(&agent));
            }
            read_agents(cx);
        }
        Msg::Line(line) => {
            with(cx, |s| s.install.line(&line));
        }
        Msg::Installed(result) => {
            let doc = with(cx, |s| s.install.finish(result));
            if let (Some(doc), Some(dir)) = (doc, crate::app::data_dir())
                && let Err(error) = dir.write(INSTALL_DOC, &doc)
            {
                eprintln!("bay: {INSTALL_DOC} couldn't be saved: {error}");
            }
        }
        Msg::ScriptsChanged => scripts::schedule(cx),
    }
    cx.refresh_windows();
}

/// The engine's agents: kept for Settings, and the ones newly waiting asked about in the window in use.
fn agents_changed(agents: CliAgents, cx: &mut App) {
    with(cx, |s| {
        // A sheet about an agent that's gone closes.
        if let Some(sheet) = &s.sheet
            && !agents.agents.iter().any(|a| a.id == sheet.agent)
            && !agents.requests.iter().any(|r| r.agent == sheet.agent)
        {
            s.sheet = None;
        }
        s.agents = agents;
    });
    ask_waiting(cx);
}

/// The agents waiting and not asked about yet, asked about in the window in use; with no window open they're asked
/// once one is.
fn ask_waiting(cx: &mut App) {
    let Some((shell, mut asked, agents)) = with(cx, |s| {
        (!s.agents.requests.is_empty() || s.asked.waiting()).then(|| {
            (
                s.shell.clone(),
                std::mem::take(&mut s.asked),
                s.agents.clone(),
            )
        })
    })
    .flatten() else {
        return;
    };
    let questions = asked.questions(&shell.read(cx).store, &agents);
    with(cx, |s| s.asked = asked);
    for question in questions {
        let (agent, space) = (question.agent, question.space_id);
        crate::prompts::confirm(question.options, cx, move |confirmed, _, cx| {
            if confirmed {
                answer_agent(&agent, Some(vec![space]), cx);
            } else {
                refuse_agent(&agent, cx);
            }
        });
    }
}

/// Lets `agent` use these spaces (None: every one, with spaces made later).
pub fn answer_agent(agent: &str, space_ids: Option<Vec<String>>, cx: &mut App) {
    let Some(shell) = state(cx).map(|s| s.shell.clone()) else {
        return;
    };
    let allow = agents::allow(&shell.read(cx).store, agent, space_ids.as_deref());
    call_about(cx, allow, agent);
}

/// Don't Allow: the agent waiting is refused.
pub fn refuse_agent(agent: &str, cx: &mut App) {
    call_about(cx, agents::refuse(agent), agent);
}

/// Remove: the agent's access is taken back, and its connections end.
pub fn remove_agent(agent: &str, cx: &mut App) {
    let revoke = CliAgentRevoke {
        agent: agent.to_owned(),
    };
    call_about(cx, revoke, agent);
}

/// A call about one agent: its answer comes back as [`Msg::Answered`].
fn call_about(cx: &App, service: impl Service<Answer = Done>, agent: &str) {
    let agent = agent.to_owned();
    call(cx, service, move |answer| Msg::Answered { agent, answer });
}

/// The engine's agents as last heard.
pub fn agents(cx: &App) -> CliAgents {
    state(cx).map(|s| s.agents.clone()).unwrap_or_default()
}

/// The control's row (describeCliControl).
pub fn control_description(cx: &App) -> String {
    describe_control(state(cx).and_then(|s| s.control.server.as_ref()))
}

/// The installer's row: its description and button, and whether it runs.
pub fn install_row(cx: &App) -> (String, &'static str, bool) {
    state(cx).map_or_else(
        || (InstallState::default().describe(), "Install", false),
        |s| {
            (
                s.install.describe(),
                s.install.button(),
                s.install.installing,
            )
        },
    )
}

/// Install (installCliInBackground): the bundled installer on a thread of its own; a second press while it runs
/// does nothing.
pub fn install(cx: &mut App) {
    let Some((installer, sender)) = with(cx, |s| {
        s.install
            .start()
            .then(|| (s.installer.clone(), s.sender.clone()))
    })
    .flatten() else {
        return;
    };
    std::thread::spawn(move || {
        let lines = sender.clone();
        let result = installer.run(|line| {
            let _ = lines.unbounded_send(Msg::Line(line.to_owned()));
        });
        let _ = sender.unbounded_send(Msg::Installed(result));
    });
    cx.refresh_windows();
}

/// The spaces sheet open over Settings, if any.
pub fn sheet(cx: &App) -> Option<SpacesSheet> {
    state(cx).and_then(|s| s.sheet.clone())
}

/// Spaces… for an agent with access (ticked as it reaches now), or Allow… for one waiting (nothing ticked).
pub fn open_sheet(agent: &str, cx: &mut App) {
    let Some(s) = state(cx) else { return };
    let b = &s.shell.read(cx).store;
    let sheet = match s.agents.agents.iter().find(|a| a.id == agent) {
        Some(a) => {
            let ids: Vec<String> = agents::spaces(b).into_iter().map(|(id, _)| id).collect();
            let chosen = agents::agent_spaces(b, a, &ids);
            Some(SpacesSheet {
                agent: a.id.clone(),
                name: a.name.clone(),
                every: chosen.is_none(),
                ticked: chosen.unwrap_or_default(),
            })
        }
        None => s
            .agents
            .requests
            .iter()
            .find(|r| r.agent == agent)
            .map(|r| SpacesSheet {
                agent: r.agent.clone(),
                name: r.name.clone(),
                every: false,
                ticked: Vec::new(),
            }),
    };
    set_sheet(sheet, cx);
}

/// The sheet's Allow: every space, or the ones ticked.
pub fn save_sheet(cx: &mut App) {
    let Some(sheet) = sheet(cx) else { return };
    if !sheet.every && sheet.ticked.is_empty() {
        return;
    }
    set_sheet(None, cx);
    answer_agent(&sheet.agent, (!sheet.every).then_some(sheet.ticked), cx);
}

/// A change to the sheet's choices.
pub fn edit_sheet(cx: &mut App, change: impl FnOnce(&mut SpacesSheet)) {
    with(cx, |s| s.sheet.as_mut().map(change));
    cx.refresh_windows();
}

pub fn set_sheet(sheet: Option<SpacesSheet>, cx: &mut App) {
    with(cx, |s| s.sheet = sheet);
    cx.refresh_windows();
}

#[cfg(target_os = "macos")]
pub(crate) fn approvals(cx: &App) -> Option<&bay_runtime::control::approval::Approvals> {
    state(cx)
        .filter(|s| s.socket.running())
        .map(|s| &s.socket.approvals)
}

#[cfg(target_os = "macos")]
pub(crate) fn decide_access(
    key: bay_runtime::control::approval::Key,
    access: Option<bay_runtime::control::approval::Access>,
    cx: &mut App,
) {
    if state(cx).is_some_and(|s| control_on(&s.shell, cx)) {
        with(cx, |s| {
            s.socket
                .approvals
                .decide(key, access, std::time::Instant::now())
        });
    }
    cx.refresh_windows();
}

fn follow_engine(on: bool, cx: &mut App) {
    if let Some(ask) = with(cx, |s| s.control.follow(on)).flatten() {
        let request = ask.request;
        call(cx, ask.args, move |answer| Msg::Control {
            request,
            answer: answer.unwrap_or_else(|refused| refused.answer),
        });
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn revoke_access(key: bay_runtime::control::approval::Key, cx: &mut App) {
    let Some((access, connections)) = with(cx, |s| s.socket.approvals.revoke(key)).flatten() else {
        return;
    };
    with(cx, |s| {
        if let Some(server) = &s.socket.server {
            for id in connections {
                server.disconnect(id);
            }
        }
    });
    // DevTools issues a shared bearer. Restart it to invalidate every copy
    // and close established WebSockets. Remaining grants can reconnect.
    if access == bay_runtime::control::approval::Access::Control {
        follow_engine(false, cx);
        tick(cx);
    }
    cx.refresh_windows();
}
