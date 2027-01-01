//! The bay command's side against the store and a stand-in engine.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use bay_engine_api::Service;
use bay_engine_api::calls::{CliAgent, CliAgents};
use bay_state::Browser;
use bay_state::store::{CreateWindow, NewTab, TabPatch};
use serde_json::{Value, json};

use super::agents::{self, Asked};
use super::control::{Control, describe_control, shown_cli_tab};
use super::scripts::{Folder, FolderState, Host, Loaded, Next, Outcome, Scripts, Targets, targets};
use crate::{PageEvent, Pages};

fn browser() -> Browser {
    Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms)
}

fn window(b: &mut Browser, url: &str) -> (String, String) {
    let window = b.create_window(CreateWindow {
        url: Some(url.into()),
        ..Default::default()
    });
    b.set_focused_window(&window);
    let tab = b.active_tab_id(&window, None).unwrap();
    (window, tab)
}

fn ready(pages: &mut Pages, b: &mut Browser, tab: &str, chrome_tab: i64) {
    let payload = json!({ "browserId": 4, "tabId": chrome_tab });
    pages.apply(b, tab, PageEvent::parse("ready", &payload).unwrap(), false);
}

/// Runs a future that never waits for anything outside it.
fn run<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(done) => done,
        Poll::Pending => panic!("the stand-in always answers at once"),
    }
}

#[test]
fn the_active_target_is_chromes_tab_id_once_its_chromium_page_exists() {
    let (mut b, mut pages) = (browser(), Pages::default());
    let (window, tab) = window(&mut b, "https://example.com");
    let shown = |b: &Browser, pages: &Pages| shown_cli_tab(b, &|id| pages.facts(id));
    assert_eq!(shown(&b, &pages), None, "its page isn't ready");
    ready(&mut pages, &mut b, &tab, 81);
    assert_eq!(shown(&b, &pages), Some(81));

    b.show_new_tab(&tab, Some(("https://example.com", "Example")));
    assert_eq!(shown(&b, &pages), None, "a New Tab page is over it");
    b.hide_new_tab(&tab);
    assert_eq!(shown(&b, &pages), Some(81));

    let discarded =
        PageEvent::parse("discarded", &json!({ "url": "https://example.com" })).unwrap();
    pages.apply(&mut b, &tab, discarded, false);
    assert_eq!(shown(&b, &pages), None, "asleep");
    ready(&mut pages, &mut b, &tab, 81);

    b.set_webkit_on(true);
    b.tabs.get_mut(&tab).unwrap().engine = Some("webkit".to_owned());
    assert_eq!(shown(&b, &pages), None, "a WebKit page");
    b.set_webkit_on(false);
    assert_eq!(shown(&b, &pages), Some(81), "WebKit is unavailable");
    b.tabs.get_mut(&tab).unwrap().engine = None;

    b.update_tab(
        &tab,
        TabPatch {
            url: Some("bay://settings".to_owned()),
            ..Default::default()
        },
        None,
    );
    assert_eq!(shown(&b, &pages), None, "one of the app's pages");
    b.close_window(&window);
    assert_eq!(shown(&b, &pages), None);
}

#[test]
fn the_active_pane_of_a_split_and_a_peek_over_it_are_the_target() {
    let (mut b, mut pages) = (browser(), Pages::default());
    let (window, first) = window(&mut b, "https://example.com");
    let second = b
        .new_tab(
            &window,
            NewTab {
                url: Some("https://second.example".to_owned()),
                ..Default::default()
            },
        )
        .unwrap();
    ready(&mut pages, &mut b, &first, 81);
    ready(&mut pages, &mut b, &second, 82);
    b.create_split(&[first.clone(), second.clone()], "horizontal");
    b.activate(&second, Some(&window));
    assert_eq!(shown_cli_tab(&b, &|id| pages.facts(id)), Some(82));
    let peek = b
        .open_peek(&second, "https://peek.example", None, None)
        .unwrap();
    ready(&mut pages, &mut b, &peek, 83);
    assert_eq!(shown_cli_tab(&b, &|id| pages.facts(id)), Some(83));
    b.close_peek(&window);
    assert_eq!(shown_cli_tab(&b, &|id| pages.facts(id)), Some(82));
}

#[test]
fn closing_a_tab_clears_its_chrome_identity() {
    let (mut b, mut pages) = (browser(), Pages::default());
    let (_, tab) = window(&mut b, "https://example.com");
    ready(&mut pages, &mut b, &tab, 81);
    b.close_tab(&tab);
    pages.plan(&b, false, &|_| true);
    assert_eq!(pages.facts(&tab).chrome_tab, 0);
    assert_eq!(shown_cli_tab(&b, &|id| pages.facts(id)), None);
}

/// The arguments as the engine gets them.
fn sent(call: impl Service) -> Value {
    call.to("").args
}

#[test]
fn newer_control_requests_win() {
    let mut control = Control::default();
    // Off at launch, it only asks how the server is.
    let first = control.follow(false).unwrap();
    assert_eq!(sent(first.args), json!({}));
    assert!(!control.answered(
        first.request,
        &json!({ "state": "off", "generation": 0 }),
        false
    ));
    let on = control.follow(true).unwrap();
    let enable = if cfg!(target_os = "macos") {
        json!({"approvedControl":true})
    } else {
        json!({"on":true})
    };
    assert_eq!(sent(on.args), enable);
    let off = control.follow(false).unwrap();
    assert!(control.follow(false).is_none());
    // The later answer settles first, and wins: the earlier one is stale.
    control.answered(
        off.request,
        &json!({ "state": "off", "generation": 2 }),
        false,
    );
    control.answered(
        on.request,
        &json!({ "state": "on", "generation": 1 }),
        false,
    );
    assert_eq!(control.server.as_ref().unwrap().state, "off");
    // On at launch, it's started.
    assert_eq!(sent(Control::default().follow(true).unwrap().args), enable);
}

#[test]
fn disabled_cli_stops_following_tabs_but_still_notices_setting_changes() {
    let mut control = Control::default();
    let request = control.follow(false).unwrap();
    control.answered(request.request, &json!({"state":"off"}), false);
    assert!(!control.needs_shell_updates(false));
    assert!(control.needs_shell_updates(true));
    control.follow(true).unwrap();
    assert!(control.needs_shell_updates(false));
    control.follow(false).unwrap();
    control.reported(&json!({"state":"on"}), false);
    assert!(control.needs_shell_updates(false));
    control.reported(&json!({"state":"off"}), false);
    assert!(!control.needs_shell_updates(false));
}

#[test]
fn the_active_tab_is_told_once_to_each_server() {
    let mut control = Control::default();
    let ask = control.follow(true).unwrap();
    let push = |control: &mut Control, tab| control.push_active(tab).map(sent);
    assert_eq!(push(&mut control, Some(81)), None, "no server yet");
    control.answered(
        ask.request,
        &json!({ "state": "on", "generation": 3 }),
        true,
    );
    let no_tab = Some(json!({ "active": -1 }));
    assert_eq!(push(&mut control, Some(81)), Some(json!({ "active": 81 })));
    assert_eq!(push(&mut control, Some(81)), None);
    assert_eq!(push(&mut control, None), no_tab);
    control.push_failed();
    assert_eq!(push(&mut control, None), no_tab);
    // A new server knows nothing.
    control.reported(&json!({ "state": "on", "generation": 4 }), true);
    assert_eq!(push(&mut control, None), no_tab);
    control.reported(&json!({ "state": "off", "generation": 4 }), true);
    assert_eq!(push(&mut control, None), None);
}

#[test]
fn a_policy_that_stops_the_server_switches_the_setting_off() {
    let mut control = Control::default();
    let ask = control.follow(true).unwrap();
    let off = json!({ "state": "off", "generation": 1, "reason": "Disabled by policy" });
    assert!(
        !control.reported(&off, true),
        "its own answer is still to come"
    );
    assert!(control.answered(ask.request, &off, true));
    assert_eq!(
        control.server.as_ref().unwrap().reason.as_deref(),
        Some("Disabled by policy")
    );
    assert!(!control.reported(&off, false), "the setting is off already");
    assert!(control.reported(&off, true));
    // An older server's report changes nothing.
    let older = json!({ "state": "off", "generation": 0, "reason": "Gone" });
    assert!(!control.reported(&older, true));
    // A call the engine couldn't take is the server off, saying why.
    let mut control = Control::default();
    let ask = control.follow(true).unwrap();
    assert!(control.answered(ask.request, &json!({ "error": "no engine" }), true));
    assert_eq!(describe_control(control.server.as_ref()), "no engine");
}

fn two_spaces(b: &mut Browser) -> String {
    b.create_space("Work", None, None, None, None)
}

fn agent(profiles: Option<&[&str]>) -> CliAgent {
    CliAgent {
        id: "a".to_owned(),
        name: "A".to_owned(),
        created: 0.,
        profiles: profiles.map(|p| p.iter().map(|d| (*d).to_owned()).collect()),
    }
}

#[test]
fn an_agents_spaces_come_from_the_profile_directories_its_grant_names() {
    let mut b = browser();
    let work = two_spaces(&mut b);
    let ids = ["default", &work, "incognito:1"].map(str::to_owned);
    let dir = agents::profile_dir(&b.engine_profile(&work));
    assert_eq!(agents::agent_spaces(&b, &agent(None), &ids), None);
    assert_eq!(
        agents::agent_spaces(&b, &agent(Some(&[&dir])), &ids),
        Some(vec![work.clone()])
    );
    assert_eq!(
        agents::agent_spaces(&b, &agent(Some(&["Default", "incognito:1"])), &ids),
        Some(vec!["default".to_owned()])
    );
    assert_eq!(
        agents::agent_spaces(&b, &agent(Some(&[])), &ids),
        Some(Vec::new())
    );
    let twice = [work.clone(), work.clone(), "incognito:1".to_owned()];
    assert_eq!(
        agents::space_profiles(&b, Some(&twice)),
        Some(vec![b.engine_profile(&work)])
    );
    assert_eq!(agents::space_profiles(&b, None), None);
    assert_eq!(agents::profile_dir(""), "Default");
    #[cfg(target_os = "macos")]
    {
        assert_eq!(agents::profile_dir("work-id"), "Profile work-id");
        assert_eq!(agents::profile_dir("Default"), "Profile Default");
        assert_eq!(
            agents::agent_spaces(&b, &agent(Some(&[&b.engine_profile(&work)])), &ids),
            Some(Vec::new()),
            "raw ids are not macOS profile-directory grants"
        );
    }
    #[cfg(not(target_os = "macos"))]
    assert_eq!(agents::profile_dir("work-id"), "work-id");

    assert_eq!(
        agents::reach(&b, &agent(None)),
        "Every space, never Incognito windows"
    );
    assert_eq!(agents::reach(&b, &agent(Some(&[]))), "No spaces");
    assert!(agents::reach(&b, &agent(Some(&["Default", &dir]))).ends_with(", Work"));
    assert_eq!(
        sent(agents::allow(&b, "a", Some(&["default".to_owned()]))),
        json!({ "agent": "a", "allow": true, "profiles": [""] })
    );
    assert_eq!(
        sent(agents::allow(&b, "a", None)),
        json!({ "agent": "a", "allow": true })
    );
    assert_eq!(
        sent(agents::refuse("a")),
        json!({ "agent": "a", "allow": false })
    );
}

#[test]
fn each_waiting_agent_is_asked_about_once_in_the_window_in_use_for_its_space() {
    let mut b = browser();
    let (w, _) = window(&mut b, "https://a.test");
    let private = b.create_window(CreateWindow {
        incognito: true,
        ..Default::default()
    });
    b.set_focused_window(&private);
    let waiting: CliAgents = serde_json::from_value(json!({
        "agents": [], "loaded": true, "requests": [{ "agent": "codex", "name": "Codex", "at": 1 }],
    }))
    .unwrap();
    let mut asked = Asked::default();
    let questions = asked.questions(&b, &waiting);
    assert_eq!(asked.questions(&b, &waiting), []);
    assert_eq!(questions.len(), 1);
    let options = &questions[0].options;
    assert_eq!(options.window_id.as_deref(), Some(w.as_str()));
    assert_eq!(options.title, "Allow Codex to use Bay?");
    assert!(options.confirm_title.starts_with("Allow in "));
    assert_eq!(options.cancel_title.as_deref(), Some("Don’t Allow"));
    assert!(
        options
            .message
            .as_ref()
            .unwrap()
            .contains("never Incognito windows")
    );
    assert_eq!(questions[0].space_id, b.windows[&w].space_id);

    // Answered, it can ask again later; and an answer the engine didn't take is asked for again.
    assert!(asked.waiting());
    asked.questions(&b, &CliAgents::default());
    assert!(!asked.waiting());
    assert_eq!(asked.questions(&b, &waiting).len(), 1);
    asked.failed("codex");
    assert_eq!(asked.questions(&b, &waiting).len(), 1);
    // With only private windows open it waits for another.
    b.close_window(&w);
    asked.failed("codex");
    assert_eq!(asked.questions(&b, &waiting), []);
    window(&mut b, "https://b.test");
    assert_eq!(asked.questions(&b, &waiting).len(), 1);
}

#[test]
fn an_answer_without_its_fields_isnt_the_agents() {
    let grant = json!({ "id": "codex", "name": "Codex", "created": 1.5 });
    let read = |payload: Value| serde_json::from_value::<CliAgents>(payload).ok();
    let answer = |agent: &Value| json!({ "agents": [agent], "requests": [], "loaded": true });
    assert_eq!(read(answer(&grant)), None, "no profiles isn't every one");
    let mut every = grant.clone();
    every["profiles"] = Value::Null;
    assert_eq!(read(answer(&every)).unwrap().agents[0].profiles, None);
    assert_eq!(read(json!({ "error": "x" })), None);
}

struct StandIn {
    enabled: Cell<bool>,
    targets: RefCell<Targets>,
    folder: RefCell<Folder>,
    /// The folder a read finds after the first.
    becomes: RefCell<Option<Folder>>,
    installed: RefCell<HashMap<String, Vec<Loaded>>>,
    calls: RefCell<Vec<String>>,
    statuses: RefCell<Vec<Value>>,
}

const PATH: &str = "/data/Scripts/extension";

fn folder(state: FolderState, generation: u64, token: &str) -> Folder {
    Folder {
        state,
        generation: Some(generation),
        path: Some(PATH.to_owned()),
        token: token.to_owned(),
    }
}

fn loaded(enabled: bool) -> Loaded {
    Loaded {
        id: "scripts".to_owned(),
        path: PATH.to_owned(),
        enabled,
        state: if enabled { "ENABLED" } else { "DISABLED" }.to_owned(),
        ..Default::default()
    }
}

impl StandIn {
    fn new(existing: &[Loaded]) -> Self {
        let names = |list: &[&str]| list.iter().map(|n| (*n).to_owned()).collect();
        Self {
            enabled: Cell::new(true),
            targets: RefCell::new(Targets::from([
                (String::new(), names(&["Personal", "Shared"])),
                ("work".to_owned(), names(&["Work"])),
            ])),
            folder: RefCell::new(folder(FolderState::Ready, 1, "one")),
            becomes: RefCell::default(),
            installed: RefCell::new(
                ["", "work"]
                    .map(|p| (p.to_owned(), existing.to_vec()))
                    .into(),
            ),
            calls: RefCell::default(),
            statuses: RefCell::default(),
        }
    }

    fn call(&self, what: &str, profile: &str) {
        self.calls.borrow_mut().push(format!("{what} {profile}"));
    }

    fn count(&self, what: &str) -> usize {
        let calls = self.calls.borrow();
        calls.iter().filter(|c| c.starts_with(what)).count()
    }
}

impl Host for StandIn {
    fn enabled(&self) -> bool {
        self.enabled.get()
    }
    fn targets(&self) -> Targets {
        self.targets.borrow().clone()
    }
    async fn read(&self) -> Folder {
        let now = self.folder.borrow().clone();
        if let Some(next) = self.becomes.borrow_mut().take() {
            *self.folder.borrow_mut() = next;
        }
        now
    }
    async fn list(&self, profile: &str) -> Result<Vec<Loaded>, String> {
        Ok(self.installed.borrow()[profile].clone())
    }
    async fn install(&self, path: &str, profile: &str) -> Result<String, String> {
        assert_eq!(path, PATH);
        self.call("install", profile);
        self.installed
            .borrow_mut()
            .insert(profile.to_owned(), vec![loaded(true)]);
        Ok("scripts".to_owned())
    }
    async fn reload(&self, _: &str, profile: &str) -> Result<(), String> {
        self.call("reload", profile);
        Ok(())
    }
    async fn uninstall(&self, id: &str, profile: &str) -> Result<(), String> {
        self.call("uninstall", profile);
        let mut installed = self.installed.borrow_mut();
        installed.get_mut(profile).unwrap().retain(|x| x.id != id);
        Ok(())
    }
    async fn write_status(&self, json: String) {
        let status = serde_json::from_str(&json).unwrap();
        self.statuses.borrow_mut().push(status);
    }
}

#[test]
fn scripts_load_once_per_profile_and_each_public_space_is_reported() {
    let (host, mut scripts) = (StandIn::new(&[]), Scripts::default());
    assert_eq!(run(scripts.pass(&host)), Next::Done);
    run(scripts.pass(&host));
    assert_eq!(*host.calls.borrow(), ["install ", "install work"]);
    let ok = json!({ "ok": true });
    assert_eq!(
        *host.statuses.borrow(),
        [
            json!({ "version": 1, "generation": 1, "profiles": { "Personal": ok, "Shared": ok, "Work": ok } })
        ]
    );
    *host.folder.borrow_mut() = folder(FolderState::Ready, 2, "two");
    run(scripts.pass(&host));
    assert_eq!(host.count("install"), 4);
    assert_eq!(host.statuses.borrow()[1]["generation"], 2);
}

#[test]
fn a_locked_or_half_published_folder_is_read_again() {
    for state in [FolderState::Busy, FolderState::Pending] {
        let (host, mut scripts) = (StandIn::new(&[]), Scripts::default());
        *host.folder.borrow_mut() = folder(state, 2, "half");
        assert_eq!(run(scripts.pass(&host)), Next::Retry);
        assert!(host.statuses.borrow().is_empty());
        *host.folder.borrow_mut() = folder(FolderState::Ready, 2, "two");
        assert_eq!(run(scripts.pass(&host)), Next::Done);
        assert_eq!(host.count("install"), 2);
        assert_eq!(host.statuses.borrow()[0]["generation"], 2);
    }
}

#[test]
fn a_folder_that_changes_under_a_pass_starts_it_over() {
    let (host, mut scripts) = (StandIn::new(&[]), Scripts::default());
    *host.becomes.borrow_mut() = Some(folder(FolderState::Ready, 2, "two"));
    run(scripts.pass(&host));
    assert_eq!(
        *host.calls.borrow(),
        ["install ", "install ", "install work"]
    );
    assert_eq!(host.statuses.borrow().len(), 1);
    assert_eq!(host.statuses.borrow()[0]["generation"], 2);
}

#[test]
fn an_extension_the_person_turned_off_stays_off_as_its_source_reloads() {
    let (host, mut scripts) = (StandIn::new(&[loaded(false)]), Scripts::default());
    run(scripts.pass(&host));
    assert_eq!((host.count("install"), host.count("reload")), (0, 2));
    assert_eq!(
        host.statuses.borrow()[0]["profiles"]["Personal"],
        json!({ "disabled": true })
    );
}

#[test]
fn loaded_copies_go_when_the_folder_is_refused_or_its_scripts_are_uninstalled() {
    let refused = FolderState::Invalid("forbidden permissions".to_owned());
    for (state, said) in [
        (refused, json!({ "error": "forbidden permissions" })),
        (FolderState::Absent, json!({ "removed": true })),
    ] {
        let (host, mut scripts) = (StandIn::new(&[loaded(true)]), Scripts::default());
        *host.folder.borrow_mut() = folder(state, 2, "two");
        run(scripts.pass(&host));
        assert_eq!(host.count("uninstall"), 2);
        assert_eq!(host.statuses.borrow()[0]["profiles"]["Personal"], said);
    }
}

#[test]
fn nothing_loads_while_terminal_control_is_off() {
    let (host, mut scripts) = (StandIn::new(&[]), Scripts::default());
    host.enabled.set(false);
    assert_eq!(run(scripts.pass(&host)), Next::Done);
    assert!(host.calls.borrow().is_empty() && host.statuses.borrow().is_empty());
}

#[test]
fn an_extension_the_engine_blocked_or_lost_says_so() {
    let list = |x: Value| Loaded::parse_list(&json!({ "extensions": [x] })).unwrap();
    let blocked = list(
        json!({ "id": "x", "path": format!("/private{PATH}"), "blockedByPolicy": true,
        "errors": ["Bay Scripts can only hold content scripts: no"], "state": "DISABLED" }),
    );
    assert!(blocked[0].blocked && !blocked[0].enabled);
    assert!(blocked[0].error.as_ref().unwrap().ends_with(": no"));
    assert_eq!(
        Loaded::parse_list(&json!({ "error": "The profile closed" })),
        Err("The profile closed".to_owned())
    );
    let json = serde_json::to_value(Outcome::Error("x".to_owned())).unwrap();
    assert_eq!(json, json!({ "error": "x" }));
}

#[test]
fn spaces_are_named_once_each_and_private_windows_left_out() {
    let mut b = browser();
    let work = two_spaces(&mut b);
    let again = b.create_space(" Work ", None, None, None, Some("default"));
    b.create_window(CreateWindow {
        incognito: true,
        ..Default::default()
    });
    let targets = targets(&b);
    assert_eq!(targets.len(), 2);
    assert_eq!(targets[&b.engine_profile(&work)], ["Work"]);
    assert_eq!(b.engine_profile(&again), "");
    assert_eq!(targets[""][1], "Work (2)");
}

#[cfg(target_os = "macos")]
#[test]
fn an_engine_without_private_devtools_discovery_stays_off() {
    let mut control = Control::default();
    let ask = control.follow(true).unwrap();
    assert!(ask.args.on.is_none());
    assert!(control.answered(ask.request, &json!({"state":"off"}), true));
    assert!(control.server.unwrap().reason.is_some());
}
