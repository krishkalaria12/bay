//! The app: one store (bay-state), the windows and pages that show it (bay-runtime's plans, run on NNCore's Chrome-hosted
//! windows and NNCoreWebView pages), and what they report back. Everything runs on the main thread inside Chromium's
//! loop; the engine's and AppKit's reports are queued and handled on the next turn, so none runs inside a GPUI update.

pub(crate) mod markdown;
mod media_host;
mod portal;
mod resources;
use resources::SleepRequest;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use bay_engine::host::{AppEvent, WindowEvent, WindowEventKind};
use bay_runtime::saver::LaunchProblem;
use bay_runtime::{PageEvent, PageOp, PageSpec, Pages, Saver, WindowOp, WindowSpec, Windows};
use bay_state::store::CreateWindow;
use bay_state::{Browser, DataDir};
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{App, AppContext, ApplicationHandle, Context, Entity, NativeView, WindowHandle};

use crate::menu_bar::MenuBar;
use crate::platform as host;
use crate::platform::shell::{self, ChromeWindow, PageView};
use crate::window::BrowserWindow;

/// What reaches the app from outside GPUI: queued, then handled one at a time.
/// Where a window's traffic lights are: their mode, their centre from the window's top-left (none: AppKit's place), and
/// the colour behind them in the hover mode.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lights {
    pub mode: shell::LightsMode,
    pub opacity: f32,
    pub center: Option<(f64, f64)>,
    pub color: [f32; 4],
}

/// A swipe across a page toward Back or Forward (SwipeOverlay.tsx): how far it's gone, and whether letting go now goes.
/// Held past a step for a moment, its history list shows: up and down pick a page, and letting go goes there.
#[derive(Clone, Debug, PartialEq)]
pub struct NavSwipe {
    pub back: bool,
    pub distance: f64,
    pub confirmed: bool,
    pub dy: f64,
    /// The history list, the row picked, and the vertical travel when it showed.
    pub list: Option<(Vec<bay_runtime::history::HistoryItem>, usize, f64)>,
    entries: Vec<bay_runtime::history::Entry>,
    /// Bumped with each step: a pause that outlasts it shows the list.
    generation: u64,
    /// Its springs and fades; once let go it stays until it has faded.
    pub capsule: bay_runtime::motion::Capsule,
}

impl NavSwipe {
    fn new(back: bool, dy: f64) -> Self {
        Self {
            back,
            distance: 0.,
            confirmed: false,
            dy,
            list: None,
            entries: Vec::new(),
            generation: 0,
            capsule: Default::default(),
        }
    }
}

/// How far a swipe goes before letting go navigates (SWIPE_UNIT).
pub const SWIPE_UNIT: f64 = bay_runtime::history::SWIPE_UNIT;
/// A confirmed swipe held this long shows its history list (SWIPE_LIST_IDLE_MS).
const SWIPE_LIST_IDLE: std::time::Duration = std::time::Duration::from_millis(300);

pub enum Inbound {
    Window(WindowEvent),
    TabStrip(serde_json::Value),
    Switcher(String),
    Markdown(markdown::Event),
    SleepChecked {
        request: SleepRequest,
        reason: Option<String>,
    },
    RecoveryDrawn {
        token: u64,
        epoch: u64,
    },
    Engine(bay_engine::api::Event),
    Answer(crate::engine::Answer),
    Page {
        token: u64,
        name: String,
        json: String,
    },
    Menu(String),
    #[cfg(any(
        target_os = "windows",
        target_os = "linux",
        feature = "chromium-host-tests"
    ))]
    #[cfg_attr(
        all(target_os = "macos", feature = "chromium-host-tests"),
        allow(dead_code)
    )]
    BarMenu(crate::platform::menu_bar::MenuReply),
    #[cfg(any(
        target_os = "windows",
        target_os = "linux",
        feature = "chromium-host-tests"
    ))]
    EditAction {
        window: gpui::AnyWindowHandle,
        focus: gpui::FocusId,
        selector: String,
    },
    Popup(crate::commands::PopupRequest),
    PopupChosen(crate::commands::PopupReply),
    /// A check's menu command, run with this window in front (test instances never make a window key).
    MenuIn(String, String),
    App(AppEvent),
    /// The system or another program is ending Bay (SIGTERM): save, then let go of this.
    #[cfg(unix)]
    Terminated(bay_runtime::termination::Saving),
    /// The page's history for Back's or Forward's list.
    HistoryMenu {
        request: HistoryPopup,
        tab_id: String,
        back: bool,
        json: Option<String>,
    },
    ToolbarHistory(crate::toolbar_actions::HistoryReply),
    /// The page's history for a held swipe's list.
    SwipeList {
        tab_id: String,
        generation: u64,
        json: Option<String>,
    },
    /// An entry chosen from Back's or Forward's list.
    History {
        origin: gpui::AnyWindowHandle,
        window_id: String,
        space_id: String,
        tab_id: String,
        step: bay_runtime::history::HistoryStep,
    },
    /// The engine's answer for a capture.
    Capture(crate::capture::Reply),
    /// The engine's answer for media, and its cast reports.
    Media(crate::media::Reply),
}

/// A history request keeps the exact parent from the triggering interaction through page/icon reads.
pub struct HistoryPopup {
    parent: crate::platform::menus::MenuParent,
    origin: gpui::AnyWindowHandle,
    /// The window whose Back/Forward button asked: a shared space's tab can be listed in a window its page isn't in.
    window_id: String,
    /// The tab's space when the list was asked for; a move to another space drops the stale choice.
    space_id: String,
}

impl HistoryPopup {
    /// The asking window still exists as the same GPUI window and the tab hasn't been closed or moved to another space.
    fn still_applies(&self, shell: &Shell, tab_id: &str) -> bool {
        shell.window_handle(&self.window_id) == Some(self.origin)
            && shell
                .store
                .tabs
                .get(tab_id)
                .is_some_and(|tab| tab.space_id == self.space_id)
    }
}

/// The most page reports taken in one update, so a flood can't hold the app's other work back.
const BURST: usize = 256;

thread_local! {
    /// GPUI lives inside Chromium's loop: its handle stays for the app's life.
    static APP: RefCell<Option<ApplicationHandle>> = const { RefCell::new(None) };
    /// Wakes the shell's tick before its sleep is over, once per sleep.
    static KICK: RefCell<Option<UnboundedSender<()>>> = const { RefCell::new(None) };
    static KICKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The shell's tick runs at once: work it does (icons to ask for, a save to time) was just queued.
pub fn kick_tick() {
    if KICKED.replace(true) {
        return;
    }
    KICK.with_borrow(|kick| {
        if let Some(kick) = kick {
            let _ = kick.unbounded_send(());
        }
    });
}

#[cfg(target_os = "macos")]
pub fn run(args: impl IntoIterator<Item = String>) -> i32 {
    crate::diagnostics::start_clock();
    use_dev_data_dir();
    // Chromium starts watching downloads during launch. A rebuilt ad hoc app
    // would otherwise ask for access to the user's Downloads folder again.
    if option_env!("BAY_DISTRIBUTION") != Some("1")
        && let Some(dir) = std::env::var_os("BAY_DATA_DIR").filter(|dir| !dir.is_empty())
        && std::env::var_os("BAY_DOWNLOADS_DIR").is_none()
    {
        let downloads = std::path::PathBuf::from(dir).join("Downloads");
        std::fs::create_dir_all(&downloads).ok();
        // SAFETY: still single-threaded, before renderer and Chromium startup.
        unsafe { std::env::set_var("BAY_DOWNLOADS_DIR", downloads) };
    }
    crate::host_hooks::install_hooks();
    let _ = std::thread::Builder::new()
        .name("bay-metal-prewarm".into())
        .spawn(|| {
            host::prewarm_renderer();
            prewarm_ui_resources();
        });
    host::run(args, launch)
}

/// The host glue refuses a development build without a scratch data folder (BAY_DATA_DIR), so the installed Bay's data
/// is never opened by an unsigned build. One started from Finder or a test tool gets its own folder under Application
/// Support, apart from the installed app's.
/// Whether the app picked its data folder itself (no BAY_DATA_DIR given): not a test instance (cli::installer).
pub static DATA_DIR_CHOSEN: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Documents use the installed identity only in an explicitly built distribution binary.
pub fn data_dir() -> Option<DataDir> {
    host::data_dir()
}

#[cfg(target_os = "macos")]
fn use_dev_data_dir() {
    if std::env::var_os("BAY_DATA_DIR").is_some_and(|dir| !dir.is_empty()) {
        return;
    }
    if option_env!("BAY_DISTRIBUTION") == Some("1") {
        // NNCore still requires a team signature before opening the installed profile.
        DATA_DIR_CHOSEN.store(true, std::sync::atomic::Ordering::Relaxed);
        return;
    }
    let Some(dir) = host::development_data_dir() else {
        return;
    };
    if std::fs::create_dir_all(&dir).is_ok() {
        // SAFETY: the process is still single-threaded; Chromium hasn't started.
        unsafe { std::env::set_var("BAY_DATA_DIR", &dir) };
        DATA_DIR_CHOSEN.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

pub(crate) fn launch() {
    crate::diagnostics::start_clock();
    // BAY_SPIKE_ENGINE_CHECK=1: one engine service call, its answer printed, then quit (the engine interface's check).
    if std::env::var_os("BAY_SPIKE_ENGINE_CHECK").is_some_and(|value| value == "1") {
        return check_engine();
    }
    let app = host::application().run_embedded(|cx| {
        bay_widgets::text_input::bind_keys(cx);
        cx.set_hover_fade(Duration::from_secs_f64(bay_theme::design::motion::HOVER));
        crate::platform::a11y::start(cx);
        crate::platform::caption::set_button_observer(|_| {
            crate::diagnostics::hit("window_caption_clicks");
        });
        crate::platform::caption::start(cx);
        crate::import::native::start(cx);
        crate::window::bind_keys(cx);
        crate::ask::bind_keys(cx);
        let (sender, mut inbound) = unbounded::<Inbound>();
        let shell = cx.new(|_| Shell::new(sender.clone()));
        bay_host::install(crate::host::host(&shell), cx);
        #[cfg(any(
            target_os = "windows",
            target_os = "linux",
            feature = "chromium-host-tests"
        ))]
        {
            let edit_sender = sender.clone();
            crate::platform::chromium::set_edit_handler(move |window, focus, selector| {
                let _ = edit_sender.unbounded_send(Inbound::EditAction {
                    window,
                    focus,
                    selector,
                });
            });
        }
        let startup_links = listen(&sender);
        #[cfg(unix)]
        save_on_termination(sender.clone(), cx);
        start_refresh_channel(cx);
        prewarm_text_system(cx);
        let link_only_startup = shell.update(cx, |shell, cx| shell.start(startup_links, cx));
        crate::new_tab::start(cx);
        crate::chrome_tabs::start(&shell, cx);
        crate::page_engines::start(&shell, cx);
        // Defer non-critical subsystems (disk reads, Swift service registration, Sparkle,
        // extensions, plugins, IOKit power query, menu bar build) until just after the first
        // window is on screen and the restored tab has started painting.
        cx.spawn({
            let shell = shell.clone();
            async move |cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(60))
                    .await;
                cx.update(|cx| {
                    shell.update(cx, |shell, cx| {
                        shell.finish_deferred_start(link_only_startup, cx)
                    });
                    crate::library::start(cx);
                    crate::live::start(&crate::live_host::host(&shell), cx);
                    crate::extensions::start(
                        std::rc::Rc::new(crate::host::ShellHost(shell.clone())),
                        cx,
                    );
                    crate::site::start(&shell, cx);
                    crate::sharing::folders::start(&crate::library_host::host(&shell), cx);
                    crate::prompts::start(&shell, cx);
                    crate::window::start_switcher_capture(&shell, cx);
                    crate::cli::start(&shell, cx);
                    crate::desktop::start(&shell, cx);
                    crate::kill_switches::start(&shell, cx);
                    crate::plugin_host::start(&shell, crate::live::refresh_source, cx);
                    crate::tidy::start(&shell);
                    crate::sync::start(&shell, cx);
                    crate::updates::start(&shell, cx);
                });
            }
        })
        .detach();
        cx.spawn({
            let shell = shell.clone();
            async move |cx| {
                let mut next = None;
                loop {
                    let event = match next.take() {
                        Some(event) => event,
                        None => match inbound.next().await {
                            Some(event) => event,
                            None => break,
                        },
                    };
                    // The page and strip reports queued behind it join it: the windows and pages follow once for the burst.
                    next = shell.update(cx, |shell, cx| {
                        shell.inbound(event, cx);
                        for _ in 0..BURST {
                            match inbound.try_recv() {
                                Ok(report @ (Inbound::Page { .. } | Inbound::TabStrip(_))) => {
                                    shell.inbound(report, cx);
                                }
                                Ok(other) => return Some(other),
                                Err(_) => return None,
                            }
                        }
                        None
                    });
                }
            }
        })
        .detach();
        // A scratch profile accepts dev requests even when no tool is driving it.
        // Wake on writes instead of polling the data folder four times a second.
        let (kick, mut kicked) = unbounded::<()>();
        #[cfg(target_os = "macos")]
        let watch = shell.read(cx).harness.as_ref().and_then(|harness| {
            let wake = kick.clone();
            bay_runtime::cli::watch::Watch::file(harness.dir().join(bay_dev::REQUEST), move || {
                let _ = wake.unbounded_send(());
            })
        });
        KICK.with_borrow_mut(|slot| *slot = Some(kick));
        cx.spawn(async move |cx| {
            loop {
                #[cfg(target_os = "macos")]
                let watching = watch.is_some();
                #[cfg(not(target_os = "macos"))]
                let watching = false;
                let wait = shell.read_with(cx, |shell, cx| shell.tick_wait(cx, watching));
                let timer = cx.background_executor().timer(wait);
                futures::future::select(timer, kicked.next()).await;
                while kicked.try_recv().is_ok() {}
                KICKED.set(false);
                shell.update(cx, |shell, cx| shell.tick(cx));
            }
        })
        .detach();
    });
    APP.with_borrow_mut(|slot| *slot = Some(app));
}

/// SIGTERM ends Bay without a quit, so it saves first. It joins the queue behind the changes already reported.
#[cfg(unix)]
fn save_on_termination(queue: UnboundedSender<Inbound>, cx: &mut App) {
    use bay_runtime::termination;
    let (to, mut terminated) = unbounded();
    let watching = termination::watch(termination::DEADLINE, move |saving| {
        let _ = to.unbounded_send(saving);
    });
    if let Err(error) = watching {
        eprintln!("bay: changes won't be saved if Bay is terminated: {error}");
        return;
    }
    cx.spawn(async move |_| {
        if let Some(saving) = terminated.next().await {
            let _ = queue.unbounded_send(Inbound::Terminated(saving));
        }
    })
    .detach();
}

/// The engine's and AppKit's reports, queued.
fn listen(sender: &UnboundedSender<Inbound>) -> Vec<(Vec<String>, Option<String>)> {
    let to = sender.clone();
    shell::on_window_event(move |event| {
        let _ = to.unbounded_send(Inbound::Window(event));
    });
    let to = sender.clone();
    shell::on_page_event(move |token, name, json| {
        // chrome_tabs consumes the revisioned engine.tabStrip transaction. The
        // legacy per-view activation has no additional state for the shell.
        if name == "tabStrip" {
            return;
        }
        let _ = to.unbounded_send(Inbound::Page {
            token,
            name: name.to_owned(),
            json: json.to_owned(),
        });
    });
    let to = sender.clone();
    // The macOS bridge synchronously flushes opens it held before registration. Keep only those launch links
    // separate; later events must continue through the usual queue.
    let startup = Rc::new(RefCell::new(Some(Vec::new())));
    let pending = startup.clone();
    host::on_app_event(move |event| {
        if let AppEvent::OpenUrls { urls, source_app } = &event
            && let Some(batches) = pending.borrow_mut().as_mut()
        {
            batches.push((urls.clone(), source_app.clone()));
            return;
        }
        let _ = to.unbounded_send(Inbound::App(event));
    });
    startup.borrow_mut().take().unwrap_or_default()
}

fn check_engine() {
    use bay_engine::api::{Call, Engine, call};
    let native = host::service_engine();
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
    private_moves: Vec<host::adoption::PrivateMove>,
}

/// A tab's page view, and GPUI's element for it.
pub struct Live {
    page: PageView,
    pub native: NativeView,
    token: u64,
    /// Conservatively invalidates unsaved-input checks on every navigation report.
    sleep_epoch: u64,
    sleep_reason: Option<&'static str>,
    observer_epoch: Option<u64>,
    markdown_epoch: Option<u64>,
    recovery: bay_runtime::renderer::Recovery,
    document: bay_runtime::pages::DocumentEpoch,
    /// A neighbouring space's shown tab, painting while hidden.
    pub warm: bool,
    last_visible: std::cell::Cell<Option<bool>>,
    parked_preview: std::cell::Cell<bool>,
    last_swipe: std::cell::Cell<Option<(bool, bool, bool)>>,
}

impl Live {
    pub fn page(&self) -> &PageView {
        &self.page
    }

    /// The engine's token for the page's reports.
    pub fn token(&self) -> u64 {
        self.token
    }

    /// Identity for asynchronous answers tied to this page and navigation.
    pub(crate) fn document_stamp(&self) -> (u64, u64) {
        (self.token, self.document.epoch())
    }
}

pub struct Shell {
    pub store: Browser,
    pub(crate) sites: bay_core::input::discovery::SiteShortcuts,
    pub(crate) reading: std::sync::Arc<bay_core::reading::ReadingProgress>,
    windows: Windows,
    pages: Pages,
    pending_offers: host::adoption::PendingOffers,
    renderer_recovery: host::adoption::RendererRecovery,
    saver: Option<Saver>,
    /// Why launch couldn't load the saved session, until the person is told.
    launch_problem: Option<LaunchProblem>,
    harness: Option<bay_dev::Harness>,
    /// When the harness last answered: it's polled quickly for a while after.
    harness_at: Option<std::time::Instant>,
    open: HashMap<String, Open>,
    live: HashMap<String, Live>,
    tokens: HashMap<u64, String>,
    next_token: u64,
    pub(crate) menu: MenuBar,
    pub engine: crate::engine::EngineLink,
    /// The tab a window's last plain or ⌘ click was on, for ⇧'s range (sidebar/actions.ts anchors).
    pub anchors: HashMap<String, String>,
    /// When tabs sleep (bay_runtime::lifecycle), and when the next sweep and clean-up are due.
    pub lifecycle: bay_runtime::lifecycle::Lifecycle,
    sleep_queue: bay_runtime::lifecycle::SleepQueue,
    /// What plays, floats, is shared and is cast.
    pub media: crate::media::Media,
    /// Little Bay's shortcut, button and put-away times.
    little_bay: crate::little_bay::LittleBay,
    next_sweep: f64,
    next_clean_up: f64,
    /// The recent tabs still to reopen at launch, and when the next one does.
    reopening: (Vec<String>, f64),
    /// A window ⌃⇥ asked to show the tab switcher in, and whether it goes backward.
    pub switcher_request: Option<(String, bool)>,
    /// Window that requested the All Spaces overview.
    pub overview_request: Option<String>,
    /// A window ⌘. gave the sidebar to, for it to take the keyboard.
    pub focus_sidebar_request: Option<String>,
    /// A row a menu asked to rename, for its window to start: (window, row key).
    pub rename_request: Option<(String, String)>,
    /// The space panel a window shows: (window, space, at its look); an empty space makes a new one.
    pub edit_space: Option<(String, String, bool)>,
    /// The bookmark sheet or panel a window shows.
    pub bookmark_dialog: Option<bay_runtime::bookmark_dialog::DialogRequest>,
    /// ⇧⌘⌫: the window whose History shows Clear Browsing Data.
    pub clear_data_request: Option<String>,
    /// ⌘, or a link to a pane: Settings opens there once the shell's update is over.
    pub settings_request: Option<Option<String>>,
    /// The appearance last given to the Mac ("auto", "light" or "dark"), to follow the setting's changes.
    appearance: String,
    /// Adaptive Dark Mode's plan as the engine last heard it; None before it's first used.
    pub adaptive_dark_sent: Option<crate::adaptive_dark::Plan>,
    /// Two-finger swipes in progress across pages, by tab: their overlay.
    pub nav_swipes: HashMap<String, NavSwipe>,
    /// Windows a dragged tab opens, by id: where it was let go (screen points from the bottom-left), to grow from.
    pub grow_from: HashMap<String, (f64, f64)>,
    /// Each window's traffic lights as last sent.
    lights: HashMap<String, Lights>,
    /// The app is quitting: the session is saved, and what closes now stays in it.
    quitting: bool,
    sync_due: bool,
    menu_installed: bool,
    menu_dirty: bool,
    deferred_started: bool,
    /// Counts the store's changes: caches of what's drawn from the store are kept while it stays the same.
    revision: u64,
}

impl Shell {
    fn new(sender: UnboundedSender<Inbound>) -> Self {
        let _restore = crate::diagnostics::span("restore");
        let mut store = Browser::new(bay_state::store::resolve_typed);
        store.set_app_urls(crate::sharing::is_app_url);
        let (saver, launch_problem) =
            data_dir().map_or((None, None), |dir| Saver::launch(&mut store, dir));
        if let Some(problem) = &launch_problem {
            eprintln!("bay: the saved session couldn’t be loaded: {problem:?}");
        }
        crate::diagnostics::session_loaded(launch_problem.as_ref());
        Self {
            store,
            sites: bay_core::input::discovery::SiteShortcuts::open(
                data_dir().as_ref().map(|dir| dir.root()),
            ),
            reading: bay_core::reading::ReadingProgress::new(
                data_dir()
                    .map(|dir| dir.root().to_string_lossy().into_owned())
                    .unwrap_or_default(),
            ),
            windows: Windows::default(),
            pages: Pages::default(),
            pending_offers: Default::default(),
            renderer_recovery: Default::default(),
            saver,
            launch_problem,
            harness: std::env::var_os("BAY_DATA_DIR")
                .filter(|dir| !dir.is_empty())
                .map(bay_dev::Harness::new),
            harness_at: None,
            open: HashMap::new(),
            live: HashMap::new(),
            tokens: HashMap::new(),
            next_token: 1,
            engine: crate::engine::EngineLink::new(sender.clone()),
            anchors: HashMap::new(),
            rename_request: None,
            overview_request: None,
            focus_sidebar_request: None,
            switcher_request: None,
            lifecycle: bay_runtime::lifecycle::Lifecycle::default(),
            media: Default::default(),
            little_bay: Default::default(),
            sleep_queue: Default::default(),
            next_sweep: 0.,
            next_clean_up: 0.,
            reopening: (Vec::new(), 0.),
            edit_space: None,
            bookmark_dialog: None,
            clear_data_request: None,
            settings_request: None,
            appearance: String::new(),
            adaptive_dark_sent: None,
            lights: Default::default(),
            nav_swipes: Default::default(),
            grow_from: Default::default(),
            menu: MenuBar::new(sender),
            quitting: false,
            sync_due: false,
            menu_installed: false,
            menu_dirty: false,
            deferred_started: false,
            revision: 0,
        }
    }

    fn start(
        &mut self,
        startup_links: Vec<(Vec<String>, Option<String>)>,
        cx: &mut Context<Self>,
    ) -> bool {
        let link_only_startup =
            bay_runtime::little_bay::open_startup(&mut self.store, &startup_links);
        if !link_only_startup {
            for (urls, source_app) in startup_links {
                let _ = self
                    .queue()
                    .unbounded_send(Inbound::App(AppEvent::OpenUrls { urls, source_app }));
            }
        }
        if self.store.windows.is_empty() {
            self.store.create_window(CreateWindow::default());
        }
        let appearance = self.store.settings.str("appearance").unwrap_or("auto");
        set_appearance(appearance);
        appearance.clone_into(&mut self.appearance);
        crate::onboarding::at_launch(self.launch_window(), cx);
        let now = self.store.now();
        self.lifecycle = bay_runtime::lifecycle::Lifecycle::new(now);
        self.next_sweep = now + bay_runtime::lifecycle::SWEEP_EVERY_MS;
        self.next_clean_up = now + bay_runtime::lifecycle::CLEAN_UP_EVERY_MS;
        let recent = self.lifecycle.recent_to_reload(&self.store, now);
        self.reopening = (recent, now + 3000.);
        self.sync(cx);
        link_only_startup
    }

    fn finish_deferred_start(&mut self, link_only_startup: bool, cx: &mut Context<Self>) {
        if self.deferred_started || self.quitting {
            return;
        }
        self.deferred_started = true;
        self.tell_launch_problem(cx);
        crate::telemetry::start(link_only_startup);
        crate::settings::restore_app_icon();
        let (memory, low_power, on_battery) = host::system_state();
        self.lifecycle.system.physical_memory = memory;
        self.lifecycle.system.low_power = low_power;
        self.lifecycle.system.on_battery = on_battery;
        crate::diagnostics::context(&self.store, self.lifecycle.system);
        let (pages, open) = (&self.pages, &self.open);
        let app = crate::commands::AppFacts {
            markdown: &|id| self.live.get(id).is_some_and(Live::has_markdown),
            back_to_new_tab: &|id| pages.facts(id).leads_back(),
            on_top: &|id| open.get(id).is_some_and(|o| o.chrome.is_on_top()),
            app_dark: crate::adaptive_dark::app_dark(&self.store, cx),
        };
        self.menu.install(&self.store, &app, &|id| {
            open.get(id).map(|o| o.handle.into())
        });
        self.menu_installed = true;
        self.menu_dirty = false;
        if self.engine.follow_bookmarks(&mut self.store) {
            cx.spawn(async move |shell, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(2))
                    .await;
                let _ = shell.update(cx, |shell, _| {
                    shell.engine.write_bookmark_cache(&shell.store)
                });
            })
            .detach();
        }
    }

    /// The window launch speaks in: the main one, or the focused Little Bay when a link launch opened no other.
    fn launch_window(&self) -> Option<String> {
        self.store
            .resolve_window_id(None)
            .or_else(|| self.store.ui.focused_window_id.clone())
    }

    /// Says that the tabs open now aren't the ones last saved, and where those are.
    fn tell_launch_problem(&mut self, cx: &mut Context<Self>) {
        let (Some(problem), Some(window)) = (self.launch_problem.take(), self.launch_window())
        else {
            return;
        };
        let toast = match problem {
            LaunchProblem::SetAside {
                kept,
                other_version,
            } => bay_host::Toast::new(
                "exclamationmark.triangle",
                if other_version {
                    "Your saved tabs are from another version of Bay"
                } else {
                    "Bay couldn’t read your saved tabs"
                },
            )
            .message("Bay started fresh and kept the old file.")
            .reveal(kept.to_string_lossy().into_owned())
            .stays_ms(30_000),
            LaunchProblem::NotSaving(_) => {
                bay_host::Toast::new("exclamationmark.triangle", "Bay can’t open your saved tabs")
                    .message("Tabs you open now won’t be saved. Check your disk, then restart Bay.")
                    .stays_ms(30_000)
            }
        };
        cx.defer(move |cx| crate::toast::show(cx, &window, toast));
    }

    /// Exclude swipe previews from both sleep and freeze scheduling. An overdue preview
    /// would otherwise keep the tick awake until the gesture ends.
    fn loaded_tabs(&self) -> Vec<String> {
        self.live
            .iter()
            .filter(|(id, live)| !live.warm && !self.lifecycle.discarded.contains(*id))
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Whether the tab's page is out of memory (never loaded, or asleep): its icon dims.
    pub fn is_asleep(&self, tab_id: &str) -> bool {
        !self.live.contains_key(tab_id) || self.lifecycle.discarded.contains(tab_id)
    }

    /// Engine preference changes need to consult live pages while updating the store.
    pub(crate) fn store_and_awake(
        &mut self,
    ) -> (&mut bay_state::Browser, impl Fn(&str) -> bool + '_) {
        let (live, discarded) = (&self.live, &self.lifecycle.discarded);
        (&mut self.store, move |id| {
            live.contains_key(id) && !discarded.contains(id)
        })
    }

    /// The store changed: the windows and pages follow once the current update is over (a window's own event handler
    /// may be running, and its pages are made in it).
    pub fn changed(&mut self, cx: &mut Context<Self>) {
        self.store.record_tab_visits();
        for token in self.pending_offers.removed(&self.store) {
            host::release_page_offer(&token);
        }

        self.revision += 1;
        if self.sync_due {
            return;
        }
        self.sync_due = true;
        let shell = cx.entity();
        cx.defer(move |cx| shell.update(cx, |shell, cx| shell.sync(cx)));
    }

    /// The store's revision: it moves on every change of the store.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn battery_saver_active(&self) -> bool {
        self.pages.battery_saver_active
    }

    pub(crate) fn set_space_swiping(
        &mut self,
        window_id: &str,
        active: bool,
        cx: &mut Context<Self>,
    ) {
        if self.pages.set_space_swiping(window_id, active) && !self.battery_saver_active() {
            self.changed(cx);
        }
    }

    /// The window's warm pages (its neighbouring spaces' shown tabs), to draw out of sight.
    pub fn warm_pages<'a>(&'a self, window_id: &'a str) -> impl Iterator<Item = NativeView> + 'a {
        // Only the selected tab of a space can be warm. Don't walk every
        // live view or allocate an intermediate list on every frame.
        self.store
            .windows
            .get(window_id)
            .filter(|_| self.pages.warming_neighbours(window_id))
            .into_iter()
            .flat_map(|w| w.active_tab_ids.values())
            .filter_map(move |id| {
                let live = self.live.get(id)?;
                (live.warm && self.store.tabs.get(id)?.window_id == window_id)
                    .then(|| live.native.clone())
            })
    }

    /// The page view of the tab, if it has one.
    /// A browser window's engine window.
    /// Where a menu for browser window `window_id` attaches: its GPUI window and native window.
    pub(crate) fn menu_parent(&self, window_id: &str) -> Option<host::menus::MenuParent> {
        host::menus::MenuParent::for_browser(self.window_handle(window_id)?, self.chrome(window_id))
    }

    pub fn chrome(&self, window_id: &str) -> Option<&ChromeWindow> {
        self.open.get(window_id).map(|o| &o.chrome)
    }

    /// The exact GPUI handle, including while that window is on the current update stack.
    pub(crate) fn window_handle(&self, window_id: &str) -> Option<gpui::AnyWindowHandle> {
        self.open.get(window_id).map(|open| open.handle.into())
    }

    /// A browser window's GPUI window and its view.
    pub fn window_view(
        &self,
        window_id: &str,
        cx: &App,
    ) -> Option<(gpui::AnyWindowHandle, gpui::WeakEntity<BrowserWindow>)> {
        let open = self.open.get(window_id)?;
        let view = open.handle.entity(cx).ok()?.downgrade();
        Some((open.handle.into(), view))
    }

    pub fn live(&self, tab_id: &str) -> Option<&Live> {
        self.live.get(tab_id)
    }

    /// Runs `code` in the tab's page (it answers with `post("result", json)`); `done` gets the answer, or None when
    /// the tab has no page or it didn't answer.
    pub fn evaluate_in(
        &self,
        tab_id: &str,
        code: &str,
        done: impl FnOnce(Option<String>) + 'static,
    ) {
        match self.live.get(tab_id) {
            Some(live) => live.page.evaluate(code, done),
            None => done(None),
        }
    }

    /// The tab's page is in its own full screen (a video's).
    pub fn pages_fullscreen(&self, tab_id: &str) -> bool {
        self.pages.facts(tab_id).fullscreen
    }

    /// The tabs closing the window goes with (lib/windowClose.ts closingTabs): a private window's, else the open ones
    /// it shows, its pinned ones aside.
    fn closing_tabs(&self, window_id: &str) -> Vec<String> {
        let b = &self.store;
        let Some(w) = b.windows.get(window_id) else {
            return Vec::new();
        };
        let ids: Vec<String> = if w.incognito {
            b.window_tab_ids(window_id)
        } else {
            b.view_tab_ids(window_id, None)
                .into_iter()
                .filter(|id| b.tabs.get(id).is_some_and(|t| !t.is_unloaded()))
                .collect()
        };
        ids.into_iter()
            .filter(|id| !b.in_pinned_container(id))
            .collect()
    }

    /// Runs `close`, asking "Close N tabs?" in the window first if the setting asks and the window takes tabs with it.
    fn close_asking(
        &mut self,
        window_id: &str,
        setting: &'static str,
        cx: &mut App,
        close: impl FnOnce(&mut Browser) + 'static,
    ) {
        let closing = self.closing_tabs(window_id);
        let count = closing.len();
        let b = &mut self.store;
        if b.settings.value(setting).and_then(|v| v.as_bool()) != Some(true) || count < 2 {
            return close(b);
        }
        if crate::prompts::is_asking(window_id, cx) {
            return;
        }
        let message = bay_runtime::window_questions::closing_message(b, window_id, &closing);
        let options = crate::prompts::ConfirmOptions::new(
            &format!("Close {count} tabs?"),
            &message,
            &format!("Close {count} Tabs"),
        )
        .always("Always Close Tabs")
        .within(window_id);
        crate::prompts::confirm(options, cx, move |confirmed, suppressed, cx| {
            crate::prompts::change_store(cx, move |b| {
                if suppressed {
                    b.update_settings([(setting.to_owned(), serde_json::json!(false))]);
                }
                if confirmed {
                    close(b);
                }
            })
        });
    }

    /// Closes a window, asking first when it's a private one with several tabs (lib/windowClose.ts requestClose).
    pub fn close_window(&mut self, window_id: &str, cx: &mut App) {
        let private = self
            .store
            .windows
            .get(window_id)
            .is_some_and(|w| w.incognito);
        let id = window_id.to_owned();
        if private {
            self.close_asking(window_id, "warnBeforeClosingWindow", cx, move |b| {
                b.close_window(&id)
            });
        } else {
            self.store.close_window(&id);
        }
    }

    /// Closes a tab, asking first when it's the window's last and the setting asks (lib/actions.ts closeTab).
    pub fn close_tab(&mut self, tab_id: &str, cx: &mut App) {
        let Some(w) = self.store.tabs.get(tab_id).map(|t| t.window_id.clone()) else {
            return;
        };
        let private = self.store.windows.get(&w).is_some_and(|w| w.incognito);
        let (tab, window) = (tab_id.to_owned(), w.clone());
        let close = move |b: &mut Browser| {
            b.record_sidebar_edit(Some(&window), |b| b.close_tab(&tab));
        };
        if self.store.closes_window(tab_id) && !private {
            self.close_asking(&w, "warnBeforeClosingLastTab", cx, close);
        } else {
            close(&mut self.store);
        }
    }

    /// ⌘Q (Windows.swift confirmQuit): "Are you sure?" when the setting asks, then the quit.
    pub fn quit_asking(&mut self, cx: &mut App) {
        self.quit_asking_in(None, cx);
    }

    /// Asks over an exact window. A closed origin cancels the dialog; it never moves to another window.
    pub fn quit_asking_in(&mut self, window: Option<&str>, cx: &mut App) {
        if self
            .store
            .settings
            .value("warnBeforeQuitting")
            .and_then(|v| v.as_bool())
            == Some(true)
        {
            let parent = host::services::ServiceParent::capture(cx, window);
            host::answer(
                cx,
                |done| {
                    host::dialogs::confirm(
                        parent,
                        "Are you sure you want to quit Bay?",
                        "Your windows and tabs will be restored the next time you open it.",
                        "Quit",
                        Some("Don’t ask again"),
                        move |ok, suppressed| done((ok, suppressed)),
                    )
                },
                |(ok, suppressed), cx| {
                    if suppressed {
                        crate::prompts::change_store(cx, |b| {
                            b.update_settings([(
                                "warnBeforeQuitting".to_owned(),
                                serde_json::json!(false),
                            )]);
                        });
                    }
                    if ok {
                        host::terminate();
                    }
                },
            );
            return;
        }
        host::terminate();
    }

    /// Put Tab to Sleep: its page leaves memory, its tab stays (lib/tabLifecycle.ts sleep).
    pub fn put_to_sleep(&mut self, tab_id: &str) {
        self.sleep_queue.push(tab_id, false);
        self.advance_sleep();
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
    pub fn page_facts(&self, tab_id: &str) -> &bay_runtime::PageFacts {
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

    /// The tab's (back, forward) availability, a New Tab page Back can show again counted.
    pub fn history_state(&self, tab_id: &str) -> (bool, bool) {
        self.store.tabs.get(tab_id).map_or((false, false), |t| {
            crate::commands::history_state(&self.store, t, &|id| self.pages.facts(id).leads_back())
        })
    }

    /// Back or Forward on the tab (historyMenu.ts goBack, goForward). True when the store changed: a New Tab page shown
    /// or hidden over the page.
    pub fn go(&mut self, tab_id: &str, back: bool) -> bool {
        let kept = self
            .store
            .tabs
            .get(tab_id)
            .is_some_and(|t| t.new_tab_history.is_some());
        if !back {
            if kept {
                return self.store.hide_new_tab(tab_id);
            }
            self.tab_command(tab_id, "forward");
            return false;
        }
        if kept {
            return false;
        }
        if self.store.live.get(tab_id).is_some_and(|l| l.can_go_back) {
            self.tab_command(tab_id, "back");
            return false;
        }
        if crate::page_engines::go_back_across(self, tab_id) {
            return false;
        }
        if self.pages.facts(tab_id).back_to_new_tab {
            self.pages.facts_mut(tab_id).status.clear();
            return self.store.show_new_tab(tab_id, None);
        }
        false
    }

    /// Back's or Forward's list (a right click on either button): the page's entries that way, as a menu; the one
    /// chosen comes back as Inbound::History.
    pub fn history_menu(&self, window_id: &str, tab_id: &str, back: bool) {
        let Some(live) = self.live.get(tab_id) else {
            return;
        };
        let Some(tab) = self.store.tabs.get(tab_id) else {
            return;
        };
        let Some(parent) = self.menu_parent(window_id) else {
            return;
        };
        let Some(origin) = self.window_handle(window_id) else {
            return;
        };
        let request = HistoryPopup {
            parent,
            origin,
            window_id: window_id.to_owned(),
            space_id: tab.space_id.clone(),
        };
        let (to, tab_id) = (self.queue(), tab_id.to_owned());
        live.page.history(move |json| {
            let _ = to.unbounded_send(Inbound::HistoryMenu {
                request,
                tab_id,
                back,
                json,
            });
        });
    }

    /// The list read: its entries' favicons are asked for, and the menu shows once they've had a moment to come
    /// (HistoryPopover's useHistoryFavicons).
    fn history_read(
        &mut self,
        request: HistoryPopup,
        tab_id: &str,
        back: bool,
        json: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        use bay_runtime::history::{history_items, parse_entries};
        if !request.still_applies(self, tab_id) {
            return;
        }
        let Some(tab) = self.store.tabs.get(tab_id) else {
            return;
        };
        let kept = tab
            .new_tab_history
            .as_ref()
            .map(|k| (k.url.clone(), k.title.clone()));
        let profile = self.store.engine_profile(&tab.space_id);
        let back_to_new_tab = self.pages.facts(tab_id).back_to_new_tab;
        let entries = parse_entries(json);
        let kept_ref = kept.as_ref().map(|(u, t)| (u.as_str(), t.as_str()));
        let items = history_items(&entries, back, kept_ref, back_to_new_tab, 15);
        if items.is_empty() {
            return;
        }
        let missing = items
            .iter()
            .filter(|i| i.offset != bay_runtime::history::Offset::NewTab)
            .any(|i| self.engine.favicon(&profile, &i.url, None).is_none());
        self.engine.flush();
        let tab = tab_id.to_owned();
        cx.spawn(async move |shell, cx| {
            if missing {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(150))
                    .await;
            }
            let _ = shell.update(cx, |shell, cx| {
                let menu: Vec<bay_widgets::MenuItem> = items
                    .iter()
                    .enumerate()
                    .map(|(i, item)| {
                        let mut entry =
                            bay_widgets::MenuItem::action(i.to_string(), item.title.clone());
                        if item.offset == bay_runtime::history::Offset::NewTab {
                            entry.symbol = Some("plus.square".into());
                        } else {
                            entry.image = shell
                                .engine
                                .favicon(&profile, &item.url, None)
                                .map(|image| crate::engine::data_url(&image));
                            if entry.image.is_none() {
                                entry.symbol = Some("globe".into());
                            }
                        }
                        entry
                    })
                    .collect();
                let to = shell.queue();
                let kept = kept.is_some();
                if !request.still_applies(shell, &tab) {
                    return;
                }
                let space_id = request.space_id.clone();
                request.parent.show(menu, cx, move |answer, _| {
                    let Ok(Some(choice)) = answer else { return };
                    let Some(item) = choice.parse::<usize>().ok().and_then(|i| items.get(i)) else {
                        return;
                    };
                    let step = bay_runtime::history::choose(&entries, item, kept);
                    let _ = to.unbounded_send(Inbound::History {
                        origin: request.origin,
                        window_id: request.window_id,
                        space_id,
                        tab_id: tab,
                        step,
                    });
                });
            });
        })
        .detach();
    }

    fn history_step(&mut self, tab_id: &str, step: bay_runtime::history::HistoryStep) {
        use bay_runtime::history::HistoryStep;
        let go = |shell: &Self, offset: i32| {
            if let Some(live) = shell.live.get(tab_id).filter(|_| offset != 0) {
                live.page.go_to_offset(offset);
            }
        };
        match step {
            HistoryStep::Back => {
                self.go(tab_id, true);
            }
            HistoryStep::GoTo(offset) => go(self, offset),
            HistoryStep::NewTab { offset, first } => {
                go(self, offset);
                self.pages.facts_mut(tab_id).status.clear();
                self.store.show_new_tab(tab_id, Some((&first.0, &first.1)));
            }
            HistoryStep::Forward(offset) => {
                self.store.hide_new_tab(tab_id);
                go(self, offset);
            }
        }
    }

    /// Visit Anyway on the tab's blocked page: allowed for this run, then loaded again.
    pub fn allow_blocked_page(&mut self, tab_id: &str) {
        let Some(url) = self.pages.facts_mut(tab_id).blocked_page.take() else {
            return;
        };
        let host = bay_core::input::url::parse_url(&url).map_or(url, |p| p.host);
        // The reload waits for the blocker to take the change: the sender queues it as a menu command.
        let to = self.menu.sender();
        let tab = tab_id.to_owned();
        crate::platform::privacy::allow_blocked_page(&host, false, move |error| match error {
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
            .active_tab_id_ref(window_id, None)
            .and_then(|id| self.live.get(id))
    }

    /// Makes the windows and pages the store's, now.
    fn sync(&mut self, cx: &mut Context<Self>) {
        let _sync = crate::diagnostics::span("sync");
        crate::overlay_probe::native_event(None, !self.store.peeks.is_empty());
        self.sync_due = false;
        // The Mac follows the appearance setting, wherever it changed (Settings, View › Appearance).
        let appearance = self.store.settings.str("appearance").unwrap_or("auto");
        if appearance != self.appearance {
            set_appearance(appearance);
            appearance.clone_into(&mut self.appearance);
        }
        // A tab gone to one of the app's pages takes its address and title (InternalPage's syncInternalPage).
        let internal: Vec<String> = self
            .store
            .tabs
            .values()
            .filter(|t| bay_state::model::internal_page_of(t.destination()).is_some())
            .map(|t| t.id.clone())
            .collect();
        for id in internal {
            bay_runtime::pages::sync_internal_page(&mut self.store, &id);
        }
        // What the store asks of the app itself waits for the parts that do it (settings, downloads, private data).
        let effects = self.store.take_effects();
        for effect in self.engine.dispatch(effects) {
            if let bay_state::store::Effect::OpenAppUrl { url, window_id } = &effect
                && crate::sharing::catch_link(
                    crate::library_host::host(&cx.entity()),
                    url,
                    Some(window_id),
                    cx,
                )
            {
                continue;
            }
            self.app_effect(effect);
        }
        self.engine.follow_profiles(&self.store);
        crate::page_engines::follow(self, cx);
        let mut closes = Vec::new();
        let mut opens: Vec<Pending> = Vec::new();
        for op in self.windows.plan(&self.store) {
            let pending =
                |id: &str, opens: &mut Vec<Pending>| opens.iter_mut().position(|p| p.spec.id == id);
            match op {
                // A quitting app keeps closed windows in the session for the next launch; reopening one mid-quit
                // creates a window the engine is already tearing down.
                WindowOp::Open(_) if self.quitting => {}
                WindowOp::Open(spec) => {
                    let private_moves = if spec.incognito {
                        self.store
                            .tabs
                            .values()
                            .filter(|t| t.window_id == spec.id)
                            .filter_map(|t| {
                                let live_source = self
                                    .pages
                                    .window_of(&t.id)
                                    .filter(|source| *source != spec.id);
                                let source = live_source.or_else(|| {
                                    self.store
                                        .windows
                                        .values()
                                        .find(|w| {
                                            w.id != spec.id
                                                && w.incognito
                                                && self.store.engine_profile(&w.space_id)
                                                    == self.store.engine_profile(&t.space_id)
                                                && self.open.contains_key(&w.id)
                                        })
                                        .map(|w| w.id.as_str())
                                })?;
                                Some(host::adoption::PrivateMove {
                                    tab: t.id.clone(),
                                    source: source.into(),
                                    has_page: live_source.is_some(),
                                })
                            })
                            .collect()
                    } else {
                        Vec::new()
                    };
                    opens.push(Pending {
                        spec,
                        profile: None,
                        private_moves,
                    });
                }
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
        // Prioritize page creation and visibility before secondary feature followers so tab switches
        // and new tabs reach Chromium's WebContents::WasShown() on the earliest possible frame.
        let ready = |id: &str| self.open.contains_key(id);
        if !self.quitting {
            self.store.wake_shown_panes();
        }
        self.pages.system = self.lifecycle.system;
        let ops = self.pages.plan(&self.store, self.quitting, &ready);
        for op in ops {
            self.page_op(op, cx);
        }
        for id in closes {
            self.renderer_recovery.forget(&id);
            if let Some(open) = self.open.remove(&id) {
                self.lights.remove(&id);
                let _ = open
                    .handle
                    .update(cx, |_, window, _| window.remove_window());
                open.chrome.close();
            }
        }
        self.sync_visibility(cx);
        self.engine.follow_battery_saver(&self.store);
        crate::peek::follow(&self.store, cx);
        if self.deferred_started {
            // The call groups follow the tabs, and the tabs shown are photographed for their hover cards.
            crate::calendar::follow(&mut self.store, cx);
            crate::sidebar::tab_pictures::follow(self, cx);
            self.little_bay.follow(&self.store);
            crate::capture::follow(self, cx);
            crate::extensions::follow(
                &self.store,
                |tab| {
                    self.live(tab).map(|live| bay_platform::LivePage {
                        view: live.page(),
                        document: live.document_stamp(),
                    })
                },
                cx,
            );
            self.with_media(crate::media::follow);
            crate::translate::follow(&self.store, cx);
            crate::prompts::follow(self, cx);
            crate::desktop::follow(self, cx);
            crate::profile_cleanup::follow(self, cx);
            if self.engine.follow_bookmarks(&mut self.store) {
                cx.spawn(async move |shell, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(2))
                        .await;
                    let _ = shell.update(cx, |shell, _| {
                        shell.engine.write_bookmark_cache(&shell.store)
                    });
                })
                .detach();
            }
        }
        crate::adaptive_dark::follow(self, cx);
        // Settings opens outside this update: its window draws its first frame as it opens, reading the shell.
        if let Some(pane) = self.settings_request.take() {
            let shell = cx.entity();
            cx.defer(move |cx| crate::settings_host::open(&shell, pane.as_deref(), None, cx));
        }
        if self.menu_installed && !self.menu_dirty {
            self.menu_dirty = true;
            let shell = cx.entity();
            cx.defer(move |cx| {
                shell.update(cx, |shell, cx| {
                    if !shell.menu_dirty || !shell.menu_installed {
                        return;
                    }
                    shell.menu_dirty = false;
                    let (pages, open) = (&shell.pages, &shell.open);
                    let app = crate::commands::AppFacts {
                        markdown: &|id| shell.live.get(id).is_some_and(Live::has_markdown),
                        back_to_new_tab: &|id| pages.facts(id).leads_back(),
                        on_top: &|id| open.get(id).is_some_and(|o| o.chrome.is_on_top()),
                        app_dark: crate::adaptive_dark::app_dark(&shell.store, cx),
                    };
                    shell.menu.refresh(&shell.store, &app, &|id| {
                        open.get(id).map(|o| o.handle.into())
                    });
                });
            });
        }
        if !self.quitting
            && let Some(saver) = &mut self.saver
        {
            let waiting = saver.pending();
            saver.changed(&self.store);
            if !waiting {
                kick_tick();
            }
        }
        cx.notify();
    }

    /// Mounts the initial page(s) of a newly opened window inside `open_window_sync`'s
    /// `build_root_view`, before GPUI's synchronous first `window.draw(cx)` runs. That
    /// eliminates the wasted empty first frame and lets Chromium start painting on Frame #1.
    fn mount_initial_pages(
        &mut self,
        window_id: &str,
        window: &mut gpui::Window,
        private_moves: &[host::adoption::PrivateMove],
        cx: &mut Context<Self>,
    ) {
        if !self.quitting {
            self.store.wake_shown_panes();
        }
        self.pages.system = self.lifecycle.system;
        let ready = |id: &str| id == window_id || self.open.contains_key(id);
        let ops = self.pages.plan(&self.store, self.quitting, &ready);
        for op in ops {
            match op {
                PageOp::Create(spec) if spec.window_id == window_id => {
                    if self.pages.loading_in_background(&spec.tab_id) {
                        self.tab_metric(&spec.tab_id, "background_load");
                    }
                    self.create_page_in_window(spec, window, private_moves, cx);
                }
                other => self.page_op(other, cx),
            }
        }
        self.sync_visibility(cx);
    }

    fn sync_visibility(&mut self, cx: &mut Context<Self>) {
        let before_frozen = self.lifecycle.frozen.len();
        let before_hidden = self.lifecycle.hidden_count();
        self.lifecycle
            .track_shown(&self.store, self.live.keys(), self.store.now());
        let mut visibility_changed = self.lifecycle.frozen.len() != before_frozen
            || self.lifecycle.hidden_count() != before_hidden;
        for (id, live) in &mut self.live {
            let shown = self.lifecycle.is_shown(id);
            if live.last_visible.get() != Some(shown) {
                visibility_changed = true;
            }
            if shown && live.last_visible.get() != Some(true) {
                self.sleep_queue.cancel(id);
                live.sleep_reason = None;
            }
        }
        self.advance_sleep();
        self.show_pages(cx);
        if visibility_changed
            && (self.live.len() > 1 || self.lifecycle.frozen.len() != before_frozen)
        {
            kick_tick();
        }
    }

    fn create_page_in_window(
        &mut self,
        spec: PageSpec,
        window: &mut gpui::Window,
        private_moves: &[host::adoption::PrivateMove],
        cx: &mut Context<Self>,
    ) {
        let token = self.next_token;
        self.next_token += 1;
        if host::capabilities::CURRENT.webkit_pages {
            self.store.keep_engine(&spec.tab_id, &spec.engine);
        }
        let page = PageView::new(
            token,
            host::capabilities::CURRENT.webkit_pages && spec.engine == bay_state::store::WEBKIT,
            &spec.profile,
            spec.url.as_deref(),
            spec.adopt_id.as_deref(),
            &spec.tab_id,
            spec.peek_links,
        );
        let Some(page) = page else {
            eprintln!("bay: the engine made no page for {}", spec.tab_id);
            let tab = spec.tab_id;
            let shell = cx.entity();
            cx.defer(move |cx| {
                shell.update(cx, |s, cx| {
                    if let Some(offer) = s.pending_offers.reject(&mut s.store, &tab) {
                        host::release_page_offer(&offer);
                        s.changed(cx);
                    }
                });
            });
            return;
        };
        host::recover_failed_page_mount(
            &page,
            private_moves.iter().any(|m| m.tab == spec.tab_id)
                || self.pending_offers.contains(&spec.tab_id),
        );
        match host::attach_page(&page, window, cx) {
            Ok(native) => {
                page.set_warm(spec.warm);
                self.tokens.insert(token, spec.tab_id.clone());
                self.live.insert(
                    spec.tab_id,
                    Live {
                        page,
                        native,
                        token,
                        sleep_epoch: 0,
                        sleep_reason: None,
                        observer_epoch: None,
                        markdown_epoch: None,
                        recovery: Default::default(),
                        document: Default::default(),
                        warm: spec.warm,
                        last_visible: std::cell::Cell::new(None),
                        parked_preview: std::cell::Cell::new(false),
                        last_swipe: std::cell::Cell::new(None),
                    },
                );
            }
            Err(error) => {
                eprintln!("bay: the page view can't be shown: {error:#}");
                let tab = spec.tab_id;
                let shell = cx.entity();
                cx.defer(move |cx| {
                    shell.update(cx, |s, cx| {
                        if let Some(offer) = s.pending_offers.reject(&mut s.store, &tab) {
                            host::release_page_offer(&offer);
                            s.changed(cx);
                        }
                    });
                });
            }
        }
    }

    fn page_op(&mut self, op: PageOp, cx: &mut Context<Self>) {
        match op {
            PageOp::Create(spec) => {
                if self.pages.loading_in_background(&spec.tab_id) {
                    self.tab_metric(&spec.tab_id, "background_load");
                }
                self.create_page(spec, cx)
            }
            PageOp::Remove {
                tab_id, hand_off, ..
            } => {
                if hand_off {
                    shell::prepare_transfer(&tab_id);
                }
                self.sleep_queue.cancel(&tab_id);
                self.media.page_gone(&tab_id, hand_off);
                if let Some(live) = self.live.remove(&tab_id) {
                    self.tokens.remove(&live.token);
                }
            }
            PageOp::Load {
                tab_id,
                url,
                user_initiated,
            } => {
                if let Some(live) = self.live.get_mut(&tab_id) {
                    live.sleep_epoch += 1;
                    live.sleep_reason = None;
                    live.recovery.navigate();
                    live.document.requested();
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
            PageOp::SetWarm { tab_id, warm } => {
                if let Some(live) = self.live.get_mut(&tab_id) {
                    if warm {
                        if self.lifecycle.frozen.remove(&tab_id) {
                            live.page.set_frozen(false);
                        }
                        crate::diagnostics::hit("space_swipe_previews");
                    }
                    live.warm = warm;
                    live.page.set_warm(warm);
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
        if host::capabilities::CURRENT.webkit_pages {
            self.store.keep_engine(&spec.tab_id, &spec.engine);
        }
        let page = PageView::new(
            token,
            host::capabilities::CURRENT.webkit_pages && spec.engine == bay_state::store::WEBKIT,
            &spec.profile,
            spec.url.as_deref(),
            spec.adopt_id.as_deref(),
            &spec.tab_id,
            spec.peek_links,
        );
        let Some(page) = page else {
            eprintln!("bay: the engine made no page for {}", spec.tab_id);
            let tab = spec.tab_id;
            let shell = cx.entity();
            cx.defer(move |cx| {
                shell.update(cx, |s, cx| {
                    if let Some(offer) = s.pending_offers.reject(&mut s.store, &tab) {
                        host::release_page_offer(&offer);
                        s.changed(cx);
                    }
                });
            });
            return;
        };
        host::recover_failed_page_mount(
            &page,
            open.private_moves.iter().any(|m| m.tab == spec.tab_id)
                || self.pending_offers.contains(&spec.tab_id),
        );
        let native = open
            .handle
            .update(cx, |_, window, cx| host::attach_page(&page, window, cx));
        let attached = match native {
            Ok(Ok(native)) => {
                page.set_warm(spec.warm);
                self.tokens.insert(token, spec.tab_id.clone());
                self.live.insert(
                    spec.tab_id.clone(),
                    Live {
                        page,
                        native,
                        token,
                        sleep_epoch: 0,
                        sleep_reason: None,
                        observer_epoch: None,
                        markdown_epoch: None,
                        recovery: Default::default(),
                        document: Default::default(),
                        warm: spec.warm,
                        last_visible: std::cell::Cell::new(None),
                        parked_preview: std::cell::Cell::new(false),
                        last_swipe: std::cell::Cell::new(None),
                    },
                );
                true
            }
            Ok(Err(error)) => {
                eprintln!("bay: the page view can't be shown: {error:#}");
                false
            }
            Err(error) => {
                eprintln!("bay: the page's window is gone: {error:#}");
                false
            }
        };
        if !attached {
            let tab = spec.tab_id;
            let shell = cx.entity();
            cx.defer(move |cx| {
                shell.update(cx, |s, cx| {
                    if let Some(offer) = s.pending_offers.reject(&mut s.store, &tab) {
                        host::release_page_offer(&offer);
                        s.changed(cx);
                    }
                });
            });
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
            Effect::CancelDownload { id, .. } if host::webkit::is_download(&id) => {
                host::webkit::download_command("cancel", &id)
            }
            Effect::CancelDownload { id, profile } => self.engine.send(
                "nn_downloads_cancel",
                &profile,
                serde_json::json!({ "id": id }),
                |_| {},
            ),
            Effect::EndPrivateSession { space_id } => {
                self.engine.forget_profile_icons(&space_id);
                crate::page_engines::end_private_session(self, &space_id)
            }
            other => log_unhandled(&other),
        }
    }

    /// The window's traffic lights, sent when they change (App.tsx trafficLightsMode, useSidebarLights).
    pub fn set_lights(&mut self, window_id: &str, lights: Lights) {
        let Some(open) = self.open.get(window_id) else {
            return;
        };
        let before = self.lights.get(window_id);
        if before == Some(&lights) {
            return;
        }
        if before.map(|b| b.center) != Some(lights.center) {
            open.chrome.set_lights_center(lights.center);
        }
        open.chrome
            .set_lights_mode(lights.mode, lights.color, lights.opacity);
        self.lights.insert(window_id.to_owned(), lights);
    }

    /// Suppress late playback as well as the session already active when its parent was left.
    fn pause_parked_preview(&self, tab_id: &str, live: &Live) {
        live.page.set_muted(true);
        // Existing engines understand pause and stop sharing. The parking command also stops
        // the camera and microphone, even when the site has a previously remembered grant.
        host::media::command(live.page(), "pause", 0.);
        host::media::command(live.page(), "parkPreview", 0.);
        host::media::exit_pip(live.page());
        let browser = self.page_facts(tab_id).browser_id;
        if browser > 0 {
            host::media::stop_capture(browser);
        }
    }

    /// The tabs each window shows (its tab, its split's panes, its peek) are told they're seen; the rest aren't.
    fn show_pages(&self, cx: &mut App) {
        #[cfg(not(target_os = "macos"))]
        let _ = cx;
        // Two passes: hide leaving pages first, then unfreeze/prepare/show entering pages so
        // synchronous showing never competes with a still-visible leaving view.
        for (tab_id, live) in &self.live {
            let parked = self.store.parked_peek(tab_id);
            if live.parked_preview.replace(parked) != parked {
                if self.store.tabs.get(tab_id).is_some_and(|tab| {
                    tab.peek_of.is_some() && !bay_state::store::is_incognito_space(&tab.space_id)
                }) {
                    let action = if parked {
                        "preview_parked"
                    } else {
                        "preview_resumed"
                    };
                    crate::telemetry::record(
                        "browser_action",
                        serde_json::json!({"action":action}),
                    );
                }
                if parked {
                    self.pause_parked_preview(tab_id, live);
                } else {
                    live.page
                        .set_muted(self.store.tabs.get(tab_id).is_some_and(|tab| tab.muted));
                }
            }
            if self.lifecycle.is_shown(tab_id) {
                continue;
            }
            if live.last_visible.get() != Some(false) {
                live.page.set_visible(false);
                live.last_visible.set(Some(false));
            }
            if live.last_swipe.get() != Some((false, false, false)) {
                live.page.set_swipe(false, false, false);
                live.last_swipe.set(Some((false, false, false)));
            }
        }
        for (tab_id, live) in &self.live {
            if !self.lifecycle.is_shown(tab_id) {
                continue;
            }
            if live.last_visible.get() != Some(true) {
                live.page.set_frozen(false);
                #[cfg(target_os = "macos")]
                if self.store.tabs.get(tab_id).is_some_and(|tab| {
                    !tab.url.is_empty()
                        && bay_state::model::internal_page_of(tab.destination()).is_none()
                }) {
                    live.native.prepare_to_show(cx);
                }
                live.page.set_visible(true);
                live.last_visible.set(Some(true));
            }
            let (back, forward) = self.history_state(tab_id);
            let vertical = self
                .nav_swipes
                .get(tab_id)
                .is_some_and(|s| s.list.is_some() && !s.capsule.dismissed());
            let swipe = (back, forward, vertical);
            if live.last_swipe.get() != Some(swipe) {
                live.page.set_swipe(swipe.0, swipe.1, swipe.2);
                live.last_swipe.set(Some(swipe));
            }
        }
    }

    /// A swipe's step (SwipeOverlay.tsx onSwipe): the capsule follows it, letting go past a step (or a flick) goes,
    /// and a confirmed swipe held still shows its history list.
    fn nav_swipe(
        &mut self,
        tab_id: &str,
        phase: &str,
        back: bool,
        distance: f64,
        dy: f64,
        cx: &mut Context<Self>,
    ) {
        match phase {
            "began" => {
                self.nav_swipes
                    .insert(tab_id.to_owned(), NavSwipe::new(back, dy));
            }
            "changed" => {
                let Some(swipe) = self
                    .nav_swipes
                    .get_mut(tab_id)
                    .filter(|s| !s.capsule.dismissed())
                else {
                    return;
                };
                let now = crate::motion::now();
                swipe.distance = distance;
                swipe.dy = dy;
                swipe.generation += 1;
                let progress = (distance / SWIPE_UNIT).max(0.);
                if let Some((items, picked, from)) = swipe.list.as_mut() {
                    *picked = bay_runtime::history::list_selection(dy - *from, items.len());
                    let nudge = bay_runtime::motion::list_nudge(dy - *from, items.len());
                    if swipe.capsule.select(*picked, nudge, now) {
                        crate::motion::haptic("alignment");
                    }
                    swipe.capsule.x = bay_runtime::motion::capsule_offset(
                        progress,
                        bay_runtime::motion::SWIPE_LIST_WIDTH,
                    );
                    return;
                }
                if swipe.capsule.follow(progress, now) {
                    crate::motion::haptic("levelChange");
                }
                swipe.confirmed = progress >= 1.;
                if swipe.confirmed {
                    let (generation, tab) = (swipe.generation, tab_id.to_owned());
                    cx.spawn(async move |shell, cx| {
                        cx.background_executor().timer(SWIPE_LIST_IDLE).await;
                        let _ = shell.update(cx, |shell, _| shell.swipe_idle(&tab, generation));
                    })
                    .detach();
                }
            }
            "ended" => {
                let Some(swipe) = self
                    .nav_swipes
                    .get(tab_id)
                    .filter(|s| !s.capsule.dismissed())
                    .cloned()
                else {
                    return;
                };
                self.dismiss_swipe(tab_id, 0., cx);
                if let Some((items, picked, _)) = &swipe.list {
                    if let Some(item) = items.get(*picked) {
                        let kept = self
                            .store
                            .tabs
                            .get(tab_id)
                            .is_some_and(|t| t.new_tab_history.is_some());
                        let step = bay_runtime::history::choose(&swipe.entries, item, kept);
                        self.history_step(tab_id, step);
                    }
                } else if swipe.confirmed {
                    self.go(tab_id, back);
                }
            }
            "swipe" => {
                let mut swipe = NavSwipe::new(back, dy);
                swipe.capsule.flick(crate::motion::now());
                crate::motion::haptic("levelChange");
                self.nav_swipes.insert(tab_id.to_owned(), swipe);
                self.dismiss_swipe(tab_id, 0.12, cx);
                self.go(tab_id, back);
            }
            _ => self.dismiss_swipe(tab_id, 0., cx),
        }
    }

    /// The capsule fades and shrinks away after `delay` seconds, and goes once faded (unless a new swipe took its
    /// place).
    fn dismiss_swipe(&mut self, tab_id: &str, delay: f64, cx: &mut Context<Self>) {
        let Some(swipe) = self.nav_swipes.get_mut(tab_id) else {
            return;
        };
        let now = crate::motion::now();
        if !swipe.capsule.dismissed() {
            swipe.capsule.dismiss(now, delay);
        }
        let tab = tab_id.to_owned();
        cx.spawn(async move |shell, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs_f64(delay + 0.25))
                .await;
            let _ = shell.update(cx, |shell, cx| {
                let now = crate::motion::now();
                if shell
                    .nav_swipes
                    .get(&tab)
                    .is_some_and(|s| s.capsule.gone(now))
                {
                    shell.nav_swipes.remove(&tab);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The swipe held still: its page's history is read for the list (presentList).
    fn swipe_idle(&self, tab_id: &str, generation: u64) {
        let waiting = self
            .nav_swipes
            .get(tab_id)
            .is_some_and(|s| s.generation == generation && s.confirmed && s.list.is_none());
        let Some(live) = self.live.get(tab_id).filter(|_| waiting) else {
            return;
        };
        let (to, tab) = (self.queue(), tab_id.to_owned());
        live.page.history(move |json| {
            let _ = to.unbounded_send(Inbound::SwipeList {
                tab_id: tab,
                generation,
                json,
            });
        });
    }

    fn swipe_list(&mut self, tab_id: &str, generation: u64, json: Option<&str>) {
        use bay_runtime::history::{history_items, parse_entries};
        let kept = self
            .store
            .tabs
            .get(tab_id)
            .and_then(|t| t.new_tab_history.as_ref())
            .map(|k| (k.url.clone(), k.title.clone()));
        let back_to_new_tab = self.pages.facts(tab_id).back_to_new_tab;
        let Some(swipe) = self
            .nav_swipes
            .get_mut(tab_id)
            .filter(|s| s.generation == generation && s.list.is_none())
        else {
            return;
        };
        let entries = parse_entries(json);
        let kept = kept.as_ref().map(|(u, t)| (u.as_str(), t.as_str()));
        let items = history_items(&entries, swipe.back, kept, back_to_new_tab, 8);
        if items.len() < 2 {
            return;
        }
        swipe.capsule.show_list(items.len(), crate::motion::now());
        crate::motion::haptic("generic");
        swipe.list = Some((items, 0, swipe.dy));
        swipe.entries = entries;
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
        let _incoming = crate::diagnostics::span(match &event {
            Inbound::Engine(_) | Inbound::Answer(_) | Inbound::Page { .. } => "engine",
            _ => "main",
        });
        crate::overlay_probe::native_event(Some(&event), !self.store.peeks.is_empty());
        match event {
            Inbound::Markdown(event) => self.markdown_event(event, cx),
            Inbound::Window(event) => self.window_event(event, cx),
            Inbound::TabStrip(value) => {
                use bay_runtime::chrome_tabs::Update;
                match crate::chrome_tabs::receive(self, value, cx) {
                    Update::Ignored => return,
                    Update::Snapshot => {
                        // Reconcile after this burst. A pending store sync already
                        // does that via the shell observer.
                        let shell = cx.entity();
                        cx.defer(move |cx| {
                            if !shell.read(cx).sync_due {
                                crate::chrome_tabs::send_commands(shell, cx);
                            }
                        });
                        return;
                    }
                    Update::External => {}
                }
            }
            Inbound::Switcher(input) => {
                let shell = cx.entity();
                cx.defer(move |cx| crate::window::switcher_input(&shell, &input, cx));
            }
            Inbound::Page { token, name, json } => {
                if crate::plugins::page_event(token, &name, cx)
                    || crate::extensions::page_event(token, &name, &json, cx)
                {
                    return;
                }
                let Some(tab_id) = self.tokens.get(&token).cloned() else {
                    return;
                };
                if matches!(name.as_str(), "mountReady" | "mountFailed") {
                    if let Some(window) = self.store.tabs.get(&tab_id).map(|t| t.window_id.clone())
                    {
                        if name == "mountFailed" {
                            if let Some(offer) =
                                self.pending_offers.reject(&mut self.store, &tab_id)
                            {
                                host::release_page_offer(&offer);
                            } else if let Some(open) = self.open.get_mut(&window) {
                                let moves = std::mem::take(&mut open.private_moves);
                                host::adoption::restore(&mut self.store, &window, &moves);
                            }
                            self.changed(cx);
                        } else {
                            self.pending_offers.mounted(&tab_id);
                            if let Some(open) = self.open.get_mut(&window) {
                                open.private_moves.retain(|m| m.tab != tab_id);
                            }
                        }
                    }
                    return;
                }
                let payload = serde_json::from_str(&json).unwrap_or_default();
                let event = PageEvent::parse(&name, &payload);
                crate::diagnostics::page_event(token, &event, &payload, || {
                    bay_runtime::lifecycle::shown_tabs(&self.store).contains(&tab_id)
                });
                if let PageEvent::Navigation(report) = &event
                    && let Some(live) = self.live.get_mut(&tab_id)
                {
                    live.sleep_epoch += 1;
                    live.document.observe(report);
                    if live.observer_epoch != Some(live.document.epoch())
                        && !report.is_loading
                        && !report.url.is_empty()
                        && report.url != "about:blank"
                    {
                        live.observer_epoch = Some(live.document.epoch());
                        live.sleep_reason = None;
                        live.observe_document(self.menu.sender());
                    }
                }
                let pane = pane_report(&event);
                self.observe_recovery(&tab_id, &event, payload["retryUrl"].as_str());
                if self.store.parked_peek(&tab_id)
                    && (matches!(
                        event,
                        PageEvent::Ready { .. } | PageEvent::Media { playing: true, .. }
                    ) || (name == "pictureInPicture" && payload["active"] == true)
                        || (name == "mediaAccess"
                            && ["camera", "microphone", "screen"]
                                .iter()
                                .any(|key| payload[*key] == true))
                        || (name == "nowPlaying" && payload["state"]["playbackState"] == "playing"))
                    && let Some(live) = self.live.get(&tab_id)
                {
                    self.pause_parked_preview(&tab_id, live);
                }
                // A new page can drop the mute it was made with before its first load.
                if matches!(
                    event,
                    PageEvent::Ready { .. } | PageEvent::Media { muted: false, .. }
                ) && self.store.tabs.get(&tab_id).is_some_and(|t| t.muted)
                    && let Some(live) = self.live.get(&tab_id)
                {
                    live.page.set_muted(true);
                }
                let was_discarded =
                    matches!(event, PageEvent::Discarded { .. } | PageEvent::Ready { .. })
                        && self.lifecycle.discarded.contains(&tab_id);
                if !self.lifecycle.accept_page_event(&tab_id, &event) {
                    return;
                }
                match &event {
                    PageEvent::Discarded { .. } => {
                        if self.sleep_queue.discarded(&tab_id) {
                            self.tab_command(&tab_id, "reload");
                        }
                        if !was_discarded {
                            self.tab_metric(&tab_id, "tab_sleep");
                        }
                    }
                    PageEvent::Ready { .. } if was_discarded => {
                        self.tab_metric(&tab_id, "tab_wake");
                    }
                    _ => {}
                }
                if let PageEvent::TabOut { backwards } = event
                    && let Some(live) = self.live.get(&tab_id)
                {
                    let native = live.native.clone();
                    return cx.defer(move |cx| native.tab_out(backwards, cx));
                }
                if let PageEvent::Command { command, .. } = &event
                    && command == "escape"
                    && !crate::capture::escape(self, &tab_id, cx)
                    && !crate::boosts::escape(self, &tab_id, cx)
                {
                    self.escape_in_page(&tab_id, cx);
                }
                crate::boosts::page_event(self, &tab_id, &name, &payload, cx);
                if name == "pageMessage" && payload["kind"] == "reading" {
                    if self.reading_message(&tab_id, &payload["data"]) {
                        self.redraw_pane(&tab_id, cx);
                    }
                    return;
                }
                if name == "pageMessage" {
                    crate::capture::page_message(self, &tab_id, &payload, cx);
                    crate::boosts::page_message(self, &tab_id, &payload, cx);
                }
                if name == "pictureInPicture"
                    && payload["active"] == true
                    && !self.media.state.pip_open.contains_key(&tab_id)
                {
                    let kind = if payload["kind"] == "document" {
                        "document"
                    } else {
                        "video"
                    };
                    crate::diagnostics::hit("pip_shown");
                    crate::telemetry::record("pip_shown", serde_json::json!({"kind":kind}));
                }
                self.with_media(|media| {
                    crate::media::page_event(media, &tab_id, &name, &payload, cx)
                });
                crate::desktop::page_event(self, &tab_id, &name, &payload, cx);
                crate::site::page_event(self, &tab_id, &name, &payload, cx);
                crate::page_engines::page_event(self, &tab_id, token, &name, &payload, cx);
                if let PageEvent::LoadError {
                    url,
                    network_failure: true,
                    ..
                } = &event
                {
                    self.check_network_sign_in(&tab_id, url, cx);
                }
                let swipe = matches!(event, PageEvent::Swipe { .. });
                if let PageEvent::Swipe {
                    phase,
                    back,
                    distance,
                    dy,
                } = &event
                {
                    self.nav_swipe(&tab_id, phase, *back, *distance, *dy, cx);
                }
                let change = self
                    .pages
                    .apply(&mut self.store, &tab_id, event, self.quitting);
                // What only the tab's pane draws redraws its window; the store and its followers stay as they are.
                if pane {
                    match change {
                        bay_runtime::Change::Store => self.changed(cx),
                        bay_runtime::Change::Nothing if !swipe => {}
                        bay_runtime::Change::Progress => {
                            // Progress only paints the tab's pane bar: do not bump `self.revision`,
                            // which would invalidate sidebar layouts, settled rows and suggestion caches.
                            self.redraw_pane(&tab_id, cx);
                        }
                        _ => self.redraw_pane(&tab_id, cx),
                    }
                    return;
                }
                if name == "navigation"
                    && payload
                        .get("isLoading")
                        .and_then(serde_json::Value::as_bool)
                        == Some(true)
                {
                    crate::translate::loading(&tab_id, cx);
                }
                if name == "navigation"
                    && payload
                        .get("isLoading")
                        .and_then(serde_json::Value::as_bool)
                        == Some(false)
                {
                    self.watch_reading(&tab_id);
                    self.discover_site(&tab_id, cx);
                    let (entity, tab) = (cx.entity(), tab_id.clone());
                    cx.defer(move |cx| {
                        crate::translate::detect(&crate::translate_host::host(&entity), &tab, cx)
                    });
                }
                crate::prompts::page_event(self, &tab_id, &name, &payload, cx);
            }
            Inbound::Menu(id) => crate::commands::run(self, &id, cx),
            #[cfg(any(
                target_os = "windows",
                target_os = "linux",
                feature = "chromium-host-tests"
            ))]
            Inbound::BarMenu(reply) => crate::menu_bar::MenuBar::run_reply(self, reply, cx),
            #[cfg(any(
                target_os = "windows",
                target_os = "linux",
                feature = "chromium-host-tests"
            ))]
            Inbound::EditAction {
                window,
                focus,
                selector,
            } => {
                use bay_widgets::text_input;
                let _ = window.update(cx, |_, window, cx| {
                    if !focus.is_focused(window) {
                        return;
                    }
                    match selector.as_str() {
                        "cut:" => window.dispatch_action(Box::new(text_input::Cut), cx),
                        "copy:" => window.dispatch_action(Box::new(text_input::Copy), cx),
                        "paste:" | "pasteAsPlainText:" => {
                            window.dispatch_action(Box::new(text_input::Paste), cx)
                        }
                        "delete:" => window.dispatch_action(Box::new(text_input::Delete), cx),
                        "selectAll:" => window.dispatch_action(Box::new(text_input::SelectAll), cx),
                        "undo:" => window.dispatch_action(Box::new(text_input::Undo), cx),
                        "redo:" => window.dispatch_action(Box::new(text_input::Redo), cx),
                        _ => {}
                    }
                });
            }
            Inbound::Popup(request) => request.show(self, cx),
            Inbound::PopupChosen(reply) => reply.apply(self),
            Inbound::MenuIn(window, id) => {
                if self.store.windows.contains_key(&window) {
                    self.store.set_focused_window(&window);
                }
                crate::commands::run(self, &id, cx)
            }
            Inbound::History {
                origin,
                window_id,
                space_id,
                tab_id,
                step,
            } => {
                if self.window_handle(&window_id) == Some(origin)
                    && self
                        .store
                        .tabs
                        .get(&tab_id)
                        .is_some_and(|tab| tab.space_id == space_id)
                {
                    self.history_step(&tab_id, step);
                }
            }
            Inbound::ToolbarHistory(reply) => self.toolbar_history_read(reply),
            Inbound::Capture(reply) => crate::capture::reply(self, reply, cx, crate::site::quoted),
            Inbound::Media(reply) => self.with_media(|media| crate::media::reply(media, reply, cx)),
            Inbound::HistoryMenu {
                request,
                tab_id,
                back,
                json,
            } => self.history_read(request, &tab_id, back, json.as_deref(), cx),
            Inbound::SwipeList {
                tab_id,
                generation,
                json,
            } => self.swipe_list(&tab_id, generation, json.as_deref()),
            Inbound::Engine(event) if event.topic == "batterySaver.changed" => {
                let flag = |name: &str| event.payload.get(name).and_then(|v| v.as_bool());
                let (Some(active), Some(managed), Some(enabled)) =
                    (flag("active"), flag("managed"), flag("enabled"))
                else {
                    return;
                };
                let policy_changed = self
                    .engine
                    .battery_saver
                    .set_managed(managed.then_some(enabled));
                if !policy_changed && active == self.pages.battery_saver_active {
                    return;
                }
                self.pages.battery_saver_active = active;
                if active {
                    self.reopening.0.clear();
                }
            }
            Inbound::Engine(event) => {
                if event.topic == "history.changed"
                    && bay_runtime::plugin_policy::deletes_history(&event.payload)
                    && crate::plugins::purge_profile(
                        event.payload["profile"].as_str().unwrap_or_default(),
                    )
                {
                    cx.spawn(async move |_, cx| cx.update(crate::plugins::reload))
                        .detach();
                }
                if event.topic == "downloads.changed"
                    && event.payload["download"]["checkDuplicate"] == true
                {
                    let manager = event.payload["profile"].as_str().unwrap_or_default();
                    let value = &event.payload["download"];
                    let incoming = bay_runtime::downloads::parse_engine_download(
                        value,
                        manager,
                        &self.store,
                        &self.pages,
                    );
                    crate::engine::duplicates::check(self, manager, value, incoming, cx);
                } else {
                    crate::tidy::downloads::engine_event(&self.engine, &event, cx);
                    if !crate::cli::engine_event(&event, cx) {
                        self.engine.event(&mut self.store, &self.pages, event);
                    }
                }
            }
            Inbound::Answer(answer) => self.engine.answered(&mut self.store, &self.pages, answer),
            Inbound::App(AppEvent::Quit) => {
                cx.defer(|cx| {
                    crate::cli::emit_control_event("app.quitting", serde_json::json!({}), cx)
                });
                self.quit(cx);
            }
            #[cfg(unix)]
            Inbound::Terminated(saving) => {
                self.terminated(cx);
                drop(saving);
            }
            Inbound::App(AppEvent::QuitCancelled) => {
                if self.quitting {
                    self.quitting = false;
                    cx.spawn(async move |_, cx| cx.update(crate::plugins::reload))
                        .detach();
                    crate::sync::resume_after_quit();
                    crate::telemetry::resume_after_quit();
                    self.changed(cx);
                }
            }
            Inbound::RecoveryDrawn { token, epoch } => {
                if let Some(id) = self.tokens.get(&token)
                    && let Some(live) = self.live.get_mut(id)
                    && live.document.epoch() == epoch
                    && live.recovery.drawn(self.store.now(), epoch)
                {
                    self.pages.facts_mut(id).crashed = false;
                    self.tab_metric(id, "renderer_recovered");
                }
            }
            Inbound::SleepChecked { request, reason } => {
                self.sleep_checked(request, reason.as_deref())
            }
            Inbound::App(AppEvent::Active(active)) => {
                let now = self.store.now();
                self.lifecycle.set_active(active, now);
                self.little_bay.set_active(active, now);
                crate::desktop::set_active(active);
                if !active {
                    let shell = cx.entity();
                    cx.defer(move |cx| crate::window::app_resigned(&shell, cx));
                }
                cx.defer(move |cx| {
                    crate::extensions::set_active(active, cx);
                    crate::cli::emit_control_event(
                        if active {
                            "app.activated"
                        } else {
                            "app.deactivated"
                        },
                        serde_json::json!({}),
                        cx,
                    );
                });
            }
            Inbound::App(AppEvent::Pressure(level)) => {
                use bay_runtime::lifecycle::Pressure;
                let pressure = match level {
                    2 => Pressure::Critical,
                    1 => Pressure::Warning,
                    _ => Pressure::Normal,
                };
                let rose =
                    pressure != Pressure::Normal && pressure != self.lifecycle.system.pressure;
                self.lifecycle.system.pressure = pressure;
                // Pressure that just rose sweeps at once.
                if rose {
                    self.sweep();
                }
            }
            Inbound::App(AppEvent::OpenUrls { urls, source_app }) => {
                for url in &urls {
                    crate::sharing::catch_link(
                        crate::library_host::host(&cx.entity()),
                        url,
                        None,
                        cx,
                    );
                }
                if crate::plugins::decides_links() {
                    crate::plugin_host::open_links(urls, source_app, cx);
                } else {
                    bay_runtime::little_bay::open_external(
                        &mut self.store,
                        &urls,
                        source_app.as_deref(),
                    );
                }
            }
            Inbound::App(AppEvent::AdoptPage(offer)) => {
                let windows = self.store.windows.len();
                if !host::adoption::accept(
                    &mut self.store,
                    host::adoption::Offer {
                        id: &offer.adopt_id,
                        url: &offer.url,
                        profile: &offer.profile,
                        private: offer.incognito,
                        source: offer.source_tab.as_deref(),
                        source_offer: offer.source_offer.as_deref(),
                        source_window: offer.source_window.as_deref(),
                        disposition: &offer.disposition,
                        frame: offer.frame,
                        size: offer.size,
                        launch: offer.launch,
                    },
                ) {
                    host::release_page_offer(&offer.adopt_id);
                } else {
                    self.pending_offers.track(&self.store, &offer.adopt_id);
                    if offer.source_offer.is_some() && !offer.incognito {
                        if self.store.windows.len() > windows {
                            crate::diagnostics::hit("chromium_sibling_windows_opened");
                        } else {
                            crate::diagnostics::hit("chromium_tabs_grouped");
                        }
                    }
                }
            }
            Inbound::App(AppEvent::LittleBay) => {
                bay_runtime::little_bay::open_new(&mut self.store);
            }
            Inbound::App(AppEvent::Reopen) => {
                if self.store.windows.is_empty() {
                    self.store.create_window(CreateWindow::default());
                }
            }
        }
        self.changed(cx);
    }

    /// The window showing the tab draws again: what changed is drawn only by the tab's pane.
    fn redraw_pane(&self, tab_id: &str, cx: &mut Context<Self>) {
        if !self.lifecycle.is_shown(tab_id) {
            return;
        }
        let window = self
            .pages
            .window_of(tab_id)
            .or_else(|| self.store.tabs.get(tab_id).map(|t| t.window_id.as_str()));
        if let Some(open) = window.and_then(|id| self.open.get(id)) {
            let _ = open.handle.update(cx, |_, _, cx| cx.notify());
        }
    }

    /// Esc the page left alone (TabWebView's escape): it closes the peek over the page, else Find on it, else a Little
    /// Bay.
    fn escape_in_page(&mut self, tab_id: &str, cx: &mut App) {
        let Some(window_id) = self.store.tabs.get(tab_id).map(|t| t.window_id.clone()) else {
            return;
        };
        if let Some(peek) = self.store.shown_peek(&window_id) {
            crate::peek::dismiss(&window_id, &peek.tab_id, cx);
        } else if self.store.find.get(tab_id).is_some_and(|f| f.open) {
            self.store.set_find(tab_id, |find| {
                find.open = false;
                find.count = None;
                find.active = 0;
            });
            if let Some(live) = self.live.get(tab_id) {
                live.page.stop_finding(false);
            }
        } else if self
            .store
            .windows
            .get(&window_id)
            .is_some_and(|w| w.is_small())
            && !self
                .store
                .window_ui
                .get(&window_id)
                .is_some_and(|ui| ui.panel.open)
        {
            // An Esc the page didn't want closes Little Bay (closeLittleBayOnEscape).
            self.store.close_window(&window_id);
        }
    }

    fn window_event(&mut self, event: WindowEvent, cx: &mut Context<Self>) {
        let id = event.window_id;
        match event.kind {
            WindowEventKind::Focus => {
                self.windows.focused(&mut self.store, &id);
                crate::desktop::window_focused(cx);
            }
            WindowEventKind::Frame => self.windows.moved(&mut self.store, &id, event.frame),
            WindowEventKind::Close => {
                self.renderer_recovery.forget(&id);
                // Its pages close with it (the store unloads its tabs); its GPUI window goes now.
                if let Some(open) = self.open.remove(&id) {
                    self.lights.remove(&id);
                    let _ = open
                        .handle
                        .update(cx, |_, window, _| window.remove_window());
                }
                self.windows.closed(&mut self.store, &id, self.quitting);
            }
            WindowEventKind::RendererLost => {
                // Only recover a window that is still open in the app; intentional closes remove
                // `self.open` first. Park live pages so their Chromium WebContents survive the
                // fresh host/renderer creation, up to a bounded retry budget.
                let Some(open) = self.open.remove(&id) else {
                    return;
                };
                self.lights.remove(&id);
                let recover = !self.quitting
                    && self.store.windows.contains_key(&id)
                    && self.renderer_recovery.allow(&id, std::time::Instant::now());
                if recover {
                    let tabs: Vec<String> = self
                        .live
                        .keys()
                        .filter(|tab_id| self.pages.window_of(tab_id) == Some(id.as_str()))
                        .cloned()
                        .collect();
                    for tab_id in &tabs {
                        shell::prepare_transfer(tab_id);
                    }
                    let _ = open
                        .handle
                        .update(cx, |_, window, _| window.remove_window());
                    open.chrome.close();
                    self.windows.detached(&id);
                } else {
                    self.renderer_recovery.forget(&id);
                    let _ = open
                        .handle
                        .update(cx, |_, window, _| window.remove_window());
                    open.chrome.close();
                    self.windows.closed(&mut self.store, &id, self.quitting);
                }
            }
            // Its close button: a private window with tabs asks first (lib/windowClose.ts requestClose).
            WindowEventKind::CloseRequest => {
                self.close_window(&id, cx);
            }
            // The window's own full screen changes nothing in the store.
            WindowEventKind::FullscreenEntered | WindowEventKind::FullscreenExited => {}
        }
    }

    /// Saves the session, then lets the quit go on: windows and pages that close from now on stay in it.
    fn quit(&mut self, cx: &mut Context<Self>) {
        if markdown::warn_before_quit(cx) {
            host::reply_terminate(false);
            return;
        }
        self.save_and_stop(crate::sync::QUIT_DEADLINE, false, cx);
        host::reply_terminate(true);
    }

    /// Saves everything without a question. The session goes first: the system may not wait for the rest.
    #[cfg(unix)]
    fn terminated(&mut self, cx: &mut Context<Self>) {
        self.save_session();
        // A quit under way has already stopped the rest.
        if self.quitting {
            return;
        }
        self.save_and_stop(crate::sync::TERMINATION_DEADLINE, true, cx);
    }

    fn save_and_stop(&mut self, sync_deadline: Duration, terminated: bool, cx: &mut Context<Self>) {
        self.quitting = true;
        crate::easel::flush(cx);
        crate::library::flush(cx);
        crate::live::flush();
        crate::plugins::shutdown();
        crate::sync::prepare_quit(sync_deadline);
        crate::telemetry::prepare_quit(terminated);
        self.engine.flush_bookmark_cache(&self.store);
        self.save_session();
    }

    fn save_session(&mut self) {
        if let Some(saver) = &mut self.saver
            && let Err(error) = saver.flush(&self.store)
        {
            eprintln!("bay: the session couldn't be saved: {error}");
        }
    }

    /// Keep polling for active harness clients and when file watching is unavailable.
    /// Otherwise wake for the next deadline, with a periodic fallback for missed events.
    fn tick_wait(&self, cx: &App, watching: bool) -> Duration {
        let slow_ms: f64 = if watching { 60_000. } else { 10_000. };
        let mut wait = match (&self.harness, self.harness_at) {
            (Some(_), Some(at)) if at.elapsed() < Duration::from_secs(5) => 50.,
            (Some(_), _) if !watching => 250.,
            _ if crate::desktop::notifications::tracking_meeting() => 1000.,
            _ => slow_ms,
        };
        if self.engine.wants_icons() {
            wait = 0.;
        }
        let now = self.store.now();
        let saving = self
            .saver
            .as_ref()
            .filter(|_| !self.quitting)
            .and_then(Saver::due_at);
        let reopening = (!self.reopening.0.is_empty()).then_some(self.reopening.1);
        let loaded = self.loaded_tabs();
        let freeze_due = (!self.quitting)
            .then(|| {
                self.lifecycle
                    .next_freeze_due(&self.store, &self.media.state, &loaded, now)
            })
            .flatten();
        let sweep_due = (!self.quitting && loaded.len() > 1).then_some(self.next_sweep);
        for due in [
            saving,
            reopening,
            self.sleep_queue.due(),
            self.live
                .values()
                .filter_map(|live| live.recovery.deadline())
                .min_by(f64::total_cmp),
            self.pages.background_due(),
            self.store
                .erase_downloads_due(&self.engine.listed_downloads),
            freeze_due,
            crate::page_engines::next_due(cx),
            sweep_due,
            (!self.quitting).then_some(self.next_clean_up),
            (!self.quitting).then(crate::calendar::next_due).flatten(),
            (!self.quitting)
                .then(|| self.little_bay.next_due(&self.store))
                .flatten(),
        ]
        .into_iter()
        .flatten()
        {
            wait = wait.min(due - now);
        }
        Duration::from_secs_f64(wait.clamp(2., slow_ms) / 1000.)
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        crate::diagnostics::woke();
        crate::diagnostics::context(&self.store, self.lifecycle.system);
        let mut changed = false;
        crate::telemetry::tick(&self.store);
        if let Some(window) = self.store.resolve_window_id(None)
            && crate::telemetry::take_watch_ended_notice()
        {
            crate::toast::show(
                cx,
                &window,
                bay_host::Toast::new(
                    "checkmark",
                    if crate::telemetry::sharing() {
                        "Your 14-day problem report follow-up has ended."
                    } else {
                        "Your 14-day follow-up has ended. Sharing is off."
                    },
                ),
            );
        }
        crate::page_engines::tick(self, cx);
        let now = self.store.now();
        changed |= self.expire_recoveries(now);
        if self.pages.background_due().is_some_and(|due| now >= due) {
            changed = true;
        }
        self.advance_sleep();
        self.engine.erase_downloads(&mut self.store);
        if !self.quitting {
            let loaded = self.loaded_tabs();
            let due =
                self.lifecycle
                    .freeze_candidates(&self.store, &self.media.state, &loaded, now);
            for tab_id in due {
                if let Some(live) = self.live.get(&tab_id) {
                    live.page.set_frozen(true);
                    self.lifecycle.frozen.insert(tab_id);
                }
            }
        }
        if now >= self.next_sweep && !self.quitting {
            let (memory, low_power, on_battery) = host::system_state();
            let system = &mut self.lifecycle.system;
            (system.physical_memory, system.low_power, system.on_battery) =
                (memory, low_power, on_battery);
            self.next_sweep = now + bay_runtime::lifecycle::SWEEP_EVERY_MS;
            self.sweep();
        }
        // Bay's archive: tabs left long enough are cleaned up (runtime/services.ts, every half hour).
        if now >= self.next_clean_up && !self.quitting {
            self.next_clean_up = now + bay_runtime::lifecycle::CLEAN_UP_EVERY_MS;
            changed |= self.store.clean_up_inactive_tabs() > 0;
        }
        // The calendar's reads and alert, and the sweep of the call groups.
        if !self.quitting {
            changed |= crate::calendar::tick(&mut self.store, cx);
            crate::desktop::tick();
        }
        // Little Bays left alone are put away (putAway.ts).
        if !self.quitting {
            changed |= self.little_bay.put_away(&mut self.store);
        }
        // The recent tabs reopening at launch, one at a time, while the Mac stays free.
        if !self.reopening.0.is_empty() && now >= self.reopening.1 {
            let tab = self.reopening.0.remove(0);
            self.reopening.1 = now + bay_runtime::lifecycle::RELOAD_SPACING_MS;
            let (memory, low_power, on_battery) = host::system_state();
            let s = &mut self.lifecycle.system;
            (s.physical_memory, s.low_power, s.on_battery) = (memory, low_power, on_battery);
            if !low_power && !on_battery && s.pressure == bay_runtime::lifecycle::Pressure::Normal {
                self.store.wake_tab(&tab);
                changed = true;
            }
        }
        let mut keys: Vec<String> = Vec::new();
        let mut hover: Option<String> = None;
        let mut swipe: Option<(f64, f64, String)> = None;
        let mut mouse: Option<String> = None;
        let mut native_keys: Option<String> = None;
        let mut mouse_in_settings = false;
        let mut mouse_window = None;
        let mut keys_in_settings = false;
        let mut edit_bookmark: Option<(Option<String>, bool)> = None;
        let mut screens: Option<(bool, serde_json::Value)> = None;
        let mut capture_dev: Option<serde_json::Value> = None;
        let mut prompts_dev: Option<serde_json::Value> = None;
        let mut live: Option<serde_json::Value> = None;
        let mut extensions: Option<serde_json::Value> = None;
        let mut media: Option<serde_json::Value> = None;
        let queue = self.queue();
        let media_state = &self.media;
        let page_facts = &self.pages;
        let waiting = self.harness.as_mut().is_some_and(bay_dev::Harness::waiting);
        let space_panel = if waiting {
            crate::space_panel_host::describe(self, cx)
        } else {
            serde_json::Value::Null
        };
        let live_windows = &self.open;
        let preview_pages = &self.live;
        if waiting && let Some(harness) = &mut self.harness {
            let _control = crate::diagnostics::span("control");
            self.harness_at = Some(std::time::Instant::now());
            // The app's own: `{"app": "keys", "keys": ["w", "down", "cmd-enter"]}` types into the focused window, through
            // its key bindings and text fields, as the keyboard does (and never into another app).
            changed |= harness.poll_with(&mut self.store, |command| {
                match command.get("app").and_then(|v| v.as_str())? {
                    "a11y" => Some(Ok(crate::platform::a11y::dev(command, cx))),
                    #[cfg(debug_assertions)]
                    "glass" => Some(Ok(crate::overlay_probe::glass(command, cx))),
                    #[cfg(debug_assertions)]
                    "gallery" => Some(Ok(crate::gallery_pictures::dev(command, cx))),
                    "changes" => {
                        let shell = cx.entity();
                        Some(Ok(crate::change_probe::dev(&shell, command, cx)))
                    }
                    "overlays" => {
                        let shell = cx.entity();
                        Some(Ok(crate::overlay_probe::dev(&shell, command, cx)))
                    }
                    "newMenu" => {
                        let shell = cx.entity();
                        Some(Ok(crate::sidebar::new_menu::dev(&shell, command, cx)))
                    }
                    "keys" => {
                        keys_in_settings =
                            command.get("window").and_then(|v| v.as_str()) == Some("settings");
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
                    // Links from another app, as the Mac hands them over: `{"app": "openUrls", "urls": […],
                    // "sourceApp": bundle id}`.
                    "openUrls" => {
                        let urls = command
                            .get("urls")
                            .and_then(|v| v.as_array())
                            .map(|u| {
                                u.iter()
                                    .filter_map(|v| v.as_str().map(str::to_owned))
                                    .collect()
                            })
                            .unwrap_or_default();
                        let source_app = command
                            .get("sourceApp")
                            .and_then(|v| v.as_str())
                            .map(str::to_owned);
                        Some(
                            queue
                                .unbounded_send(Inbound::App(AppEvent::OpenUrls {
                                    urls,
                                    source_app,
                                }))
                                .map(|_| serde_json::Value::Null)
                                .map_err(|e| e.to_string()),
                        )
                    }
                    // A menu item chosen, as a click on it is; `"window": id` runs it with that window in front.
                    "menu" => {
                        let id = command
                            .get("id")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .to_owned();
                        let inbound = match command.get("window").and_then(|v| v.as_str()) {
                            Some(window) => Inbound::MenuIn(window.to_owned(), id),
                            None => Inbound::Menu(id),
                        };
                        Some(
                            queue
                                .unbounded_send(inbound)
                                .map(|_| serde_json::Value::Null)
                                .map_err(|e| e.to_string()),
                        )
                    }
                    // A two-finger swipe replayed in the focused window: `{"app": "swipe", "x": 600, "y": 400,
                    // "steps": [{"phase": "began", "dx": 0}, …]}` (points from its content's top-left).
                    "swipe" => {
                        let at = |k: &str| command.get(k).and_then(|v| v.as_f64()).unwrap_or(400.);
                        swipe = Some((
                            at("x"),
                            at("y"),
                            command
                                .get("steps")
                                .map(|s| s.to_string())
                                .unwrap_or_default(),
                        ));
                        Some(Ok(serde_json::Value::Null))
                    }
                    // Mouse events sent to the focused window alone: `{"app": "mouse", "steps": [{"type": "down",
                    // "x": 100, "y": 200}, …]}` (points from its content's top-left).
                    // Key presses as the Mac's keyboard sends them, through its menus and native views too (unlike
                    // "keys", which goes straight to GPUI): `{"app": "nativeKeys", "keys": ["cmd-k", "escape"]}` sends
                    // them to the focused window; without keys, what took each of the last ones.
                    "nativeKeys" => {
                        let presses: Vec<serde_json::Value> = command
                            .get("keys")
                            .and_then(|k| k.as_array())
                            .map(|k| k.iter().filter_map(|v| v.as_str()).map(native_press).collect())
                            .unwrap_or_default();
                        if command["menu"] == true {
                            let keys = shell::menu_keys();
                            return Some(Ok(serde_json::from_str(&keys).unwrap_or_default()));
                        }
                        if presses.is_empty() {
                            let taken = shell::simulated_keys();
                            return Some(Ok(serde_json::from_str(&taken).unwrap_or_default()));
                        }
                        native_keys = Some(serde_json::Value::Array(presses).to_string());
                        Some(Ok(serde_json::Value::Null))
                    }
                    "mouse" => {
                        mouse_in_settings =
                            command.get("window").and_then(|v| v.as_str()) == Some("settings");
                        mouse_window=command.get("window").and_then(|v|v.as_str()).filter(|id|*id!="settings").map(str::to_owned);
                        mouse = command.get("steps").map(|s| s.to_string());
                        Some(Ok(serde_json::Value::Null))
                    }
                    // Capture's sessions and toasts: `{"app": "capture"}`; with `"dev": {…}` a step of capture's first
                    // (capture::dev), run once this poll is done.
                    "boosts" => {
                        let shell = cx.entity();
                        let args = command.clone();
                        cx.defer(move |cx| {
                            crate::boosts::dev(&crate::library_host::host(&shell), &args, cx);
                        });
                        Some(Ok(crate::boosts::describe(cx)))
                    }
                    "newTab" => {
                        let window = command["window"].as_str().unwrap_or("w1").to_owned();
                        let args = command.clone();
                        cx.defer(move |cx| crate::new_tab::dev(&window, &args, cx));
                        Some(Ok(crate::new_tab::describe(cx)))
                    }
                    "capture" => {
                        capture_dev = command.get("dev").cloned();
                        Some(Ok(crate::capture::describe(cx)))
                    }
                    // The page's prompts and the app's dialogs: `{"app": "prompts"}`; with `"dev": {…}` a step first
                    // (prompts::dev), run once this poll is done.
                    "prompts" => {
                        prompts_dev = command.get("dev").cloned();
                        Some(Ok(crate::prompts::describe(cx)))
                    }
                    // The choice the next context menu takes (a background instance shows none): `{"app": "menuChoice",
                    // "id": …}`. What the menu held is in the log.
                    "menuChoice" => {
                        bay_widgets::set_menu_choice(
                            command
                                .get("id")
                                .and_then(|v| v.as_str())
                                .map(str::to_owned),
                        );
                        Some(Ok(serde_json::Value::Null))
                    }
                    // The menu bar as AppKit holds it: titles, commands, states and submenus.
                    "menuBar" => Some(Ok(bay_widgets::describe_menu_bar())),
                    // The bookmark sheet, as Bookmarks' menus open it: `{"app": "editBookmark", "id": …}` edits, without
                    // an id adds (`"folder": true` a folder).
                    "editBookmark" => {
                        edit_bookmark = Some((
                            command
                                .get("id")
                                .and_then(|v| v.as_str())
                                .map(str::to_owned),
                            command
                                .get("folder")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false),
                        ));
                        Some(Ok(serde_json::Value::Null))
                    }
                    // The pointer resting on a sidebar row ("t:<tab>", "f:<folder>", "g:<group>"): its card.
                    "hover" => {
                        hover = command
                            .get("row")
                            .and_then(|v| v.as_str())
                            .map(str::to_owned);
                        Some(Ok(serde_json::Value::Null))
                    }
                    // A site preview's answer for a tab, as if its site had answered (primePreview): `{"app":
                    // "previewPrime", "tab": id, "site": "gmail" | "github", "answer": [the fetch script's list]}`.
                    "previewPrime" => {
                        use bay_runtime::site_previews::PreviewSite;
                        let tab = command
                            .get("tab")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default();
                        let site = match command.get("site").and_then(|v| v.as_str()) {
                            Some("github") => PreviewSite::Github,
                            _ => PreviewSite::Gmail,
                        };
                        let answer = command
                            .get("answer")
                            .map(|v| v.to_string())
                            .unwrap_or_default();
                        if let Some(live) = preview_pages.get(tab) {
                            crate::sidebar::site_preview::prime(
                                tab,
                                live.document_stamp(),
                                site,
                                &answer,
                            );
                        }
                        Some(Ok(serde_json::Value::Null))
                    }
                    // An engine call for a test's data: `{"app": "engine", "name": "nn_…", "profile": "", "args": {…}}`;
                    // its answer goes to the log.
                    "engine" => {
                        let name = command
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .to_owned();
                        let profile = command
                            .get("profile")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default();
                        let args = command
                            .get("args")
                            .cloned()
                            .unwrap_or_else(|| serde_json::json!({}));
                        self.engine
                            .call(&name.clone(), profile, args, move |answer| {
                                eprintln!("bay-dev engine {name}: {answer}")
                            });
                        Some(Ok(serde_json::Value::Null))
                    }
                    // A native Swift service: `{"app": "swift", "name": "tidyNames.available",
                    // "args": {…}}`; its answer goes to the log.
                    "swift" => {
                        let name = command.get("name").and_then(|v| v.as_str())?.to_owned();
                        let args = command
                            .get("args")
                            .cloned()
                            .unwrap_or_else(|| serde_json::json!({}));
                        host::services::call(&name.clone(), &args, move |answer| {
                            eprintln!("bay-dev swift {name}: {answer}")
                        });
                        Some(Ok(serde_json::Value::Null))
                    }
                    "reduceMotion" => {
                        if let Some(reduce) = command["on"].as_bool() {cx.set_reduce_motion(reduce);}
                        Some(Ok(serde_json::json!({"reduceMotion":cx.reduce_motion()})))
                    }
                    "spacePanel" => {
                        let request = command.clone();
                        let shell = cx.entity();
                        cx.defer(move |cx| crate::space_panel_host::dev(&request, &shell, cx));
                        Some(Ok(space_panel.clone()))
                    }
                    // Set up Bay and the import window: `{"app": "onboarding" | "import", …}` (onboarding::dev and
                    // import::dev), answering where they are.
                    kind @ ("onboarding" | "import") => {
                        let onboarding = kind == "onboarding";
                        screens = Some((onboarding, command.clone()));
                        Some(Ok(if onboarding {
                            crate::onboarding::describe(cx)
                        } else {
                            crate::import::describe(cx)
                        }))
                    }
                    // What media holds and sent: `{"app": "media"}`; with "event", "chromeUi" or "do", a step of it
                    // (media::dev), run once this poll is done.
                    "media" => {
                        media = Some(command.clone());
                        Some(Ok(media_state.describe()))
                    }
                    // Live folders (crate::live::dev): `{"app": "live", "get": "state"}` reads, `"run": …` acts.
                    "live" => {
                        live = command.get("run").map(|_| command.clone());
                        if command.get("get").and_then(serde_json::Value::as_str) == Some("keyboard") {
                            let windows = live_windows.iter().filter_map(|(id, open)| {
                                let view = open.handle.entity(cx).ok()?;
                                let view = view.read(cx);
                                Some((id.clone(), serde_json::json!({"state": {"selected": view.sidebar.keyboard_row, "iconPicker": view.live_icon.is_some()}})))
                            }).collect::<serde_json::Map<String, serde_json::Value>>();
                            Some(Ok(serde_json::json!(windows)))
                        } else {
                            Some(Ok(crate::live::dev_read(command)))
                        }
                    }
                    // Extensions (crate::extensions::dev): `{"app": "extensions"}` reads, `"do": …` acts.
                    "extensions" => {
                        extensions = command.get("do").map(|_| command.clone());
                        Some(Ok(crate::extensions::describe(cx)))
                    }
                    // Bay's kill switches and plugins: each reads, and `"do": …` acts.
                    "switches" => {
                        let request = command.clone();
                        cx.defer(move |cx| crate::kill_switches::dev(&request, cx));
                        Some(Ok(crate::kill_switches::describe()))
                    }
                    "plugins" => {
                        let request = command.clone();
                        cx.defer(move |cx| crate::plugins::dev(&request, cx));
                        Some(Ok(crate::plugins::describe()))
                    }
                    "sync" => {
                        let request = command.clone();
                        let entity = cx.entity();
                        let state = crate::sync::describe();
                        cx.defer(move |cx| {
                            if let Err(error) = crate::sync::dev(&request, &entity, cx) {
                                eprintln!("bay-dev sync: {error}");
                            }
                        });
                        Some(Ok(state))
                    }
                    "updates" => Some(Ok(crate::updates::dev(command, cx))),
                    // The Easel page's commands (easel::dev): `{"app": "easel", "do": …}`.
                    "easel" => Some(Ok(crate::easel::dev(command, cx))),
                    // Sharing's commands (sharing::dev): `{"app": "sharing", "do": …}`.
                    "sharing" => Some(crate::sharing::dev(crate::library_host::host(&cx.entity()), command, cx)),
                    // The Mac's ties (mac::dev): Finder files, notifications, scripts, Handoff, the Dock. It runs once
                    // this poll is done and answers in the log.
                    "mac" => {
                        let (entity, request) = (cx.entity(), command.clone());
                        cx.defer(move |cx| {
                            let answer = crate::desktop::dev(&request, &entity, cx);
                            eprintln!("bay-dev mac: {answer}");
                        });
                        Some(Ok(serde_json::Value::Null))
                    }
                    // Engine choice (page_engines::dev), run once this poll is done: `{"app": "engines", "do": …,
                    // "tab": id}`; it answers with the tab's engine facts as they are now.
                    "engines" => {
                        let (entity, request) = (cx.entity(), command.clone());
                        cx.defer(move |cx| {
                            entity.update(cx, |shell, cx| {
                                crate::page_engines::dev(&request, shell, cx)
                            })
                        });
                        let tab = command
                            .get("tab")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default();
                        let facts = page_facts.facts(tab);
                        Some(Ok(serde_json::json!({
                            "engineBack": facts.engine_back,
                            "engineOffer": facts.engine_offer,
                        })))
                    }
                    // A tear-off's private picture and pager state, without system input.
                    "windowParity" => {
                        let (entity, request) = (cx.entity(), command.clone());
                        cx.defer(move |cx| crate::sidebar::dev::dev(&request, &entity, cx));
                        Some(Ok(crate::sidebar::dev::describe()))
                    }
                    "motion" => {
                        let (entity, request) = (cx.entity(), command.clone());
                        cx.defer(move |cx| {
                            crate::motion::dev(&request, &entity, cx);
                        });
                        Some(Ok(crate::motion::describe()))
                    }
                    "peek" => Some(Ok(crate::peek::describe(cx))),
                    // Site Controls, zoom, previews and selection, deferred until this poll ends.
                    "site" => {
                        let (entity, request) = (cx.entity(), command.clone());
                        cx.defer(move |cx| {
                            if let Err(error) = crate::site::dev(&request, &entity, cx) {
                                eprintln!("bay-dev site: {error}");
                            }
                        });
                        Some(Ok(crate::site::dev_state(command, cx)))
                    }
                    // The bay command's side (cli::dev): `{"app": "cli"}` reads, `"do": …` acts once this poll is done.
                    "settings" => {
                        let asked = ["setting", "sheet", "search", "reduceMotion", "recordMotion"];
                        if asked.iter().any(|key| command.get(key).is_some()) {
                            let (entity, request) = (cx.entity(), command.clone());
                            cx.defer(move |cx| {
                                let host = crate::settings_host::host(&entity, cx);
                                crate::settings::dev(&request, &host, cx);
                            });
                        }
                        Some(Ok(crate::settings::describe(cx)))
                    }
                    "telemetry" => {
                        let request = command.clone();
                        cx.defer(move |cx| crate::telemetry::dev(&request, cx));
                        Some(Ok(crate::telemetry::describe()))
                    }
                    "cli" => {
                        if command.get("do").is_some() {
                            let request = command.clone();
                            cx.defer(move |cx| crate::cli::dev(&request, cx));
                        }
                        Some(Ok(crate::cli::describe(cx)))
                    }
                    // Tidy Tabs, Tidy Downloads and Ask on Page (tidy::dev), run once this poll is done: `{"app": "tidy",
                    // "do": …}`.
                    "ask" => {
                        let request = command.clone();
                        cx.defer(move |cx| {
                            if let Some(shell) = crate::tidy::shell() {
                                crate::ask::dev(&request, &shell, cx);
                            }
                        });
                        Some(Ok(crate::ask::describe()))
                    }
                    "translate" => {
                        let (entity, request) = (cx.entity(), command.clone());
                        cx.defer(move |cx| crate::translate::dev(&request, &crate::translate_host::host(&entity), cx));
                        Some(Ok(crate::translate::describe(
                            command
                                .get("tab")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or_default(),
                        )))
                    }
                    "tidy" => {
                        let request = command.clone();
                        cx.defer(move |cx| crate::tidy::dev(&request, cx));
                        Some(Ok(crate::tidy::describe(cx)))
                    }
                    other => Some(Err(format!("no app command called {other}"))),
                }
            });
        }
        if let Some((x, y, steps)) = swipe
            && let Some(open) = self
                .store
                .ui
                .focused_window_id
                .as_ref()
                .and_then(|id| self.open.get(id))
        {
            open.chrome.simulate_swipe(x, y, &steps);
        }
        if let Some(steps) = mouse.as_ref().filter(|_| mouse_in_settings)
            && let Some(handle) = crate::settings::window(cx)
        {
            let steps = steps.clone();
            let handle: gpui::AnyWindowHandle = handle.into();
            cx.defer(move |cx| {
                let _ = cx.update_window(handle, |_, window, _| {
                    host::simulate_mouse(window, &steps);
                });
            });
            mouse = None;
        }
        if let Some(steps) = native_keys
            && let Some(open) = self
                .store
                .ui
                .focused_window_id
                .as_ref()
                .and_then(|id| self.open.get(id))
        {
            open.chrome.simulate_keys(&steps);
        }
        if let Some(steps) = mouse
            && let Some(open) = mouse_window
                .as_ref()
                .or(self.store.ui.focused_window_id.as_ref())
                .and_then(|id| self.open.get(id))
        {
            open.chrome.simulate_mouse(&steps);
        }
        if let Some(dev) = prompts_dev {
            crate::prompts::dev(self, &dev, cx);
        }
        if let Some(dev) = capture_dev {
            crate::capture::dev(self, &dev, crate::capture_host::host(&cx.entity()), cx);
        }
        if let Some(command) = media {
            self.with_media(|media| crate::media::dev(media, &command, cx));
            self.changed(cx);
        }
        if let Some(command) = live {
            cx.defer(move |cx| crate::live::dev(command, &crate::live::host(cx), cx));
        }
        if let Some(command) = extensions {
            cx.defer(move |cx| crate::extensions::dev(command, cx));
        }
        if let Some((onboarding, command)) = screens {
            cx.defer(move |cx| {
                if onboarding {
                    crate::onboarding::dev(command, cx)
                } else {
                    crate::import::dev(command, cx)
                }
            });
        }
        if let Some((id, folder)) = edit_bookmark {
            let window = self.store.resolve_window_id(None);
            let space = window
                .as_ref()
                .map(|w| bay_runtime::bookmarks_page::bookmark_space_id(&self.store, w));
            self.bookmark_dialog = bay_runtime::bookmark_dialog::edit_bookmark(
                &self.store,
                id.as_deref(),
                window.as_deref(),
                space.as_deref(),
                None,
                folder,
            );
        }
        if let Some(row) = hover {
            let target = self
                .store
                .ui
                .focused_window_id
                .clone()
                .and_then(|id| self.open.get(&id))
                .map(|o| o.handle);
            if let Some(handle) = target {
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |view, _, cx| view.dev_hover(&row, cx));
                });
            }
        }
        if !keys.is_empty() {
            let target: Option<gpui::AnyWindowHandle> = if keys_in_settings {
                crate::settings::window(cx).map(Into::into)
            } else {
                self.store
                    .ui
                    .focused_window_id
                    .clone()
                    .and_then(|id| self.open.get(&id))
                    .map(|o| o.handle.into())
            };
            if let Some(handle) = target {
                let typed = std::mem::take(&mut keys);
                cx.defer(move |cx| {
                    // Not handle.update: that holds the window's view, which the keys' own handlers update.
                    let _ = cx.update_window(handle, move |_, window, cx| {
                        for key in &typed {
                            let parsed =
                                gpui::Keystroke::parse_with_os(key, gpui::OperatingSystem::Mac)
                                    .ok();
                            if let Some(keystroke) = parsed {
                                window.dispatch_keystroke(keystroke.clone(), cx);
                                window.dispatch_event(
                                    gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }),
                                    cx,
                                );
                            }
                        }
                    });
                });
            }
        }
        self.engine.flush();
        self.engine.release_icons(cx);
        let _save = crate::diagnostics::span("save");
        if !self.quitting
            && let Some(saver) = &mut self.saver
        {
            if let Err(error) = saver.tick(&self.store) {
                eprintln!("bay: the session couldn't be saved: {error}");
            }
            let report = saver.take_report();
            if report.failed > 0 {
                crate::diagnostics::add("session_saves_failed", report.failed);
                crate::telemetry::emit(
                    "log",
                    serde_json::json!({"level":"error","message":"Session save failed"}),
                );
            }
            if report.recovered > 0 {
                crate::diagnostics::add("session_saves_recovered", report.recovered);
            }
        }
        if changed {
            self.changed(cx);
        }
    }
}

/// A page's report only its pane draws: its load's progress, the link under the pointer, its blocked requests, its
/// full screen, whether it answers, and a swipe's capsule as it moves. No other part of the app acts on these.
fn pane_report(event: &PageEvent) -> bool {
    match event {
        PageEvent::Progress(_)
        | PageEvent::Status(_)
        | PageEvent::HttpForbidden(_)
        | PageEvent::ContentBlocked { .. }
        | PageEvent::Fullscreen(_)
        | PageEvent::Unresponsive(_) => true,
        PageEvent::Swipe { phase, .. } => phase == "began" || phase == "changed",
        _ => false,
    }
}

fn log_unhandled(effect: &bay_state::store::Effect) {
    eprintln!("bay: not handled yet: {effect:?}");
}

/// A window to open once the shell's update is over, with the profiles to show in it.
struct Pending {
    spec: WindowSpec,
    profile: Option<(String, Vec<String>)>,
    private_moves: Vec<host::adoption::PrivateMove>,
}

fn failed_window(
    shell: &Entity<Shell>,
    id: &str,
    moves: &[host::adoption::PrivateMove],
    cx: &mut App,
) {
    shell.update(cx, |s, cx| {
        for token in s
            .pending_offers
            .failed_window(&mut s.store, &mut s.windows, id, moves)
        {
            host::release_page_offer(&token);
        }
        s.changed(cx);
    });
}

/// The shell update has ended. Build the first frame and register the host on this turn
/// so the shell can mount the restored page before the next display update.
fn open_window(shell: &Entity<Shell>, pending: Pending, cx: &mut App) {
    let Pending {
        spec,
        profile,
        private_moves,
    } = pending;
    if shell.read(cx).quitting || !shell.read(cx).store.windows.contains_key(&spec.id) {
        return;
    }
    let chrome = {
        let store = &shell.read(cx).store;
        let tab = spec
            .incognito
            .then(|| store.tabs.values().find(|t| t.window_id == spec.id))
            .flatten();
        host::make_window(
            &spec.id,
            &spec.profile,
            spec.incognito,
            spec.small,
            tab.filter(|t| private_moves.iter().any(|m| m.tab == t.id && m.has_page))
                .map_or("", |t| t.id.as_str()),
            tab.and_then(|t| t.adopt_id.as_deref()).unwrap_or(""),
        )
    };
    let Some(chrome) = chrome else {
        eprintln!("bay: the engine made no window for {}", spec.id);
        failed_window(shell, &spec.id, &private_moves, cx);
        return;
    };
    let centered = if spec.small {
        Some(spec.small_size)
    } else if spec.frame.is_none() {
        spec.size.map(Some)
    } else {
        None
    };
    chrome.place(spec.frame, centered);
    chrome.set_title(&spec.title);
    if let Some((profile, neighbours)) = &profile {
        chrome.set_profile(profile, neighbours);
    }
    let options = host::window_options(&chrome);
    let id = spec.id.clone();
    let view_shell = shell.clone();
    let mount_moves = private_moves.clone();
    let handle = host::open_window(cx, &chrome, options, move |window, cx| {
        let view = cx.new(|cx| BrowserWindow::new(view_shell.clone(), id.clone(), window, cx));
        view_shell.update(cx, |shell, cx| {
            shell.mount_initial_pages(&id, window, &mount_moves, cx);
        });
        view
    });
    if shell.read(cx).quitting || !shell.read(cx).store.windows.contains_key(&spec.id) {
        if let Ok(handle) = handle {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
        chrome.close();
        return;
    }
    let handle = match handle {
        Ok(handle) => handle,
        Err(error) => {
            eprintln!("bay: GPUI couldn't draw in the engine's window: {error:#}");
            chrome.close();
            failed_window(shell, &spec.id, &private_moves, cx);
            return;
        }
    };
    if !host::route_window(&chrome) {
        eprintln!("bay: the window's input couldn't be routed to GPUI");
    }
    // Initial pages are already mounted and laid out on Frame #1 synchronously inside
    // open_window_sync, so ordinary windows can show immediately with no blank flash.
    // Only windows growing from a dragged tab need to stay hidden at alpha 0 until the
    // grow-panel animation runs on the next frame.
    let grow = std::rc::Rc::new(std::cell::Cell::new(
        shell.update(cx, |shell, _| shell.grow_from.remove(&spec.id)),
    ));
    let hold = grow.get().is_some();
    if hold {
        chrome.set_alpha(0.);
        let reveal = {
            let shell = shell.clone();
            let id = spec.id.clone();
            move |cx: &mut App| {
                if let Some(point) = grow.take()
                    && crate::motion::grow_window(&shell, &id, point, cx)
                {
                    return;
                }
                if let Some(open) = shell.read(cx).open.get(&id) {
                    open.chrome.set_alpha(1.);
                }
            }
        };
        let again = reveal.clone();
        let _ = handle.update(cx, |_, window, _| {
            window.on_next_frame(move |_, cx| reveal(cx));
        });
        // Content that doesn't come within the timeout shows the window anyway.
        cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(600))
                .await;
            cx.update(again);
        })
        .detach();
    }
    chrome.show(shell.read(cx).store.ui.focused_window_id.as_deref() == Some(spec.id.as_str()));
    shell.update(cx, |shell, cx| {
        if shell.store.windows.contains_key(&spec.id) {
            shell.open.insert(
                spec.id,
                Open {
                    chrome,
                    handle,
                    private_moves,
                },
            );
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
    host::desktop::set_appearance(mode);
}

/// Where a shell change goes from a window: the window's own handlers call this, then the windows and pages follow.
pub fn update_store(shell: &Entity<Shell>, cx: &mut App, change: impl FnOnce(&mut Browser)) {
    shell.update(cx, |shell, cx| {
        change(&mut shell.store);
        shell.changed(cx);
    });
}

static REFRESH: std::sync::Mutex<Option<UnboundedSender<()>>> = std::sync::Mutex::new(None);
static UI_PREWARMED: std::sync::Once = std::sync::Once::new();

fn start_refresh_channel(cx: &mut App) {
    let (tx, mut rx) = unbounded::<()>();
    if let Ok(mut slot) = REFRESH.lock() {
        *slot = Some(tx);
    }
    cx.spawn(async move |cx| {
        while rx.next().await.is_some() {
            while rx.try_recv().is_ok() {}
            cx.update(|cx| cx.refresh_windows());
        }
    })
    .detach();
}

fn prewarm_ui_resources() {
    UI_PREWARMED.call_once(|| {
        crate::platform::desktop::prewarm();
        let mut symbols: Vec<(&'static str, f32, u16)> = vec![
            // Browser sidebar, toolbar, and Little Bay chrome
            ("sidebar.left", 14.0, 400),
            ("chevron.left", 14.0, 400),
            ("chevron.right", 14.0, 400),
            ("arrow.clockwise", 14.0, 400),
            ("plus", 14.0, 400),
            ("plus", 13.0, 400),
            ("xmark", 12.0, 400),
            ("magnifyingglass", 12.0, 400),
            ("magnifyingglass", 13.0, 400),
            ("ellipsis", 14.0, 400),
            ("globe", 13.0, 400),
            ("chevron.down", 9.0, 600),
            ("folder", 14.0, 400),
            ("link", 14.0, 400),
            ("checkmark", 14.0, 400),
            ("arrow.up.left.and.arrow.down.right", 13.0, 400),
            // Settings toolbar and General pane
            ("chevron.left", 13.0, 600),
            ("chevron.right", 13.0, 600),
            ("checkmark.seal.fill", 20.0, 400),
            ("safari", 20.0, 400),
        ];
        for section in bay_runtime::settings_nav::SECTIONS {
            symbols.push((section.look().icon, 11.0, 600));
        }
        bay_widgets::prewarm_symbols(&symbols);
    });
}

fn prewarm_text_system(cx: &App) {
    let text_system = cx.text_system().clone();
    cx.background_executor()
        .spawn(async move {
            let ui = bay_widgets::tokens::ui_font();
            let mono = bay_widgets::tokens::mono_font();
            let tnum = gpui::FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]));
            let mut ui_medium = gpui::font(ui);
            ui_medium.weight = gpui::FontWeight::MEDIUM;
            let mut ui_semibold = gpui::font(ui);
            ui_semibold.weight = gpui::FontWeight::SEMIBOLD;
            let mut ui_bold = gpui::font(ui);
            ui_bold.weight = gpui::FontWeight::BOLD;
            let mut ui_tnum = gpui::font(ui);
            ui_tnum.features = tnum.clone();
            let mut ui_semibold_tnum = ui_semibold.clone();
            ui_semibold_tnum.features = tnum;
            let mut mono_medium = gpui::font(mono);
            mono_medium.weight = gpui::FontWeight::MEDIUM;
            text_system.prewarm_fonts(&[
                gpui::font(ui),
                ui_medium,
                ui_semibold,
                ui_bold,
                ui_tnum,
                ui_semibold_tnum,
                gpui::font(mono),
                mono_medium,
            ]);
            prewarm_ui_resources();
        })
        .detach();
}

/// Queues a redraw after a native or background callback, including callbacks delivered during a GPUI update.
pub(crate) fn refresh_later() {
    if let Ok(slot) = REFRESH.lock()
        && let Some(sender) = slot.as_ref()
    {
        let _ = sender.unbounded_send(());
    }
}

/// Releases GPUI before the embedded host's UI loop and service session shut down.
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) fn stop() {
    crate::sync::stop();
    let app = APP.with_borrow_mut(Option::take);
    drop(app);
    if let Ok(mut slot) = REFRESH.lock() {
        *slot = None;
    }
    KICK.with_borrow_mut(|slot| *slot = None);
}

/// A GPUI-style key ("cmd-shift-k", "alt-left", "cmd--") as the native key simulator takes it: {key, modifiers}.
fn native_press(spec: &str) -> serde_json::Value {
    let (mods, key) = match spec.strip_suffix("--") {
        Some(rest) => (rest, "-"),
        None => spec.rsplit_once('-').unwrap_or(("", spec)),
    };
    let modifiers: Vec<&str> = mods
        .split('-')
        .filter_map(|m| match m {
            "cmd" => Some("command"),
            "shift" => Some("shift"),
            "alt" | "opt" => Some("option"),
            "ctrl" => Some("control"),
            _ => None,
        })
        .collect();
    serde_json::json!({ "key": key, "modifiers": modifiers })
}
