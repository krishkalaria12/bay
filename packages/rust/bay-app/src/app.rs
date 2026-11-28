//! The app: one store (bay-state), the windows and pages that show it (bay-runtime's plans, run on NNCore's Chrome-hosted
//! windows and NNCoreWebView pages), and what they report back. Everything runs on the main thread inside Chromium's
//! loop; the engine's and AppKit's reports are queued and handled on the next turn, so none runs inside a GPUI update.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;

use bay_engine::macos::shell::{self, ChromeWindow, PageView, WindowEvent, WindowEventKind};
use bay_engine::macos::{self as engine, AppEvent};
use bay_runtime::{PageEvent, PageOp, PageSpec, Pages, Saver, WindowOp, WindowSpec, Windows};
use bay_state::store::CreateWindow;
use bay_state::{Browser, DataDir};
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{
    App, AppContext, ApplicationHandle, Context, Entity, ExternalWindowHandle, NativeView,
    WindowHandle, WindowOptions, rgb,
};

use crate::menu_bar::MenuBar;
use crate::routes::GpuiRoutes;
use crate::window::BrowserWindow;

/// What reaches the app from outside GPUI: queued, then handled one at a time.
pub enum Inbound {
    Window(WindowEvent),
    Engine(bay_engine::api::Event),
    Answer(crate::engine::Answer),
    Page {
        token: u64,
        name: String,
        json: String,
    },
    Menu(String),
    App(AppEvent),
}

thread_local! {
    /// GPUI lives inside Chromium's loop: its handle stays for the app's life.
    static APP: RefCell<Option<ApplicationHandle>> = const { RefCell::new(None) };
}

pub fn run() -> i32 {
    use_dev_data_dir();
    engine::run(std::env::args(), launch)
}

/// The host glue refuses a development build without a scratch data folder (BAY_DATA_DIR), so the installed Bay's data
/// is never opened by an unsigned build. One started from Finder or a test tool gets its own folder under Application
/// Support, apart from the installed app's.
fn use_dev_data_dir() {
    if std::env::var_os("BAY_DATA_DIR").is_some_and(|dir| !dir.is_empty()) {
        return;
    }
    let Some(home) = std::env::var_os("HOME") else {
        return;
    };
    let dir = std::path::Path::new(&home)
        .join("Library/Application Support/in.krishkalaria.bay.gpui/Spike");
    if std::fs::create_dir_all(&dir).is_ok() {
        // SAFETY: the process is still single-threaded; Chromium hasn't started.
        unsafe { std::env::set_var("BAY_DATA_DIR", &dir) };
    }
}

fn launch() {
    // BAY_SPIKE_ENGINE_CHECK=1: one engine service call, its answer printed, then quit (the engine interface's check).
    if std::env::var_os("BAY_SPIKE_ENGINE_CHECK").is_some_and(|value| value == "1") {
        return check_engine();
    }
    let app = gpui_platform::attached_macos_application().run_embedded(|cx| {
        bay_widgets::text_input::bind_keys(cx);
        crate::window::bind_keys(cx);
        let (sender, mut inbound) = unbounded::<Inbound>();
        let shell = cx.new(|_| Shell::new(sender.clone()));
        listen(&sender);
        shell.update(cx, |shell, cx| shell.start(cx));
        cx.spawn({
            let shell = shell.clone();
            async move |cx| {
                while let Some(event) = inbound.next().await {
                    shell.update(cx, |shell, cx| shell.inbound(event, cx));
                }
            }
        })
        .detach();
        // The dev harness and the session's save, every 50 ms.
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                shell.update(cx, |shell, cx| shell.tick(cx));
            }
        })
        .detach();
    });
    APP.with_borrow_mut(|slot| *slot = Some(app));
}

/// The engine's and AppKit's reports, queued.
fn listen(sender: &UnboundedSender<Inbound>) {
    let to = sender.clone();
    shell::on_window_event(move |event| {
        let _ = to.unbounded_send(Inbound::Window(event));
    });
    let to = sender.clone();
    shell::on_page_event(move |token, name, json| {
        let _ = to.unbounded_send(Inbound::Page {
            token,
            name: name.to_owned(),
            json: json.to_owned(),
        });
    });
    let to = sender.clone();
    engine::on_app_event(move |event| {
        let _ = to.unbounded_send(Inbound::App(event));
    });
}

fn check_engine() {
    use bay_engine::api::{Call, Engine, call};
    let native = engine::NativeEngine;
    eprintln!("bay: engine interface version {}", native.abi_version());
    let ask = Call {
        name: "nn_prefs_get".into(),
        profile: String::new(),
        args: serde_json::json!({ "name": "browser.enable_spellchecking" }),
    };
    call(
        &native,
        ask,
        Box::new(|answer| {
            eprintln!("bay: nn_prefs_get answered {answer}");
            std::process::exit(if answer.get("error").is_some() { 1 } else { 0 });
        }),
    );
}

/// A store window on screen: its Chrome-hosted window and the GPUI view drawn in it.
struct Open {
    chrome: ChromeWindow,
    handle: WindowHandle<BrowserWindow>,
}

/// A tab's page view, and GPUI's element for it.
pub struct Live {
    page: PageView,
    pub native: NativeView,
    token: u64,
}

impl Live {
    pub fn page(&self) -> &PageView {
        &self.page
    }
}

pub struct Shell {
    pub store: Browser,
    windows: Windows,
    pages: Pages,
    saver: Option<Saver>,
    harness: Option<bay_dev::Harness>,
    open: HashMap<String, Open>,
    live: HashMap<String, Live>,
    tokens: HashMap<u64, String>,
    next_token: u64,
    menu: MenuBar,
    pub engine: crate::engine::EngineLink,
    /// The tab a window's last plain or ⌘ click was on, for ⇧'s range (sidebar/actions.ts anchors).
    pub anchors: HashMap<String, String>,
    /// A window ⌘. gave the sidebar to, for it to take the keyboard.
    pub focus_sidebar_request: Option<String>,
    /// A row a menu asked to rename, for its window to start: (window, row key).
    pub rename_request: Option<(String, String)>,
    /// The space panel a window shows: (window, space, at its look); an empty space makes a new one.
    pub edit_space: Option<(String, String, bool)>,
    /// The windows whose traffic lights sit on the top strip's middle.
    lights_on_strip: std::collections::HashSet<String>,
    /// The app is quitting: the session is saved, and what closes now stays in it.
    quitting: bool,
    sync_due: bool,
}

impl Shell {
    fn new(sender: UnboundedSender<Inbound>) -> Self {
        let data = std::env::var_os("BAY_DATA_DIR").map(PathBuf::from);
        let mut store = Browser::new(bay_state::store::resolve_typed);
        if let Some(dir) = &data
            && let Err(error) = store.launch(&DataDir::new(dir), false)
        {
            eprintln!("bay: the saved session couldn't be read: {error}");
        }
        Self {
            store,
            windows: Windows::default(),
            pages: Pages::default(),
            saver: data.as_ref().map(|dir| Saver::new(DataDir::new(dir))),
            harness: data.map(bay_dev::Harness::new),
            open: HashMap::new(),
            live: HashMap::new(),
            tokens: HashMap::new(),
            next_token: 1,
            engine: crate::engine::EngineLink::new(sender.clone()),
            anchors: HashMap::new(),
            rename_request: None,
            focus_sidebar_request: None,
            edit_space: None,
            lights_on_strip: Default::default(),
            menu: MenuBar::new(sender),
            quitting: false,
            sync_due: false,
        }
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if self.store.windows.is_empty() {
            self.store.create_window(CreateWindow::default());
        }
        set_appearance(self.store.settings.str("appearance").unwrap_or("auto"));
        self.menu.install(&self.store);
        self.sync(cx);
    }

    /// The store changed: the windows and pages follow once the current update is over (a window's own event handler
    /// may be running, and its pages are made in it).
    pub fn changed(&mut self, cx: &mut Context<Self>) {
        if self.sync_due {
            return;
        }
        self.sync_due = true;
        let shell = cx.entity();
        cx.defer(move |cx| shell.update(cx, |shell, cx| shell.sync(cx)));
    }

    /// The page view of the tab, if it has one.
    pub fn live(&self, tab_id: &str) -> Option<&Live> {
        self.live.get(tab_id)
    }

    /// The tab's page is in its own full screen (a video's).
    pub fn pages_fullscreen(&self, tab_id: &str) -> bool {
        self.pages.facts(tab_id).fullscreen
    }

    /// Put Tab to Sleep: its page leaves memory, its tab stays (lib/tabLifecycle.ts sleep).
    pub fn put_to_sleep(&mut self, tab_id: &str) {
        if let Some(live) = self.live.get(tab_id) {
            live.page.discard(true);
        }
    }

    /// Where queued work goes (the app's inbound queue).
    pub fn queue(&self) -> UnboundedSender<Inbound> {
        self.menu.sender()
    }

    /// One of the shown page's own commands ("savePage", "systemPrint", "caretBrowsing").
    pub fn page_run(&self, window_id: &str, name: &str) {
        if let Some(live) = self.shown_page(window_id) {
            live.page.run_page_command(name);
        }
    }

    pub fn page_dev_tools(&self, window_id: &str, panel: Option<&str>) {
        if let Some(live) = self.shown_page(window_id) {
            live.page.dev_tools(panel);
        }
    }

    pub fn toggle_keep_on_top(&self, window_id: &str) {
        if let Some(open) = self.open.get(window_id) {
            open.chrome.toggle_on_top();
        }
    }

    /// What the tab's page says of itself (the link under the pointer, a crash…).
    pub fn page_facts(&self, tab_id: &str) -> bay_runtime::PageFacts {
        self.pages.facts(tab_id)
    }

    pub fn page_facts_mut(&mut self, tab_id: &str) -> &mut bay_runtime::PageFacts {
        self.pages.facts_mut(tab_id)
    }

    /// A page command on the tab's page: "back", "forward", "reload", "reloadIgnoringCache", "stop", "focus"…
    pub fn tab_command(&self, tab_id: &str, command: &str) {
        if let Some(live) = self.live.get(tab_id) {
            live.page.command(command);
        }
    }

    /// Visit Anyway on the tab's blocked page: allowed for this run, then loaded again.
    pub fn allow_blocked_page(&mut self, tab_id: &str) {
        let Some(url) = self.pages.facts(tab_id).blocked_page else {
            return;
        };
        let host = bay_core::input::url::parse_url(&url).map_or(url, |p| p.host);
        self.pages.facts_mut(tab_id).blocked_page = None;
        // The reload waits for the blocker to take the change: the sender queues it as a menu command.
        let to = self.menu.sender();
        let tab = tab_id.to_owned();
        shell::allow_blocked_page(&host, false, move |error| match error {
            Some(error) => eprintln!("bay: the page couldn't be allowed: {error}"),
            None => {
                let _ = to.unbounded_send(Inbound::Menu(format!("reloadTab|{tab}")));
            }
        });
    }

    /// Runs a page command ("back", "reload"…) on the window's shown tab.
    pub fn page_command(&self, window_id: &str, command: &str) {
        if let Some(live) = self.shown_page(window_id) {
            live.page.command(command);
        }
    }

    pub fn page_zoom(&self, window_id: &str, direction: i32) {
        if let Some(live) = self.shown_page(window_id) {
            live.page.zoom(direction);
        }
    }

    /// The page view of the window's shown tab.
    fn shown_page(&self, window_id: &str) -> Option<&Live> {
        self.store
            .active_tab_id(window_id, None)
            .and_then(|id| self.live.get(&id))
    }

    /// Makes the windows and pages the store's, now.
    fn sync(&mut self, cx: &mut Context<Self>) {
        self.sync_due = false;
        // What the store asks of the app itself waits for the parts that do it (settings, downloads, private data).
        let effects = self.store.take_effects();
        for effect in self.engine.dispatch(effects) {
            self.app_effect(effect);
        }
        self.engine.follow_profiles(&self.store);
        let mut closes = Vec::new();
        let mut opens: Vec<Pending> = Vec::new();
        for op in self.windows.plan(&self.store) {
            let pending =
                |id: &str, opens: &mut Vec<Pending>| opens.iter_mut().position(|p| p.spec.id == id);
            match op {
                WindowOp::Open(spec) => opens.push(Pending {
                    spec,
                    profile: None,
                }),
                WindowOp::Close { id } => closes.push(id),
                WindowOp::Title { id, title } => {
                    if let Some(open) = self.open.get(&id) {
                        open.chrome.set_title(&title);
                    } else if let Some(at) = pending(&id, &mut opens) {
                        opens[at].spec.title = title;
                    }
                }
                WindowOp::Profile {
                    id,
                    profile,
                    neighbours,
                } => {
                    if let Some(open) = self.open.get(&id) {
                        open.chrome.set_profile(&profile, &neighbours);
                    } else if let Some(at) = pending(&id, &mut opens) {
                        opens[at].profile = Some((profile, neighbours));
                    }
                }
                WindowOp::Focus { id } => {
                    if let Some(open) = self.open.get(&id) {
                        open.chrome.focus();
                    } else if let Some(at) = pending(&id, &mut opens) {
                        opens[at].spec.focus = true;
                    }
                }
            }
        }
        // GPUI draws a new window's first frame as it opens it, from the shell: that waits for this update to end.
        if !opens.is_empty() {
            let shell = cx.entity();
            cx.defer(move |cx| {
                for pending in opens {
                    open_window(&shell, pending, cx);
                }
            });
        }
        // Pages leaving a closing window are handed off before it goes.
        let ready = |id: &str| self.open.contains_key(id);
        let ops = self.pages.plan(&self.store, self.quitting, &ready);
        for op in ops {
            self.page_op(op, cx);
        }
        for id in closes {
            if let Some(open) = self.open.remove(&id) {
                let _ = open
                    .handle
                    .update(cx, |_, window, _| window.remove_window());
                open.chrome.close();
            }
        }
        self.show_pages();
        self.place_lights();
        self.menu.refresh(&self.store);
        if !self.quitting
            && let Some(saver) = &mut self.saver
        {
            saver.changed(&self.store);
        }
        cx.notify();
    }

    fn page_op(&mut self, op: PageOp, cx: &mut Context<Self>) {
        match op {
            PageOp::Create(spec) => self.create_page(spec, cx),
            PageOp::Remove {
                tab_id, hand_off, ..
            } => {
                if hand_off {
                    shell::prepare_transfer(&tab_id);
                }
                if let Some(live) = self.live.remove(&tab_id) {
                    self.tokens.remove(&live.token);
                }
            }
            PageOp::Load {
                tab_id,
                url,
                user_initiated,
            } => {
                if let Some(live) = self.live.get(&tab_id) {
                    live.page.load(&url, user_initiated);
                }
            }
            PageOp::SetMuted { tab_id, muted } => {
                if let Some(live) = self.live.get(&tab_id) {
                    live.page.set_muted(muted);
                }
            }
            PageOp::SetPeekLinks { tab_id, peek_links } => {
                if let Some(live) = self.live.get(&tab_id) {
                    live.page.set_peek_links(peek_links);
                }
            }
            PageOp::Release { tab_id } => shell::release_transfer(&tab_id),
        }
    }

    fn create_page(&mut self, spec: PageSpec, cx: &mut Context<Self>) {
        let Some(open) = self.open.get(&spec.window_id) else {
            eprintln!(
                "bay: no window {} for the page of {}",
                spec.window_id, spec.tab_id
            );
            return;
        };
        let token = self.next_token;
        self.next_token += 1;
        let page = PageView::new(
            token,
            &spec.profile,
            spec.url.as_deref(),
            spec.adopt_id.as_deref(),
            &spec.tab_id,
            spec.peek_links,
        );
        let Some(page) = page else {
            eprintln!("bay: the engine made no page for {}", spec.tab_id);
            return;
        };
        let view = page.view();
        // SAFETY: a fresh NNCoreWebView in no hierarchy, on the main thread; GPUI owns its frame and order from here on.
        let native = open.handle.update(cx, |_, window, cx| unsafe {
            NativeView::new(view, window, cx)
        });
        match native {
            Ok(Ok(native)) => {
                // Sites without a background of their own expect white (TabPageCard keeps the engine's canvas).
                native.set_background(rgb(0xffffff), cx);
                self.tokens.insert(token, spec.tab_id.clone());
                self.live.insert(
                    spec.tab_id,
                    Live {
                        page,
                        native,
                        token,
                    },
                );
            }
            Ok(Err(error)) => eprintln!("bay: the page view can't be shown: {error:#}"),
            Err(error) => eprintln!("bay: the page's window is gone: {error:#}"),
        }
    }

    /// What the store asks of the app itself (store Effect): the new tab panel an address opens; the rest wait for
    /// the parts that do them (settings pages, downloads, WebKit's private sessions).
    fn app_effect(&mut self, effect: bay_state::store::Effect) {
        use bay_state::store::Effect;
        match effect {
            Effect::OpenAppUrl { url, window_id }
                if url.trim_end_matches('/').ends_with("newtab") =>
            {
                self.store.open_new_tab_panel(&window_id, None);
            }
            other => log_unhandled(&other),
        }
    }

    /// Windows with tabs on top centre their traffic lights on the strip's middle (TopTabStrip's setTrafficLightsCenter).
    fn place_lights(&mut self) {
        for (id, open) in &self.open {
            let top = self.store.windows.get(id).is_some_and(|w| {
                w.tab_layout
                    .as_deref()
                    .or(self.store.settings.str("tabLayout"))
                    == Some("top")
                    && !w.is_small()
            });
            if top == self.lights_on_strip.contains(id) {
                continue;
            }
            if top {
                self.lights_on_strip.insert(id.clone());
                open.chrome
                    .set_lights_center(Some(crate::tab_strip::LIGHTS_CENTER));
            } else {
                self.lights_on_strip.remove(id);
                open.chrome.set_lights_center(None);
            }
        }
        self.lights_on_strip.retain(|id| self.open.contains_key(id));
    }

    /// The tabs each window shows (its tab, its split's panes, its peek) are told they're seen; the rest aren't.
    fn show_pages(&self) {
        let shown: HashSet<String> = self
            .store
            .windows
            .keys()
            .flat_map(|id| self.shown_tabs(id))
            .collect();
        for (tab_id, live) in &self.live {
            live.page.set_visible(shown.contains(tab_id));
        }
    }

    /// The window's shown tabs: its tab, or its split's panes, and the peek over it.
    pub fn shown_tabs(&self, window_id: &str) -> Vec<String> {
        let Some(active) = self.store.active_tab_id(window_id, None) else {
            return Vec::new();
        };
        let mut shown = match self.store.split_of(&active) {
            Some(split) => split.tab_ids.clone(),
            None => vec![active],
        };
        shown.extend(self.store.shown_peek(window_id).map(|p| p.tab_id.clone()));
        shown
    }

    fn inbound(&mut self, event: Inbound, cx: &mut Context<Self>) {
        match event {
            Inbound::Window(event) => self.window_event(event, cx),
            Inbound::Page { token, name, json } => {
                let Some(tab_id) = self.tokens.get(&token).cloned() else {
                    return;
                };
                let payload = serde_json::from_str(&json).unwrap_or_default();
                let event = PageEvent::parse(&name, &payload);
                // A new page can drop the mute it was made with before its first load.
                if matches!(
                    event,
                    PageEvent::Ready { .. } | PageEvent::Media { muted: false, .. }
                ) && self.store.tabs.get(&tab_id).is_some_and(|t| t.muted)
                    && let Some(live) = self.live.get(&tab_id)
                {
                    live.page.set_muted(true);
                }
                if let PageEvent::Command { command, .. } = &event
                    && command == "escape"
                {
                    self.escape_in_page(&tab_id);
                }
                self.pages
                    .apply(&mut self.store, &tab_id, event, self.quitting);
            }
            Inbound::Menu(id) => crate::commands::run(self, &id, cx),
            Inbound::Engine(event) => self.engine.event(&mut self.store, event),
            Inbound::Answer(answer) => self.engine.answered(&mut self.store, answer),
            Inbound::App(AppEvent::Quit) => self.quit(),
            Inbound::App(AppEvent::Reopen) => {
                if self.store.windows.is_empty() {
                    self.store.create_window(CreateWindow::default());
                }
            }
        }
        self.changed(cx);
    }

    /// Esc the page left alone (TabWebView's escape): it closes the peek over the page, else Find on it.
    fn escape_in_page(&mut self, tab_id: &str) {
        let Some(window_id) = self.store.tabs.get(tab_id).map(|t| t.window_id.clone()) else {
            return;
        };
        if self.store.shown_peek(&window_id).is_some() {
            self.store.close_peek(&window_id);
        } else if self.store.find.get(tab_id).is_some_and(|f| f.open) {
            self.store.set_find(tab_id, |find| {
                find.open = false;
                find.count = None;
                find.active = 0;
            });
            if let Some(live) = self.live.get(tab_id) {
                live.page.stop_finding(false);
            }
        }
    }

    fn window_event(&mut self, event: WindowEvent, cx: &mut Context<Self>) {
        let id = event.window_id;
        match event.kind {
            WindowEventKind::Focus => self.windows.focused(&mut self.store, &id),
            WindowEventKind::Frame => self.windows.moved(&mut self.store, &id, event.frame),
            WindowEventKind::Close => {
                // Its pages close with it (the store unloads its tabs); its GPUI window goes now.
                if let Some(open) = self.open.remove(&id) {
                    let _ = open
                        .handle
                        .update(cx, |_, window, _| window.remove_window());
                }
                self.windows.closed(&mut self.store, &id, self.quitting);
            }
            // The window's own full screen changes nothing in the store.
            WindowEventKind::FullscreenEntered | WindowEventKind::FullscreenExited => {}
        }
    }

    /// Saves the session, then lets the quit go on: windows and pages that close from now on stay in it.
    fn quit(&mut self) {
        self.quitting = true;
        if let Some(saver) = &mut self.saver
            && let Err(error) = saver.flush(&self.store)
        {
            eprintln!("bay: the session couldn't be saved: {error}");
        }
        engine::reply_terminate(true);
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        let mut keys: Vec<String> = Vec::new();
        let queue = self.queue();
        if let Some(harness) = &mut self.harness {
            // The app's own: `{"app": "keys", "keys": ["w", "down", "cmd-enter"]}` types into the focused window, through
            // its key bindings and text fields, as the keyboard does (and never into another app).
            changed = harness.poll_with(&mut self.store, |command| {
                match command.get("app").and_then(|v| v.as_str())? {
                    "keys" => {
                        keys = command
                            .get("keys")
                            .and_then(|k| k.as_array())
                            .map(|k| {
                                k.iter()
                                    .filter_map(|v| v.as_str().map(str::to_owned))
                                    .collect()
                            })
                            .unwrap_or_default();
                        Some(Ok(serde_json::json!(keys.len())))
                    }
                    // A menu item chosen, as a click on it is.
                    "menu" => {
                        let id = command
                            .get("id")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .to_owned();
                        Some(
                            queue
                                .unbounded_send(Inbound::Menu(id))
                                .map(|_| serde_json::Value::Null)
                                .map_err(|e| e.to_string()),
                        )
                    }
                    other => Some(Err(format!("no app command called {other}"))),
                }
            });
        }
        if !keys.is_empty() {
            let target = self
                .store
                .ui
                .focused_window_id
                .clone()
                .and_then(|id| self.open.get(&id))
                .map(|o| o.handle);
            if let Some(handle) = target {
                let typed = std::mem::take(&mut keys);
                cx.defer(move |cx| {
                    // Not handle.update: that holds the window's view, which the keys' own handlers update.
                    let _ = cx.update_window(handle.into(), move |_, window, cx| {
                        for key in &typed {
                            let parsed =
                                gpui::Keystroke::parse_with_os(key, gpui::OperatingSystem::Mac)
                                    .ok();
                            if let Some(keystroke) = parsed {
                                window.dispatch_keystroke(keystroke, cx);
                            }
                        }
                    });
                });
            }
        }
        self.engine.flush();
        if !self.quitting
            && let Some(saver) = &mut self.saver
            && let Err(error) = saver.tick(&self.store)
        {
            eprintln!("bay: the session couldn't be saved: {error}");
        }
        if changed {
            self.changed(cx);
        }
    }
}

fn log_unhandled(effect: &bay_state::store::Effect) {
    eprintln!("bay: not handled yet: {effect:?}");
}

/// A window to open once the shell's update is over, with the profiles to show in it.
struct Pending {
    spec: WindowSpec,
    profile: Option<(String, Vec<String>)>,
}

/// Opens the window outside the shell's update (GPUI draws its first frame, which reads the shell), then hands it to the
/// shell, which makes its pages.
fn open_window(shell: &Entity<Shell>, pending: Pending, cx: &mut App) {
    let Pending { spec, profile } = pending;
    let Some(chrome) = ChromeWindow::make(&spec.id, &spec.profile, spec.incognito, spec.small)
    else {
        eprintln!("bay: the engine made no window for {}", spec.id);
        return;
    };
    chrome.place(spec.frame, spec.small.then_some(spec.small_size));
    chrome.set_title(&spec.title);
    if let Some((profile, neighbours)) = &profile {
        chrome.set_profile(profile, neighbours);
    }
    // SAFETY: the live window's own NSWindow and the root view embedded in it, on the main thread.
    let host = unsafe { ExternalWindowHandle::new(chrome.ns_window(), chrome.root_view()) };
    let options = WindowOptions {
        host_window: Some(host),
        ..WindowOptions::default()
    };
    let id = spec.id.clone();
    let view_shell = shell.clone();
    let handle = cx.open_window(options, |window, cx| {
        cx.new(|cx| BrowserWindow::new(view_shell, id, window, cx))
    });
    let handle = match handle {
        Ok(handle) => handle,
        Err(error) => {
            eprintln!("bay: GPUI couldn't draw in the engine's window: {error:#}");
            return;
        }
    };
    if !engine::route_ns_window(chrome.ns_window(), GpuiRoutes) {
        eprintln!("bay: the window's input couldn't be routed to GPUI");
    }
    chrome.show(spec.focus);
    shell.update(cx, |shell, cx| {
        if shell.store.windows.contains_key(&spec.id) {
            shell.open.insert(spec.id, Open { chrome, handle });
        } else {
            // The store closed it meanwhile.
            let _ = handle.update(cx, |_, window, _| window.remove_window());
            chrome.close();
        }
        shell.changed(cx);
    });
}

/// The app's appearance, from the setting ("auto", "light", "dark").
pub fn set_appearance(mode: &str) {
    shell::set_appearance(mode);
}

/// Where a shell change goes from a window: the window's own handlers call this, then the windows and pages follow.
pub fn update_store(shell: &Entity<Shell>, cx: &mut App, change: impl FnOnce(&mut Browser)) {
    shell.update(cx, |shell, cx| {
        change(&mut shell.store);
        shell.changed(cx);
    });
}
