//! Moving pages between Chromium and WebKit (lib/pageEngines.ts, lib/engineSiteData.ts, lib/engineTabs.ts): the
//! person's Reopen in… and Always Open … in, a site link's engine, protected video, Back across engines and Settings ›
//! Engines' changes. A move remounts the tab's page in the other engine (the Pages plan keys a view by its engine), with
//! its zoom, scroll, storage and the site's sign-ins carried. Also WebKit's own reports (downloads, permissions), its
//! visits into history and its private sessions. The decisions are bay_runtime::page_engines'.

use std::cell::RefCell;
use std::collections::HashSet;
use std::future::Future;
use std::pin::pin;
use std::time::Duration;

use crate::app::data_dir;
use crate::platform::webkit;
use bay_engine::api::calls::{HistoryAdd, SiteSettings, SiteSettingsGet, VisitedPage, ZoomSet};
use bay_runtime::PageEvent;
use bay_runtime::page_engines::sign_ins::{self, Ledger};
use bay_runtime::page_engines::visits::WebKitPage;
use bay_runtime::page_engines::{self as engines, OfferAnswer, PageEngines, ProtectedVideo};
use bay_state::store::{CHROMIUM, WEBKIT, engine_name, site_domain_of, site_of};
use futures::StreamExt;
use futures::channel::{mpsc, oneshot};
use futures::future::{Either, select};
use gpui::{App, AsyncApp, Context, Entity, Global};
use serde_json::{Value, json};

use crate::app::Shell;
use crate::prompts::ConfirmOptions;
use crate::toast::{Toast, show};

pub mod view;

/// What waits for the shell's next turn.
enum Job {
    /// Back from the first page a site's engine moved the tab to.
    GoBack(String),
    /// Reopen in…: the tab's page reloads in the engine, which stays the tab's while it's on this site.
    ReopenIn(String, String),
    /// Always Open <site> in…: a rule for the site, and the tab moves there.
    AlwaysOpenIn(String, String),
    Offer(String, OfferAnswer),
}

#[derive(Default)]
struct EngineState {
    shell: Option<Entity<Shell>>,
    engines: PageEngines,
    ledger: Ledger,
    fraud_warnings: Option<bool>,
}

impl Global for EngineState {}

thread_local! {
    static JOBS: RefCell<Option<mpsc::UnboundedSender<Job>>> = const { RefCell::new(None) };
}

fn send(job: Job) {
    JOBS.with_borrow(|jobs| {
        if let Some(jobs) = jobs {
            let _ = jobs.unbounded_send(job);
        }
    });
}

fn state(cx: &mut App) -> &mut EngineState {
    cx.default_global::<EngineState>()
}

fn read_doc(name: &str) -> Option<String> {
    data_dir()?.read(name).ok().flatten()
}

fn write_doc(name: &str, contents: &str) {
    if let Some(dir) = data_dir()
        && let Err(error) = dir.write(name, contents)
    {
        eprintln!("bay: {name} couldn't be saved: {error}");
    }
}

/// From launch: the moves left from the last run, the sign-in ledger, and WebKit's reports.
pub fn start(shell: &Entity<Shell>, cx: &mut App) {
    if !crate::platform::capabilities::CURRENT.webkit_pages {
        return;
    }
    let moves = read_doc(engines::MOVES_DOC);
    let ledger = Ledger::read(read_doc(sign_ins::LEDGER_DOC).as_deref());
    let mut engines = PageEngines::default();
    shell.update(cx, |shell, _| {
        if engines.start(&mut shell.store, moves.as_deref()) {
            write_doc(engines::MOVES_DOC, &engines.moves_document());
        }
    });
    let s = state(cx);
    s.shell = Some(shell.clone());
    s.engines = engines;
    s.ledger = ledger;
    let (to, mut jobs) = mpsc::unbounded::<Job>();
    JOBS.with_borrow_mut(|slot| *slot = Some(to));
    if shell.read(cx).store.webkit_on() {
        let (events, mut incoming) = mpsc::unbounded();
        webkit::start(move |event| {
            let _ = events.unbounded_send(event);
        });
        let shell = shell.clone();
        cx.spawn(async move |cx| {
            while let Some(event) = incoming.next().await {
                shell.update(cx, |s, cx| webkit_event(s, event, cx));
            }
        })
        .detach();
    }
    let shell = shell.clone();
    cx.spawn(async move |cx| {
        while let Some(job) = jobs.next().await {
            run(&shell, job, cx).await;
        }
    })
    .detach();
}

async fn run(shell: &Entity<Shell>, job: Job, cx: &mut AsyncApp) {
    match job {
        Job::GoBack(tab) => {
            go_back(shell, &tab, cx).await;
        }
        Job::ReopenIn(tab, engine) => {
            let site = shell.update(cx, |s, _| site_domain_of(s.store.shown_address(&tab)));
            if let Some(site) = site
                && open_page_in(shell, &tab, &engine, true, cx).await
            {
                shell.update(cx, |s, cx| {
                    s.store.keep_engine_pick(&tab, &engine, &site);
                    state(cx).engines.reopened(&tab, &engine, &site);
                    s.changed(cx);
                });
            }
        }
        Job::AlwaysOpenIn(tab, engine) => {
            let moves = shell.update(cx, |s, cx| {
                let site = site_domain_of(s.store.shown_address(&tab))?;
                s.store.set_site_rule(&site, Some(&engine), None);
                if let Some(t) = s.store.tabs.get_mut(&tab) {
                    t.engine_pick = None;
                }
                s.changed(cx);
                Some(s.store.tab_engine(&tab) != engine)
            });
            if moves == Some(true) {
                open_page_in(shell, &tab, &engine, true, cx).await;
            }
        }
        Job::Offer(tab, answer) => {
            if !shell.update(cx, |s, _| s.page_facts(&tab).engine_offer.is_some()) {
                return;
            }
            let site = cx.update(|cx| {
                let mut st = cx.remove_global::<EngineState>();
                let site = st
                    .engines
                    .offer_answered(&shell.read(cx).store, &tab, answer);
                cx.set_global(st);
                site
            });
            shell.update(cx, |s, cx| {
                s.page_facts_mut(&tab).engine_offer = None;
                cx.notify();
            });
            match (answer, site) {
                (OfferAnswer::Open, Some(site)) => {
                    move_for_video(shell, &tab, &site, true, cx).await
                }
                (OfferAnswer::Never, _) => {
                    send(Job::AlwaysOpenIn(tab, CHROMIUM.to_owned()));
                }
                _ => {}
            }
        }
    }
}

/// WebKit's downloads go into the list beside Chromium's, and its pages' requests into the permission prompt.
fn webkit_event(shell: &mut Shell, event: webkit::Event, cx: &mut Context<Shell>) {
    match event {
        webkit::Event::Download(value) => {
            let profile = value
                .get("profile")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let incoming = bay_runtime::downloads::parse_download(&value, &profile);
            if value["checkDuplicate"] == true {
                crate::engine::duplicates::check(shell, &profile, &value, incoming, cx);
            } else if let Some(d) = incoming {
                crate::tidy::downloads::reported(&shell.engine, &d, cx);
                shell.engine.download_changed(&mut shell.store, d);
            }
        }
        webkit::Event::Permission(value) => {
            crate::prompts::host_event(shell, "permission", &value.to_string(), cx)
        }
        webkit::Event::PermissionDismissed(value) => {
            crate::prompts::host_event(shell, "permissionDismissed", &value.to_string(), cx)
        }
    }
    shell.changed(cx);
}

// MARK: The app's commands

/// Reopen in <the other engine> (the menus, Site Controls, the command bar).
pub fn reopen_in(tab_id: &str, engine: &str) {
    send(Job::ReopenIn(tab_id.to_owned(), engine.to_owned()));
}

/// Always Open <site> in <engine>.
pub fn always_open_in(tab_id: &str, engine: &str) {
    send(Job::AlwaysOpenIn(tab_id.to_owned(), engine.to_owned()));
}

/// The answer to "Play <host> in WebKit?".
pub fn answer_offer(tab_id: &str, answer: OfferAnswer) {
    send(Job::Offer(tab_id.to_owned(), answer));
}

/// Back on a tab whose page a site's engine moved: true when it goes back across engines.
pub fn go_back_across(shell: &Shell, tab_id: &str) -> bool {
    if shell.page_facts(tab_id).engine_back.is_none() {
        return false;
    }
    send(Job::GoBack(tab_id.to_owned()));
    true
}

/// A private window closed: its WebKit pages' data, kept in memory, goes.
pub fn end_private_session(shell: &Shell, space_id: &str) {
    if shell.store.webkit_on() {
        webkit::end_private_session(&shell.store.engine_profile(space_id));
    }
}

// MARK: Following the store

/// Each sync: Settings › Advanced's changes move open tabs, tabs coming on screen take a move left for them, and WebKit's
/// fraud warnings follow their setting.
pub fn follow(shell: &mut Shell, cx: &mut Context<Shell>) {
    if !crate::platform::capabilities::CURRENT.webkit_pages {
        return;
    }
    if !cx.has_global::<EngineState>() {
        return;
    }
    let warnings = shell
        .store
        .settings
        .value("webKitFraudWarnings")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    if shell.store.webkit_on() && state(cx).fraud_warnings != Some(warnings) {
        state(cx).fraud_warnings = Some(warnings);
        webkit::set_fraud_warnings(warnings);
    }
    let shown = bay_runtime::lifecycle::shown_tabs(&shell.store);
    let out = {
        let (store, awake) = shell.store_and_awake();
        state(cx).engines.follow(store, &awake, shown)
    };
    if out.save {
        write_doc(engines::MOVES_DOC, &state(cx).engines.moves_document());
    }
    for carry in out.carries {
        let job = cx.spawn(async move |_, cx| carry_sign_ins(&carry, cx).await);
        job.detach();
    }
    if out.moves.is_empty() && out.shown.is_empty() {
        return;
    }
    let (moves, shown) = (out.moves, out.shown);
    cx.spawn(async move |this, cx| {
        let Some(shell) = this.upgrade() else {
            return;
        };
        move_shown_tabs(&shell, moves, cx).await;
        for (id, engine) in shown {
            open_page_in(&shell, &id, &engine, true, cx).await;
        }
    })
    .detach();
}

/// When the next settled visit falls due (the store's clock).
pub fn next_due(cx: &App) -> Option<f64> {
    cx.try_global::<EngineState>()
        .and_then(|s| s.engines.visits.next_due())
}

/// Every tick: WebKit's settled visits go into the profile's history.
pub fn tick(shell: &mut Shell, cx: &mut Context<Shell>) {
    if !cx.has_global::<EngineState>() {
        return;
    }
    let now = shell.store.now();
    if state(cx)
        .engines
        .visits
        .next_due()
        .is_none_or(|due| due > now)
    {
        return;
    }
    for visit in state(cx).engines.visits.take(now) {
        let page = VisitedPage {
            url: visit.url,
            title: visit.title,
            visits: vec![visit.at],
        };
        let service = HistoryAdd {
            pages: vec![page],
            tolerance_ms: Some(1000.),
        };
        shell.engine.ask(&visit.profile, service, |_| {});
    }
}

/// A page's own event: WebKit's navigations are visits, a page that loaded after a move gets its scroll and storage
/// back, a site link may move the tab, and a Chromium page's protected video moves to WebKit or offers to.
pub fn page_event(
    shell: &mut Shell,
    tab_id: &str,
    token: u64,
    name: &str,
    payload: &Value,
    event: &PageEvent,
    cx: &mut Context<Shell>,
) {
    match name {
        "navigation" if cx.has_global::<EngineState>() => {
            let PageEvent::Navigation(nav) = event else {
                return;
            };
            let engine = shell.store.tab_engine(tab_id);
            if engine == WEBKIT {
                let profile = shell
                    .store
                    .tabs
                    .get(tab_id)
                    .map(|t| shell.store.engine_profile(&t.space_id))
                    .filter(|p| !p.starts_with("incognito"));
                let page = WebKitPage {
                    url: &nav.url,
                    title: &nav.title,
                    is_loading: nav.is_loading,
                    committed_url: &nav.committed_url,
                };
                let now = shell.store.now();
                state(cx)
                    .engines
                    .visits
                    .note(tab_id, profile.as_deref(), page, now);
                crate::app::kick_tick();
            }
            let b = &shell.store;
            let out =
                state(cx)
                    .engines
                    .navigated(b, tab_id, token, &engine, &nav.url, nav.is_loading);
            if let Some(live) = shell.live(tab_id) {
                for script in &out.scripts {
                    live.page().evaluate(script, |_| {});
                }
            }
            if out.new_page {
                let facts = shell.page_facts_mut(tab_id);
                facts.engine_offer = None;
            }
            if let Some((chosen, previous)) = out.follow {
                let (tab, from) = (tab_id.to_owned(), engine);
                cx.spawn(async move |this, cx| {
                    let Some(shell) = this.upgrade() else {
                        return;
                    };
                    if open_page_in(&shell, &tab, &chosen, false, cx).await {
                        shell.update(cx, |s, cx| {
                            if s.store.can_use_webkit(&previous) {
                                s.page_facts_mut(&tab).engine_back = Some((from, previous));
                            }
                            cx.notify();
                        });
                    }
                })
                .detach();
            }
        }
        "pageMessage" if payload["kind"] == "drm" => {
            protected_video(shell, tab_id, &payload["data"], cx)
        }
        _ => {}
    }
}

/// The page may test several configurations before picking one. A probe only changes Site
/// Controls. Windows and Linux receive the same status even though they have no WebKit host.
fn protected_video(shell: &mut Shell, tab_id: &str, data: &Value, cx: &mut Context<Shell>) {
    if shell.store.tab_engine(tab_id) != CHROMIUM {
        return;
    }
    let stalled = match data["status"].as_str() {
        Some("clear") => {
            let facts = shell.page_facts_mut(tab_id);
            facts.protected_video_refused = false;
            facts.engine_offer = None;
            return cx.notify();
        }
        Some("unsupported") => false,
        Some("stalled") => true,
        _ => return,
    };
    shell.page_facts_mut(tab_id).protected_video_refused = true;
    cx.notify();
    if !stalled {
        return;
    }
    if shell.nonprivate_tab(tab_id).is_some() {
        crate::diagnostics::hit("protected_video_stalls");
    }
    let action = cx
        .try_global::<EngineState>()
        .map_or(ProtectedVideo::Explain, |state| {
            state.engines.protected_video(&shell.store, tab_id)
        });
    match action {
        ProtectedVideo::Nothing => {}
        ProtectedVideo::Explain => {
            let Some(tab) = shell.store.tabs.get(tab_id) else {
                return;
            };
            if shell.store.active_tab_id(&tab.window_id, None).as_deref() != Some(tab_id) {
                return;
            }
            let owner = cx.entity();
            let toast = Toast::new("play.rectangle", "Protected video couldn’t start")
                .message("Check Widevine or try a browser this site supports.")
                .action("Settings", move |cx| {
                    crate::settings_host::open(&owner, Some("widevine"), None, cx)
                });
            show(cx, &tab.window_id, toast);
        }
        ProtectedVideo::Offer(host) => shell.page_facts_mut(tab_id).engine_offer = Some(host),
        ProtectedVideo::Move { site } => {
            let tab = tab_id.to_owned();
            cx.spawn(async move |this, cx| {
                if let Some(shell) = this.upgrade() {
                    move_for_video(&shell, &tab, &site, false, cx).await;
                }
            })
            .detach();
        }
    }
}

// MARK: Moving a page

/// An answer that may never come (a hung page), given up on after `ms`.
async fn within<T>(cx: &AsyncApp, ms: u64, answer: impl Future<Output = Option<T>>) -> Option<T> {
    let timer = cx.background_executor().timer(Duration::from_millis(ms));
    match select(pin!(answer), pin!(timer)).await {
        Either::Left((answer, _)) => answer,
        Either::Right(_) => None,
    }
}

/// What the tab's page answers `code` with (None without a page, or no answer).
async fn evaluate(
    shell: &Entity<Shell>,
    tab_id: &str,
    code: &str,
    cx: &mut AsyncApp,
) -> Option<String> {
    let (to, answer) = oneshot::channel::<Option<String>>();
    shell.update(cx, |s, _| {
        s.evaluate_in(tab_id, code, move |a| {
            let _ = to.send(a);
        })
    });
    within(cx, engines::UNSAVED_WORK_TIMEOUT_MS, async {
        answer.await.ok().flatten()
    })
    .await
}

async fn unsaved_work(shell: &Entity<Shell>, tab_id: &str, cx: &mut AsyncApp) -> bool {
    evaluate(shell, tab_id, engines::UNSAVED_WORK, cx)
        .await
        .and_then(|a| serde_json::from_str::<bool>(&a).ok())
        .unwrap_or(false)
}

async fn confirmed(options: ConfirmOptions, cx: &mut AsyncApp) -> bool {
    let (to, answer) = oneshot::channel::<bool>();
    cx.update(|cx| {
        crate::prompts::confirm(options, cx, move |ok, _, _| {
            let _ = to.send(ok);
        })
    });
    answer.await.unwrap_or(false)
}

/// The page may leave: it holds no input a reload would lose, or the person said it may go (mayLeavePage).
async fn may_leave(
    shell: &Entity<Shell>,
    tab_id: &str,
    question: (String, String, String),
    cx: &mut AsyncApp,
) -> bool {
    if shell.update(cx, |s, _| s.live(tab_id).is_none()) || !unsaved_work(shell, tab_id, cx).await {
        return true;
    }
    let window_id = shell.update(cx, |s, _| {
        s.store.tabs.get(tab_id).map(|t| t.window_id.clone())
    });
    let (title, message, confirm_title) = question;
    let options = ConfirmOptions {
        title,
        message: Some(message),
        confirm_title,
        cancel_title: Some("Stay on Page".into()),
        window_id,
        ..Default::default()
    };
    confirmed(options, cx).await
}

/// Reloads the tab's page in `engine`, first asking when it holds input that would be lost (openPageIn).
async fn open_page_in(
    shell: &Entity<Shell>,
    tab_id: &str,
    engine: &str,
    ask: bool,
    cx: &mut AsyncApp,
) -> bool {
    open_page_in_if(shell, tab_id, engine, ask, |_, _| true, cx).await
}

async fn open_page_in_if(
    shell: &Entity<Shell>,
    tab_id: &str,
    engine: &str,
    ask: bool,
    wanted: impl Fn(&Shell, &App) -> bool,
    cx: &mut AsyncApp,
) -> bool {
    let url = match shell.update(cx, |s, _| engines::opening(&s.store, tab_id, engine)) {
        engines::Opening::No => return false,
        engines::Opening::There => return true,
        engines::Opening::From(url) => url,
    };
    if ask && !may_leave(shell, tab_id, engines::leaving_question(engine, false), cx).await {
        return false;
    }
    let still = |s: &Shell, cx: &App| {
        s.store.tabs.contains_key(tab_id) && s.store.shown_address(tab_id) == url && wanted(s, cx)
    };
    if !shell.update(cx, |s, cx| still(s, cx)) {
        return false;
    }
    if shell.update(cx, |s, _| s.store.tab_engine(tab_id) == engine) {
        return true;
    }
    carry_page(shell, tab_id, engine, cx).await;
    shell.update(cx, |s, cx| {
        if !still(s, cx) {
            return false;
        }
        s.store.move_to_engine(tab_id, engine, &url);
        s.changed(cx);
        true
    })
}

/// Before a page switches engines: its zoom goes to the other engine's zoom for its host; its site's sign-ins and its
/// storage come along (Bring sign-ins along); and its scroll position is restored once the other engine has loaded it
/// (Keep the page in view).
async fn carry_page(shell: &Entity<Shell>, tab_id: &str, engine: &str, cx: &mut AsyncApp) {
    let (zoom, url, profile, carry, keeps_page) = shell.update(cx, |s, _| {
        let b = &s.store;
        let t = b.tabs.get(tab_id);
        (
            t.map_or(1., |t| t.zoom.0),
            b.shown_address(tab_id).to_owned(),
            t.map(|t| b.engine_profile(&t.space_id)).unwrap_or_default(),
            engines::carry_of(b, tab_id, &b.tab_engine(tab_id), engine)
                .filter(|_| !crate::kill_switches::off("signInCarry")),
            b.settings
                .value("engineSwitchKeepsPage")
                .and_then(Value::as_bool)
                .unwrap_or(true),
        )
    });
    let host = bay_core::input::url::parse_url(&url)
        .map(|p| p.host)
        .unwrap_or_default();
    if !host.is_empty() && (zoom - 1.).abs() > 0.001 {
        if engine == WEBKIT {
            webkit::set_zoom(&profile, &host, zoom);
        } else {
            let service = ZoomSet {
                host,
                level: zoom.ln() / 1.2f64.ln(),
                tab: None,
            };
            shell.update(cx, |s, _| s.engine.ask(&profile, service, |_| {}));
        }
    }
    let storage = match &carry {
        Some(_) => {
            let answer = evaluate(shell, tab_id, &sign_ins::read_storage_script(), cx).await;
            sign_ins::storage_from(answer.as_deref())
        }
        None => None,
    };
    if let Some(carry) = &carry {
        let deadline = engines::CARRY_DEADLINE_MS;
        let timer = cx
            .background_executor()
            .timer(Duration::from_millis(deadline));
        let carrying = carry_sign_ins(carry, cx);
        let _ = select(pin!(carrying), pin!(timer)).await;
    }
    let scroll = if keeps_page {
        evaluate(shell, tab_id, engines::READ_SCROLL, cx)
            .await
            .and_then(|a| serde_json::from_str::<(f64, f64)>(&a).ok())
    } else {
        None
    };
    let origin = site_of(&url).unwrap_or_default();
    cx.update(|cx| {
        state(cx)
            .engines
            .carry_page(tab_id, engine, &origin, scroll, storage)
    });
}

/// The site's settings in Chrome, none when it doesn't say.
async fn chrome_settings(profile: &str, origin: &str, cx: &mut AsyncApp) -> SiteSettings {
    let (to, answer) = oneshot::channel();
    cx.update(|cx| {
        let Some(shell) = state(cx).shell.clone() else {
            return;
        };
        let service = SiteSettingsGet {
            origin: origin.to_owned(),
            kind: None,
        };
        shell.update(cx, |s, _| {
            s.engine.ask(profile, service, move |a| {
                let _ = to.send(a);
            })
        });
    });
    answer.await.ok().and_then(Result::ok).unwrap_or_default()
}

/// The site's cookies go from the engine the page leaves to the one it opens in; the ledger remembers which both had,
/// so a sign-out carries too (carrySignIns).
async fn carry_sign_ins(carry: &engines::Carry, cx: &mut AsyncApp) {
    let settings = chrome_settings(&carry.profile, &carry.origin, cx).await;
    if !sign_ins::cookies_may_carry(&settings) {
        return;
    }
    let read = |engine: &str| {
        let (to, answer) = oneshot::channel::<Value>();
        webkit::site_cookies(engine, &carry.profile, &carry.site, move |v| {
            let _ = to.send(v);
        });
        async { answer.await.ok().and_then(sign_ins::cookies_from) }
    };
    let (source, target) = (read(&carry.from), read(&carry.to));
    let (Some(source), Some(target)) = (source.await, target.await) else {
        return;
    };
    let known = cx.update(|cx| state(cx).ledger.known(&carry.profile, &carry.site));
    let plan = sign_ins::plan_carry(&source, &target, &known);
    let (to, answer) = oneshot::channel::<Value>();
    let (set, remove) = (json!(plan.set), json!(plan.remove));
    webkit::apply_site_cookies(&carry.to, &carry.profile, set, remove, move |v| {
        let _ = to.send(v);
    });
    if !answer.await.is_ok_and(|a| sign_ins::applied(&a)) {
        return;
    }
    if let Some(target) = read(&carry.to).await {
        let known = sign_ins::carried(&source, &target, &known);
        cx.update(|cx| {
            let s = state(cx);
            s.ledger.remember(&carry.profile, &carry.site, known);
            write_doc(sign_ins::LEDGER_DOC, &s.ledger.document());
        });
    }
}

/// The pages on screen a settings change moves: asked about once, naming the ones holding unsaved work.
async fn move_shown_tabs(shell: &Entity<Shell>, moves: Vec<(String, String)>, cx: &mut AsyncApp) {
    let mut holding = Vec::new();
    for (id, _) in &moves {
        if unsaved_work(shell, id, cx).await {
            holding.push(id.clone());
        }
    }
    let mut kept = HashSet::new();
    if !holding.is_empty() {
        let (titles, window_id) = shell.update(cx, |s, _| {
            let titles = holding
                .iter()
                .filter_map(|id| s.store.tabs.get(id))
                .map(|t| {
                    t.custom_title
                        .clone()
                        .filter(|c| !c.is_empty())
                        .unwrap_or_else(|| t.title.clone())
                })
                .collect::<Vec<_>>();
            let window = holding
                .first()
                .and_then(|id| s.store.tabs.get(id))
                .map(|t| t.window_id.clone());
            (titles, window)
        });
        let (title, message, action, cancel) = engines::settings_question(&titles);
        let options = ConfirmOptions {
            title,
            message: Some(message),
            confirm_title: action.into(),
            cancel_title: Some(cancel.into()),
            window_id,
            ..Default::default()
        };
        if !confirmed(options, cx).await {
            kept = holding.into_iter().collect();
        }
    }
    for (id, engine) in moves {
        let wanted = shell.update(cx, |s, _| s.store.wanted_engine(&id) == engine);
        if !kept.contains(&id) && wanted {
            open_page_in(shell, &id, &engine, false, cx).await;
        }
    }
}

/// A Chromium page's protected video couldn't play: it opens in WebKit, said in a toast; turned down, the site isn't
/// asked about again this run.
async fn move_for_video(
    shell: &Entity<Shell>,
    tab_id: &str,
    site: &str,
    accepted: bool,
    cx: &mut AsyncApp,
) {
    let Some(document) = shell.update(cx, |s, _| s.live(tab_id).map(|live| live.document_stamp()))
    else {
        return;
    };
    let still_stalled = |s: &Shell, cx: &App| {
        s.live(tab_id)
            .is_some_and(|live| live.document_stamp() == document)
            && s.page_facts(tab_id).protected_video_refused
            && site_of(s.store.shown_address(tab_id)).as_deref() == Some(site)
            && cx
                .global::<EngineState>()
                .engines
                .allow_video_move(&s.store, tab_id, accepted)
    };
    if !shell.update(cx, |s, cx| {
        still_stalled(s, cx) && state(cx).engines.video_moving(tab_id)
    }) {
        return;
    }
    let moved = open_page_in_if(shell, tab_id, WEBKIT, true, still_stalled, cx).await;
    shell.update(cx, |s, cx| {
        // A recovered player or a new document isn't a declined move.
        let declined = !moved && still_stalled(s, cx);
        state(cx).engines.video_finished(tab_id, site, declined);
    });
    if !moved {
        return;
    }
    let window = shell.update(cx, |s, _| {
        if s.nonprivate_tab(tab_id).is_some() {
            crate::diagnostics::hit("protected_video_webkit_moves");
        }
        s.store.tabs.get(tab_id).map(|t| t.window_id.clone())
    });
    if let Some(window) = window {
        let toast = Toast::new(
            "play.rectangle",
            "Opened in Safari’s engine for protected media",
        )
        .message("Try playing the video again. You may need to sign in.");
        cx.update(|cx| show(cx, &window, toast));
    }
}

/// Back from the first page a site's engine moved the tab to: the page before it, in the engine it was in.
async fn go_back(shell: &Entity<Shell>, tab_id: &str, cx: &mut AsyncApp) {
    let Some((engine, url)) = shell.update(cx, |s, _| s.page_facts(tab_id).engine_back.clone())
    else {
        return;
    };
    let from = shell.update(cx, |s, _| s.store.shown_address(tab_id).to_owned());
    if !may_leave(shell, tab_id, engines::leaving_question(&engine, true), cx).await {
        return;
    }
    shell.update(cx, |s, cx| {
        let back = s.page_facts(tab_id).engine_back.clone();
        if s.store.shown_address(tab_id) != from
            || back.as_ref() != Some(&(engine.clone(), url.clone()))
        {
            return;
        }
        s.page_facts_mut(tab_id).engine_back = None;
        s.store.move_to_engine(tab_id, &engine, &url);
        s.changed(cx);
    });
}

/// The harness's engine commands: `"do"` is "reopen" (Reopen in the other engine), "always" (`"engine"`: Always Open
/// the site in it), "forget" (the site's rule goes), "drm" (the page reports protected video it can't play), "offer"
/// (`"answer"`: stay, open or never) or "back".
#[cfg(feature = "harness")]
pub fn dev(command: &Value, shell: &mut Shell, cx: &mut Context<Shell>) {
    let text = |k: &str| command.get(k).and_then(Value::as_str).unwrap_or_default();
    let tab = text("tab");
    let Some(switch) = shell.store.engine_switch_for(tab) else {
        return eprintln!("bay-dev engines: no engine switch for {tab}");
    };
    match text("do") {
        "reopen" => reopen_in(tab, &switch.other),
        "always" => always_open_in(tab, text("engine")),
        "forget" => {
            shell.store.set_site_rule(&switch.site, None, None);
            shell.changed(cx);
        }
        "drm" => {
            let token = 0;
            page_event(
                shell,
                tab,
                token,
                "pageMessage",
                &json!({ "kind": "drm", "data": { "status": "stalled" } }),
                &PageEvent::Other,
                cx,
            )
        }
        "offer" => answer_offer(
            tab,
            match text("answer") {
                "open" => OfferAnswer::Open,
                "never" => OfferAnswer::Never,
                _ => OfferAnswer::Stay,
            },
        ),
        "back" => {
            go_back_across(shell, tab);
        }
        other => eprintln!("bay-dev engines: no command {other}"),
    }
}

/// The engine's name, for the menus: "Reopen in WebKit".
pub fn reopen_title(engine: &str) -> String {
    format!("Reopen in {}", engine_name(engine))
}
