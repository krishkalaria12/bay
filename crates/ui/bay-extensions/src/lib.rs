//! The extensions in the browser window (components/extensions state.ts, store.ts, bridge.ts, actions.ts, service.ts):
//! each profile's list from the engine, the toolbar's action states, the action popup, the install and pin dialogs and
//! the side panels, and the engine's reports that change them. The decisions are bay-runtime's (extensions); the
//! toolbar (toolbar.rs), the dialogs over the window (overlays.rs) and the side panel (side_panel.rs) draw them.

mod dev;
mod install;
mod menus;
pub mod overlays;
mod pages;
pub mod search;
pub mod side_panel;
pub mod toolbar;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use bay_platform::extensions as engine;
use bay_platform::shell::PageView;
use bay_runtime::extensions::service::{ActionPoll, Service};
use bay_runtime::extensions::side_panels::{PanelContext, SidePanels};
use bay_runtime::extensions::web_store::{
    STORE_SCRIPT, StoreContext, StorePages, StoreRequest, removed_id,
};
use bay_runtime::extensions::{
    self as model, ActionState, Activation, Anchor, Extension, Lists, MenuLine,
};
use bay_runtime::settings_panes::extensions::remove_message;
use bay_state::Browser;
use bay_state::store::NewTab;
use bay_widgets::MenuItem;
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{App, BorrowAppContext, Global, Image, NativeView};
use serde_json::{Value, json};

use bay_host::{AppHost, HostExt};
use bay_platform::LivePage;
use bay_runtime::prompts::dialog::ConfirmOptions;
use std::rc::Rc;

/// Live tab access outside a browser update, plus the app's plugin toolbar contributions.
pub trait ExtensionsHost: AppHost {
    fn page<'a>(&self, tab: &str, cx: &'a App) -> Option<LivePage<'a>>;
    fn browser_id(&self, tab: &str, cx: &App) -> i64;
    fn changed(&self, cx: &mut App);
    fn manage_extensions(&self, cx: &mut App);
    fn action_requests(&self, count: usize);
    fn plugin_count(&self) -> usize;
    fn plugin_buttons(&self, window: &str, r: &bay_theme::design::Roles) -> Vec<gpui::AnyElement>;
}

/// The window extensions show their buttons and side panel in.
pub trait ExtensionsWindow: Sized + 'static {
    fn window_id(&self) -> &str;
    /// Whether the window casts, which has a button before the extensions'.
    fn has_cast(&self, cx: &App) -> bool;
    fn cast_button(&self, r: &bay_theme::design::Roles, cx: &App) -> Option<gpui::AnyElement>;
}

type Host = Rc<dyn ExtensionsHost>;

pub use dev::{describe, dev};
pub use install::{
    SETTINGS_WINDOW, add_from_web_store, cancel_install, confirm_install, load_unpacked,
};
pub use menus::{
    close_pin_dialog, command, extension_menu, menu_bar_items, menu_bar_items_for_window,
    open_pin_dialog, overflow_menu,
};
pub use pages::page_event;
use pages::{drop_page, page_view};

/// Where an extension page's events are told apart from the tabs': its views' tokens start here.
const FIRST_TOKEN: u64 = 1 << 40;

/// What comes back from the engine to the app's queue.
enum Msg {
    Event(String, String),
    Listed {
        period: Option<u64>,
        profile: String,
        changed: bool,
        answer: Option<String>,
    },
    Engines {
        profile: String,
        answer: Option<String>,
    },
    /// A change went through (or not): the profile is read again.
    Changed {
        profile: String,
        answer: Option<String>,
    },
    Installed {
        period: Option<u64>,
        generation: u64,
        profile: String,
        answer: Option<String>,
    },
    /// A Chrome Web Store page's Remove.
    Store {
        request: StoreRequest,
        answer: Option<String>,
    },
    Measured {
        window_id: String,
        url: String,
        answer: Option<String>,
    },
}

/// An action popup (store.ts popup).
#[derive(Clone, Debug)]
pub struct Popup {
    pub window_id: String,
    /// The engine profile its page runs in.
    pub page_profile: String,
    pub extension_id: String,
    pub url: String,
    pub anchor: Anchor,
    /// The page's size once measured; until then it doesn't show.
    pub size: Option<(f32, f32)>,
    /// The tab it opened on: it closes when the window shows another (as Chrome's).
    pub opened_on: Option<String>,
}

/// The install dialog (store.ts InstallRequest).
#[derive(Clone, Debug, PartialEq)]
pub struct InstallRequest {
    pub window_id: String,
    pub profile: String,
    pub unpacked: bool,
    pub status: InstallStatus,
    pub name: String,
    pub icon: Option<String>,
    pub path: String,
    pub warnings: Vec<String>,
    pub error: Option<String>,
    /// The engine's question: its request id and kind ("install", "re-enable", "permissions"…).
    pub prompt: Option<(String, String)>,
    store_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InstallStatus {
    Ready,
    Installing,
    Error,
}

/// A popup's or side panel's page view.
struct ExtensionPage {
    page: PageView,
    native: NativeView,
    token: u64,
    url: String,
    profile: String,
}

struct PendingInstall {
    profile: String,
    id: String,
    period: u64,
    deadline: f64,
}

#[derive(PartialEq)]
struct ActivePage {
    tab: Option<String>,
    token: Option<u64>,
}

struct ExtensionsState {
    host: Host,
    sender: UnboundedSender<Msg>,
    pub lists: Lists,
    action_revision: u64,
    /// The action states by tab page (browser id), and what each window's buttons last showed.
    pub actions: HashMap<i64, HashMap<String, ActionState>>,
    pub held: HashMap<(String, String), ActionState>,
    pub popup: Option<Popup>,
    pub install: Option<InstallRequest>,
    /// The window showing Pin Extensions.
    pub pin_dialog: Option<String>,
    pub panels: SidePanels,
    service: Service,
    store_pages: StorePages,
    /// Profiles whose list is being read.
    loading: HashSet<String>,
    // An accepted store prompt is not a completed install. Await the updated list.
    store_pending: Vec<PendingInstall>,
    /// Popup and side panel pages, by "popup:<window>" and "panel:<window>".
    pages: HashMap<String, ExtensionPage>,
    next_token: u64,
    /// Each window's active tab as last seen.
    active: HashMap<String, ActivePage>,
    last_panel_poll: f64,
    action_poll: ActionPoll,
    focused: Option<String>,
    app_active: bool,
    /// Each window's panel as drawn, and the drag of its edge.
    drawn: HashMap<String, side_panel::Drawn>,
    resize: HashMap<String, side_panel::Resize>,
    /// Wakes the clock: what it waits for may have changed.
    clock: UnboundedSender<()>,
}

impl Global for ExtensionsState {}

thread_local! {
    /// The lists again, for the menu bar, which is built without the app's globals.
    static MENU_LISTS: RefCell<Lists> = RefCell::new(Lists::new());
    /// The toolbar buttons' frames in their windows, by "window|extension" ("window|*" the puzzle), as last painted.
    static ANCHORS: RefCell<HashMap<String, Anchor>> = RefCell::new(HashMap::new());
    /// Icons decoded from their data: addresses.
    static IMAGES: RefCell<HashMap<String, Option<Arc<Image>>>> = RefCell::new(HashMap::new());
    /// Whether the clock polled the actions when it last slept, for the checks.
    static POLLING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn set_anchor(key: String, anchor: Anchor) {
    ANCHORS.with_borrow_mut(|a| a.insert(key, anchor));
}

fn anchor(window_id: &str, extension_id: &str) -> Anchor {
    ANCHORS.with_borrow(|a| {
        a.get(&format!("{window_id}|{extension_id}"))
            .or_else(|| a.get(&format!("{window_id}|*")))
            .copied()
            .unwrap_or(Anchor::OFF_TOOLBAR)
    })
}

/// Where a Site Controls tile was last painted, kept apart from the toolbar's button for the same extension.
pub fn tile_key(window_id: &str, extension_id: &str) -> String {
    format!("{window_id}|tile|{extension_id}")
}

pub fn tile_anchor(window_id: &str, extension_id: &str) -> Anchor {
    ANCHORS
        .with_borrow(|a| a.get(&tile_key(window_id, extension_id)).copied())
        .unwrap_or_else(|| anchor(window_id, extension_id))
}

/// An icon as GPUI draws it, from its data: address.
pub fn icon(url: &str) -> Option<Arc<Image>> {
    if url.is_empty() {
        return None;
    }
    IMAGES.with_borrow_mut(|cache| {
        if cache.len() >= 64
            && !cache.contains_key(url)
            && let Some(old) = cache.keys().next().cloned()
        {
            cache.remove(&old);
        }
        cache
            .entry(url.to_owned())
            .or_insert_with(|| {
                use base64::Engine as _;
                let (mime, data) = bay_runtime::settings_panes::extensions::data_url_bytes(url)?;
                let format = match mime.as_str() {
                    "image/png" => gpui::ImageFormat::Png,
                    "image/jpeg" => gpui::ImageFormat::Jpeg,
                    "image/webp" => gpui::ImageFormat::Webp,
                    "image/gif" => gpui::ImageFormat::Gif,
                    "image/svg+xml" => gpui::ImageFormat::Svg,
                    _ => return None,
                };
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(data.trim())
                    .ok()?;
                Some(Arc::new(Image::from_bytes(format, bytes)))
            })
            .clone()
    })
}

fn state(cx: &App) -> Option<&ExtensionsState> {
    cx.try_global::<ExtensionsState>()
}

fn with<R>(cx: &mut App, f: impl FnOnce(&mut ExtensionsState) -> R) -> Option<R> {
    cx.has_global::<ExtensionsState>()
        .then(|| cx.update_global::<ExtensionsState, R>(|s, _| f(s)))
}

/// An extension in a profile's list (findExtension).
fn find(cx: &App, profile: &str, id: &str) -> Option<Extension> {
    let list = state(cx)?.lists.get(profile)?;
    list.iter().find(|x| x.id == id).cloned()
}

/// A profile's extensions, as last read; None before they are.
pub fn list(cx: &App, profile: &str) -> Option<Vec<Extension>> {
    state(cx)?.lists.get(profile).cloned()
}

/// The extensions a window shows.
pub fn window_extensions(cx: &App, b: &Browser, window_id: &str) -> Vec<Extension> {
    state(cx)
        .map(|s| {
            model::window_extensions(&s.lists, b, window_id)
                .into_iter()
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

// MARK: Starting

/// Starts the extensions: the engine's reports are listened to, and the clock runs (bridge.ts startExtensionsBridge).
pub fn start(host: Host, cx: &mut App) {
    let (sender, mut inbound) = unbounded::<Msg>();
    let (clock, mut woken) = unbounded::<()>();
    let to = sender.clone();
    engine::on_event(move |name, json| {
        let _ = to.unbounded_send(Msg::Event(name.to_owned(), json.to_owned()));
    });
    cx.set_global(ExtensionsState {
        host: host.clone(),
        sender,
        lists: Lists::new(),
        action_revision: 0,
        actions: HashMap::new(),
        held: HashMap::new(),
        popup: None,
        install: None,
        pin_dialog: None,
        panels: SidePanels::default(),
        service: Service::default(),
        store_pages: StorePages::default(),
        loading: HashSet::new(),
        store_pending: Vec::new(),
        pages: HashMap::new(),
        next_token: FIRST_TOKEN,
        active: HashMap::new(),
        last_panel_poll: 0.,
        action_poll: ActionPoll::default(),
        focused: None,
        app_active: std::env::var("BAY_BACKGROUND").as_deref() != Ok("1"),
        drawn: HashMap::new(),
        resize: HashMap::new(),
        clock,
    });
    cx.spawn(async move |cx| {
        while let Some(msg) = inbound.next().await {
            cx.update(|cx| {
                handle(msg, cx);
                wake(cx);
            });
        }
    })
    .detach();
    // The clock sleeps until its next read, reconciliation or poll, or until woken.
    cx.spawn(async move |cx| {
        loop {
            match cx.update(|cx| next_wait(cx)) {
                Some(wait) => {
                    let timer = cx.background_executor().timer(wait);
                    futures::future::select(timer, woken.next()).await;
                }
                None => {
                    if woken.next().await.is_none() {
                        return;
                    }
                }
            }
            while woken.try_recv().is_ok() {}
            cx.update(tick);
        }
    })
    .detach();
    let profiles =
        cx.update_global::<ExtensionsState, _>(|s, cx| s.service.profiles_to_read(host.store(cx)));
    for profile in profiles {
        refresh(&profile, false, cx);
    }
}

fn now(cx: &App) -> f64 {
    state(cx).map_or(0., |s| s.host.store(cx).now())
}

/// Wakes the clock to look again at what it waits for.
fn wake(cx: &App) {
    if let Some(s) = state(cx) {
        let _ = s.clock.unbounded_send(());
    }
}

/// How long the clock sleeps; None until woken.
fn next_wait(cx: &App) -> Option<Duration> {
    let s = state(cx)?;
    let b = s.host.store(cx);
    let panels = s.app_active && !s.panels.wanted().is_empty();
    let actions = s.app_active
        && model::action_windows(&s.lists, b, popup_ids(s), true)
            .next()
            .is_some();
    POLLING.set(panels || actions);
    let at = model::service::next_wake(s.service.next_due(), panels, s.last_panel_poll)
        .into_iter()
        .chain(actions.then_some(s.action_poll.next))
        .reduce(f64::min)?;
    Some(Duration::from_secs_f64((at - b.now()).max(0.) / 1000.) + Duration::from_millis(1))
}

fn tick(cx: &mut App) {
    let now = now(cx);
    let Some(due) = with(cx, |s| s.service.due(now)) else {
        return;
    };
    for profile in due.refresh {
        refresh(&profile, false, cx);
    }
    for profile in due.reconcile {
        reconcile(&profile, cx);
    }
    if state(cx).is_some_and(|s| s.app_active && now >= s.action_poll.next) {
        read_actions(cx, true);
    }
    let poll_panels = with(cx, |s| {
        let due = !s.panels.wanted().is_empty()
            && model::service::actions_due(s.app_active, s.last_panel_poll, now);
        if due {
            s.last_panel_poll = now;
        }
        due
    });
    if poll_panels == Some(true) {
        sync_panels(cx);
    }
}

/// Background windows keep engine events, but stop polling toolbar actions and side panels.
pub fn set_active(active: bool, cx: &mut App) {
    let resumed = with(cx, |s| {
        let resumed = active && !s.app_active;
        s.app_active = active;
        if resumed {
            s.last_panel_poll = 0.;
        }
        resumed
    });
    if resumed == Some(true) {
        refresh_actions(cx);
        sync_panels(cx);
    }
    wake(cx);
}

/// Follows the store (the host's sync): new windows' profiles are read, a popup closes when its window shows another
/// tab, and a window's panel and actions follow its tab.
pub fn follow<'a>(b: &Browser, page: impl Fn(&str) -> Option<LivePage<'a>>, cx: &mut App) {
    if !cx.has_global::<ExtensionsState>() {
        return;
    }
    let active: HashMap<_, _> = b
        .windows
        .keys()
        .map(|w| {
            let tab = b.active_tab_id(w, None);
            // A page can mount or be replaced without changing the tab ID.
            let token = tab.as_deref().and_then(&page).map(|live| live.document.0);
            (w.clone(), ActivePage { tab, token })
        })
        .collect();
    let (due, sender) = cx.update_global::<ExtensionsState, _>(|s, _| {
        (
            s.store_pages
                .follow(b, |id| page(id).map(|live| live.document)),
            s.sender.clone(),
        )
    });
    for request in due {
        let sender = sender.clone();
        let tab_id = request.context.tab_id.clone();
        let done = move |answer| {
            let _ = sender.unbounded_send(Msg::Store { request, answer });
        };
        match page(&tab_id) {
            Some(page) => page.view.evaluate(STORE_SCRIPT, done),
            None => done(None),
        }
    }
    let (profiles, needs_refresh) = cx.update_global::<ExtensionsState, _>(|s, _| {
        let profiles = s.service.profiles_to_read(b);
        let moved = active != s.active || s.focused != b.ui.focused_window_id;
        let had_ui = s.popup.is_some()
            || !s.pages.is_empty()
            || !s.actions.is_empty()
            || !s.held.is_empty()
            || s.lists.values().any(|l| !l.is_empty());
        if moved {
            s.focused.clone_from(&b.ui.focused_window_id);
            // A window gone takes its popup, panel and pages with it.
            let gone: Vec<String> = s
                .active
                .keys()
                .filter(|w| !active.contains_key(*w))
                .cloned()
                .collect();
            for w in gone {
                s.panels.forget(&w);
                s.drawn.remove(&w);
                s.held.retain(|(window_id, _), _| *window_id != w);
                let prefix = format!("{w}|");
                ANCHORS.with_borrow_mut(|a| a.retain(|key, _| !key.starts_with(&prefix)));
                s.pages.remove(&format!("popup:{w}"));
                s.pages.remove(&format!("panel:{w}"));
            }
            if let Some(p) = &s.popup
                && active
                    .get(&p.window_id)
                    .and_then(|page| page.tab.as_deref())
                    != p.opened_on.as_deref()
            {
                s.popup = None;
            }
            s.active = active;
        }
        (profiles, moved && had_ui)
    });
    for profile in profiles {
        refresh(&profile, false, cx);
    }
    if needs_refresh {
        cx.defer(|cx| {
            refresh_actions(cx);
            sync_panels(cx);
            cx.refresh_windows();
        });
    }
    wake(cx);
}

// MARK: The engine's reports

fn handle(msg: Msg, cx: &mut App) {
    match msg {
        Msg::Event(name, json) => {
            let payload: Value = serde_json::from_str(&json).unwrap_or_default();
            event(&name, &payload, cx);
        }
        Msg::Listed {
            period,
            profile,
            changed,
            answer,
        } => listed(&profile, changed, answer, period, cx),
        Msg::Engines { profile, answer } => engines(&profile, answer, cx),
        Msg::Changed { profile, answer } => {
            if let Some(error) = error_of(answer.as_deref()) {
                eprintln!("bay: an extension couldn't be changed: {error}");
            }
            refresh(&profile, false, cx);
        }
        Msg::Store { request, answer } => store_remove(request, answer.as_deref(), cx),
        Msg::Installed {
            period,
            generation,
            profile,
            answer,
        } => install::installed(generation, &profile, answer, period, cx),
        Msg::Measured {
            window_id,
            url,
            answer,
        } => pages::measured(&window_id, &url, answer, cx),
    }
}

fn error_of(answer: Option<&str>) -> Option<String> {
    let value: Value = serde_json::from_str(answer?).ok()?;
    value
        .get("error")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn event(name: &str, payload: &Value, cx: &mut App) {
    match name {
        "actionsChanged" if state(cx).is_some_and(|s| s.app_active) => refresh_actions(cx),
        "changed" => {
            let profile = payload
                .get("profile")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            refresh(&profile, true, cx);
        }
        "tabs" => {
            let request = model::tabs::TabsRequest::parse(payload);
            let Some(host) = state(cx).map(|s| s.host.clone()) else {
                return;
            };
            host.edit(cx, |b| model::tabs::open_requested_tab(b, &request));
        }
        "installPrompt" => install::install_prompt(payload, cx),
        "sidePanel" => {
            let browser_id = payload
                .get("browserId")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let extension_id = payload
                .get("extensionId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let open = payload
                .get("open")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let Some(window_id) = window_of_browser(browser_id, cx) else {
                return;
            };
            if open {
                open_side_panel(&window_id, &extension_id, cx);
            } else {
                close_side_panel(&window_id, Some(&extension_id), cx);
            }
        }
        _ => {}
    }
}

/// Remove on a Chrome Web Store page: the app's own question, and the page waits for the next.
fn store_remove(request: StoreRequest, answer: Option<&str>, cx: &mut App) {
    let Some(host) = state(cx).map(|s| s.host.clone()) else {
        return;
    };
    let current = host.page(&request.context.tab_id, cx).and_then(|live| {
        StoreContext::capture(host.store(cx), &request.context.tab_id, live.document)
    });
    if with(cx, |s| s.store_pages.answered(&request, current.as_ref())) != Some(true) {
        return;
    }
    let profile = request.context.profile;
    if let Some(ext) = removed_id(answer).and_then(|id| find(cx, &profile, &id)) {
        remove(&profile, &ext, false, cx);
    }
    // No answer: the page is gone or can't run it, and waits for its next load.
    if answer.is_some() {
        host.changed(cx);
    }
}

/// The window whose tab has this page.
fn window_of_browser(browser_id: i64, cx: &App) -> Option<String> {
    let host = &state(cx)?.host;
    host.store(cx)
        .tabs
        .values()
        .find(|t| host.browser_id(&t.id, cx) == browser_id && browser_id != 0)
        .map(|t| t.window_id.clone())
        .filter(|w| host.store(cx).windows.contains_key(w))
}

// MARK: Lists

/// Reads a profile's extensions from the engine (refreshExtensions); `changed`: the engine said they changed.
pub fn refresh(profile: &str, changed: bool, cx: &mut App) {
    let Some(sender) = with(cx, |s| {
        (s.loading.insert(profile.to_owned()) || changed).then(|| s.sender.clone())
    })
    .flatten() else {
        return;
    };
    let key = profile.to_owned();
    let period = state(cx).and_then(|s| s.host.sharing_period());
    engine::call("list", profile, &json!({}), move |answer| {
        let _ = sender.unbounded_send(Msg::Listed {
            period,
            profile: key,
            changed,
            answer,
        });
    });
}

fn listed(profile: &str, changed: bool, answer: Option<String>, period: Option<u64>, cx: &mut App) {
    let value: Option<Value> = answer.and_then(|a| serde_json::from_str(&a).ok());
    let list = value.as_ref().and_then(Extension::parse_list);
    let now = now(cx);
    let Some(changed_list) = with(cx, |s| {
        s.loading.remove(profile);
        let Some(mut list) = list else {
            // The list stays as it was; the next change or command reads it again.
            if s.service.report(&format!("list:{profile}")) {
                eprintln!("bay: the extensions of {profile:?} couldn't be read: {value:?}");
            }
            return false;
        };
        model::sort_by_name(&mut list);
        let previous = s.lists.get(profile).cloned();
        s.store_pending.retain(|pending| {
            if pending.deadline < now || s.host.sharing_period() != Some(pending.period) {
                return false;
            }
            if pending.profile == profile
                && Some(pending.period) == period
                && list
                    .iter()
                    .any(|ext| ext.id == pending.id && ext.from_web_store)
            {
                s.host.finished(
                    period,
                    bay_host::FeatureOutcome::ExtensionInstalled {
                        unpacked: false,
                        success: true,
                    },
                );
                return false;
            }
            true
        });
        if previous.is_none() {
            s.host.finished(
                period,
                bay_host::FeatureOutcome::ExtensionsLoaded(
                    list.iter().filter(|e| e.enabled).count(),
                ),
            );
        }
        s.service
            .listed(profile, previous.as_deref(), &list, changed, now);
        let differs = previous.as_ref() != Some(&list);
        if differs {
            s.action_revision += 1;
        }
        MENU_LISTS.with_borrow_mut(|l| l.insert(profile.to_owned(), list.clone()));
        s.lists.insert(profile.to_owned(), list);
        differs
    }) else {
        return;
    };
    if !changed_list {
        // The optimistic pin or enable change may already match this reply.
        if changed {
            refresh_actions(cx);
        }
        return;
    }
    // A panel or popup whose extension the window no longer shows closes (bridge.ts startSidePanels).
    let host = state(cx).map(|s| s.host.clone());
    if let Some(host) = &host {
        let closing: Vec<String> = {
            let b = host.store(cx);
            let s = state(cx).expect("started");
            s.panels
                .wanted()
                .into_iter()
                .filter(|(w, e)| model::shown_in(&s.lists, b, w, e).is_none())
                .map(|(w, _)| w)
                .collect()
        };
        let popup_gone = {
            let b = host.store(cx);
            let s = state(cx).expect("started");
            s.popup.as_ref().is_some_and(|p| {
                model::shown_in(&s.lists, b, &p.window_id, &p.extension_id).is_none()
            })
        };
        with(cx, |s| {
            for w in closing {
                s.panels.close(&w, None);
            }
            if popup_gone {
                s.popup = None;
            }
        });
        // The menu bar's Extensions items follow.
        host.changed(cx);
    }
    refresh_actions(cx);
    cx.refresh_windows();
}

/// Changes an extension in the list at once, before the engine answers.
fn patch(cx: &mut App, profile: &str, id: &str, change: impl FnOnce(&mut Extension)) {
    with(cx, |s| {
        if let Some(x) = s
            .lists
            .get_mut(profile)
            .and_then(|l| l.iter_mut().find(|x| x.id == id))
        {
            change(x);
            s.action_revision += 1;
        }
    });
    cx.refresh_windows();
}

fn send_change(method: &str, profile: &str, args: Value, cx: &mut App) {
    let Some(sender) = state(cx).map(|s| s.sender.clone()) else {
        return;
    };
    let key = profile.to_owned();
    engine::call(method, profile, &args, move |answer| {
        let _ = sender.unbounded_send(Msg::Changed {
            profile: key,
            answer,
        });
    });
}

pub fn set_pinned(profile: &str, id: &str, pinned: bool, cx: &mut App) {
    patch(cx, profile, id, |x| x.pinned = pinned);
    send_change(
        "configure",
        profile,
        json!({ "id": id, "pinned": pinned }),
        cx,
    );
}

fn close_extension(profile: &str, id: &str, cx: &mut App) {
    let Some(s) = state(cx) else { return };
    let b = s.host.store(cx);
    let windows: HashSet<_> = b
        .windows
        .keys()
        .filter(|w| model::extension_profile(b, Some(w)) == profile)
        .cloned()
        .collect();
    with(cx, |s| {
        if s.popup
            .as_ref()
            .is_some_and(|p| p.extension_id == id && windows.contains(&p.window_id))
        {
            s.popup = None;
        }
        s.panels.close_of(id, |w| windows.contains(w));
    });
}

pub fn set_enabled(profile: &str, id: &str, enabled: bool, cx: &mut App) {
    if !enabled {
        close_extension(profile, id, cx);
    }
    patch(cx, profile, id, |x| x.enabled = enabled);
    send_change(
        "setEnabled",
        profile,
        json!({ "id": id, "enabled": enabled }),
        cx,
    );
}

/// Remove Extension…: asked first in the window, then its popup and panels close and it goes.
pub fn remove(profile: &str, ext: &Extension, confirmed: bool, cx: &mut App) {
    if !confirmed {
        let options = ConfirmOptions::new(
            &format!("Remove “{}”?", ext.name),
            remove_message(ext.from_web_store),
            "Remove",
        )
        .destructive();
        let (profile, ext) = (profile.to_owned(), ext.clone());
        return bay_host::host(cx).when_confirmed(
            options,
            cx,
            Box::new(move |cx| remove(&profile, &ext, true, cx)),
        );
    }
    close_extension(profile, &ext.id, cx);
    IMAGES.with_borrow_mut(|cache| cache.clear());
    patch(cx, profile, &ext.id, |x| x.enabled = false);
    send_change("uninstall", profile, json!({ "id": ext.id }), cx);
    cx.refresh_windows();
}

// MARK: Search engines (searchEngines.ts)

fn reconcile(profile: &str, cx: &mut App) {
    let Some(sender) = state(cx).map(|s| s.sender.clone()) else {
        return;
    };
    let key = profile.to_owned();
    engine::call("searchEngineList", profile, &json!({}), move |answer| {
        let _ = sender.unbounded_send(Msg::Engines {
            profile: key,
            answer,
        });
    });
}

fn engines(profile: &str, answer: Option<String>, cx: &mut App) {
    let value: Option<Value> = answer.and_then(|a| serde_json::from_str(&a).ok());
    let Some(list) = value.as_ref().and_then(|v| v.get("list")).cloned() else {
        // The engines stay as they were; the failure is reported once.
        if with(cx, |s| s.service.report(&format!("engines:{profile}"))) == Some(true) {
            eprintln!("bay: the extensions' search engines of {profile:?} couldn't be read");
        }
        return;
    };
    let Some(host) = with(cx, |s| {
        s.service.reconciled(profile);
        s.host.clone()
    }) else {
        return;
    };
    let found = model::search_engines::extension_engines_from_chrome(profile, &list);
    let current: Vec<Value> = host
        .store(cx)
        .settings
        .value("extensionSearchEngines")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if let Some(next) = model::search_engines::apply(&current, profile, found) {
        host.edit(cx, |b| {
            b.update_settings([("extensionSearchEngines".to_owned(), Value::Array(next))])
        });
    }
}

// MARK: Action states (actions.ts)

fn popup_ids(s: &ExtensionsState) -> Option<(&str, &str)> {
    s.popup
        .as_ref()
        .map(|p| (p.window_id.as_str(), p.extension_id.as_str()))
}

/// Events, focus changes and tab switches update every visible toolbar.
pub fn refresh_actions(cx: &mut App) {
    read_actions(cx, false);
}

fn read_actions(cx: &mut App, fallback: bool) {
    let Some(s) = state(cx) else {
        return;
    };
    let host = &s.host;
    let b = host.store(cx);
    let now = b.now();
    let mut ready = true;
    let mut requests = 0;
    let asked: Vec<_> = model::action_windows(&s.lists, b, popup_ids(s), fallback)
        .filter_map(|(window, ids)| {
            let tab = b.active_tab_id(window, None)?;
            let id = host.browser_id(&tab, cx);
            ready &= id != 0;
            if id != 0 && !model::is_private(b, window) {
                requests += 1;
            }
            (id != 0).then_some((id, ids))
        })
        .collect();
    if requests != 0 {
        host.action_requests(requests);
    }
    let answers: Vec<_> = asked
        .iter()
        .filter_map(|(id, ids)| Some((*id, search::states(*id, ids)?)))
        .collect();
    ready &= answers.len() == asked.len();
    let changed = with(cx, |s| {
        let before = s.actions.len();
        // Only the current page in each window draws an action. A fallback
        // reads just one window and cannot evict the other windows' answers.
        if !fallback && before != 0 {
            s.actions
                .retain(|id, _| asked.iter().any(|(page, _)| page == id));
        }
        let mut changed = s.actions.len() != before;
        for (browser_id, states) in answers {
            if s.actions.get(&browser_id) != Some(&states) {
                s.actions.insert(browser_id, states);
                changed = true;
            }
        }
        s.action_poll.refreshed(now, fallback && ready && !changed);
        if changed {
            s.action_revision += 1;
            let current: HashSet<_> = s
                .actions
                .values()
                .flat_map(|states| states.values().map(|a| a.icon.as_str()))
                .chain(s.lists.values().flatten().flat_map(|e| {
                    [Some(e.icon.as_str()), e.action_icon.as_deref()]
                        .into_iter()
                        .flatten()
                }))
                .collect();
            IMAGES.with_borrow_mut(|cache| cache.retain(|url, _| current.contains(url.as_str())));
        }
        changed
    });
    if changed == Some(true) {
        cx.refresh_windows();
    }
}

// MARK: Side panels (sidePanels.ts)

struct WindowFacts {
    browser_id: i64,
    private: bool,
    profile: String,
    page_profile: String,
}

fn window_facts(cx: &App, window_id: &str) -> Option<WindowFacts> {
    let host = &state(cx)?.host;
    let b = host.store(cx);
    b.windows.get(window_id)?;
    Some(WindowFacts {
        browser_id: b
            .active_tab_id(window_id, None)
            .map_or(0, |t| host.browser_id(&t, cx)),
        private: model::is_private(b, window_id),
        profile: model::extension_profile(b, Some(window_id)),
        page_profile: model::page_profile(b, window_id),
    })
}

fn shown(cx: &App, window_id: &str, extension_id: &str) -> Option<Extension> {
    let s = state(cx)?;
    let b = s.host.store(cx);
    model::shown_in(&s.lists, b, window_id, extension_id).cloned()
}

fn sync_panel(window_id: &str, cx: &mut App) {
    let Some(facts) = window_facts(cx, window_id) else {
        with(cx, |s| s.panels.forget(window_id));
        return;
    };
    let wanted = state(cx).and_then(|s| s.panels.wanted_in(window_id).map(str::to_owned));
    let Some(extension_id) = wanted else {
        return;
    };
    let ext = shown(cx, window_id, &extension_id);
    let changed = with(cx, |s| {
        s.panels.sync(
            window_id,
            PanelContext {
                browser_id: facts.browser_id,
                private: facts.private,
                profile: facts.profile,
                page_profile: facts.page_profile,
                shown: ext.as_ref(),
            },
            engine::side_panel_url,
        )
    });
    if changed == Some(true) {
        cx.refresh_windows();
    }
}

fn sync_panels(cx: &mut App) {
    let windows: Vec<String> = state(cx)
        .map(|s| s.panels.wanted().into_iter().map(|(w, _)| w).collect())
        .unwrap_or_default();
    for w in windows {
        sync_panel(&w, cx);
    }
}

pub fn open_side_panel(window_id: &str, extension_id: &str, cx: &mut App) {
    let shown_in = shown(cx, window_id, extension_id).is_some();
    if with(cx, |s| s.panels.open(window_id, extension_id, shown_in)) == Some(true) {
        sync_panel(window_id, cx);
    }
    wake(cx);
}

pub fn close_side_panel(window_id: &str, extension_id: Option<&str>, cx: &mut App) {
    with(cx, |s| s.panels.close(window_id, extension_id));
    cx.refresh_windows();
}

pub fn toggle_side_panel(window_id: &str, extension_id: &str, cx: &mut App) {
    let shown_in = shown(cx, window_id, extension_id).is_some();
    if with(cx, |s| s.panels.toggle(window_id, extension_id, shown_in)) == Some(true) {
        sync_panel(window_id, cx);
    }
    wake(cx);
    cx.refresh_windows();
}

// MARK: Actions and popups (state.ts activateExtension)

/// Re-read the active document when an asynchronous action returns.
fn action_context(host: &Host, window_id: &str, cx: &App) -> Option<model::ActionContext> {
    model::ActionContext::capture(host.store(cx), window_id, |id| {
        host.page(id, cx).map(|live| live.document)
    })
}

/// A click on an extension's action in a window, from its button at `anchor` (`state`: the button's tab state).
pub fn activate(
    window_id: &str,
    extension_id: &str,
    anchor: Anchor,
    state_given: Option<ActionState>,
    cx: &mut App,
) {
    let Some(s) = state(cx) else {
        return;
    };
    let host = s.host.clone();
    let profile = model::extension_profile(host.store(cx), Some(window_id));
    let Some(ext) = s
        .lists
        .get(&profile)
        .and_then(|l| l.iter().find(|x| x.id == extension_id))
        .cloned()
    else {
        return;
    };
    let popup_here = s
        .popup
        .as_ref()
        .is_some_and(|p| p.window_id == window_id && p.extension_id == extension_id);
    let is_shown = shown(cx, window_id, extension_id).is_some();
    match model::before_action(popup_here, &ext, is_shown) {
        Some(Activation::ClosePopup) => return close_popup(cx),
        Some(Activation::Menu) => return extension_menu(window_id, &ext, cx),
        Some(_) => return,
        None => {}
    }
    let Some(source) = action_context(&host, window_id, cx) else {
        return;
    };
    #[cfg(target_os = "macos")]
    {
        let (result, browser_id, tab_id) = {
            let tab = host.store(cx).active_tab_id(window_id, None);
            let page = tab.as_ref().and_then(|t| host.page(t, cx));
            let result = page.and_then(|live| engine::execute_action(live.view, extension_id));
            let browser_id = tab.as_ref().map_or(0, |t| host.browser_id(t, cx));
            (result, browser_id, tab)
        };
        finish_activate(
            window_id,
            extension_id,
            anchor,
            state_given,
            result,
            browser_id,
            tab_id,
            ext,
            source,
            host,
            cx,
        );
    }
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        let (page, browser_id, tab_id) = {
            let tab = host.store(cx).active_tab_id(window_id, None);
            let page = tab
                .as_ref()
                .and_then(|t| host.page(t, cx))
                .map(|live| live.view.clone());
            let browser_id = tab.as_ref().map_or(0, |t| host.browser_id(t, cx));
            (page, browser_id, tab)
        };
        let Some(page) = page else {
            finish_activate(
                window_id,
                extension_id,
                anchor,
                state_given,
                None,
                browser_id,
                tab_id,
                ext,
                source,
                host,
                cx,
            );
            return;
        };
        let (window_id, extension_id) = (window_id.to_owned(), extension_id.to_owned());
        let id_for_call = extension_id.clone();
        bay_platform::answer(
            cx,
            move |done| engine::execute_action_async(&page, &id_for_call, done),
            move |result, cx| {
                finish_activate(
                    &window_id,
                    &extension_id,
                    anchor,
                    state_given,
                    result,
                    browser_id,
                    tab_id,
                    ext,
                    source,
                    host,
                    cx,
                );
            },
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn finish_activate(
    window_id: &str,
    extension_id: &str,
    anchor: Anchor,
    state_given: Option<ActionState>,
    result: Option<String>,
    browser_id: i64,
    tab_id: Option<String>,
    ext: Extension,
    source: model::ActionContext,
    host: Host,
    cx: &mut App,
) {
    if action_context(&host, window_id, cx).as_ref() != Some(&source) {
        return;
    }
    let mut tab_state = state_given;
    if model::needs_state(result.as_deref(), tab_state.as_ref(), browser_id) {
        tab_state = search::states(browser_id, &[extension_id.to_owned()])
            .and_then(|mut states| states.remove(extension_id));
    }
    // Private access may have gone while the engine answered.
    let still = shown(cx, window_id, extension_id).is_some();
    match model::after_action(result.as_deref(), tab_state.as_ref(), &ext, still) {
        Activation::ToggleSidePanel => toggle_side_panel(window_id, extension_id, cx),
        Activation::Menu => extension_menu(window_id, &ext, cx),
        Activation::Popup(url) => {
            let page_profile = model::page_profile(host.store(cx), window_id);
            with(cx, |s| {
                s.popup = Some(Popup {
                    window_id: window_id.to_owned(),
                    page_profile,
                    extension_id: extension_id.to_owned(),
                    url,
                    anchor,
                    size: None,
                    opened_on: tab_id,
                })
            });
            refresh_actions(cx);
            wake(cx);
            cx.refresh_windows();
        }
        Activation::ClosePopup | Activation::Nothing => {}
    }
}

pub fn close_popup(cx: &mut App) {
    with(cx, |s| s.popup = None);
    cx.refresh_windows();
}

/// The menu bar's Extensions item for one (openExtensionFromMenu): as a click on its button.
pub fn open_from_menu(window_id: &str, extension_id: &str, cx: &mut App) {
    activate(
        window_id,
        extension_id,
        anchor(window_id, extension_id),
        None,
        cx,
    );
}
