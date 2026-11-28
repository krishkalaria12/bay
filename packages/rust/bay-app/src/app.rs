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
            menu: MenuBar::new(sender),
            quitting: false,
            sync_due: false,
        }
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if self.store.windows.is_empty() {
            self.store.create_window(CreateWindow::default());
        }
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
        let _ = self.store.take_effects();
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
                self.pages
                    .apply(&mut self.store, &tab_id, event, self.quitting);
            }
            Inbound::Menu(id) => crate::commands::run(self, &id),
            Inbound::App(AppEvent::Quit) => self.quit(),
            Inbound::App(AppEvent::Reopen) => {
                if self.store.windows.is_empty() {
                    self.store.create_window(CreateWindow::default());
                }
            }
        }
        self.changed(cx);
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
        if let Some(harness) = &mut self.harness {
            changed = harness.poll(&mut self.store);
        }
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

/// Where a shell change goes from a window: the window's own handlers call this, then the windows and pages follow.
pub fn update_store(shell: &Entity<Shell>, cx: &mut App, change: impl FnOnce(&mut Browser)) {
    shell.update(cx, |shell, cx| {
        change(&mut shell.store);
        shell.changed(cx);
    });
}
