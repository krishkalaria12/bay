//! Media, as the React Native app has it (components/media): the sessions pages report and the players that show them
//! (players.rs), the badges on tabs (badges.rs), Picture in Picture, a page's screen share and its bar and picker
//! (share.rs), and casting (cast.rs). The decisions are bay-runtime's (media); this is where the engine hears them.
//!
//! A test instance (BAY_BACKGROUND) never opens Picture in Picture, never asks the engine for screens or cast devices,
//! and sends media commands only to pages on this Mac (127.0.0.1): what it would have sent goes to `sent`, which the
//! dev harness reads (`{"app": "media"}`).

mod badges;
mod cast;
mod kit;
pub(crate) use kit::prompt_button;
mod marquee;
mod players;
mod popover;
mod seek;
mod share;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::platform::media as engine;
use base64::Engine as _;
use bay_runtime::media::share::{Answer, DisplayRequest, DisplaySource};
use bay_runtime::media::state::{CLOSE_DOCUMENT_PIP, PipToggle};
use bay_runtime::media::{MediaAccess, MediaCommand, MediaState, NowPlaying, PipKind};
use gpui::{App, Context, Entity, Image, ImageFormat};
use serde_json::{Value, json};

use crate::app::{Inbound, Shell};

pub use badges::badged;
pub use cast::{cast_button, cast_picker, has_cast, toolbar_marks};
pub use players::{HOVER_SIZE, hover_player, session_list, sidebar_player};
pub use share::{share_bar, share_picker};

/// An engine's answer for media, queued back to the shell.
pub enum Reply {
    /// The page answered a request for Picture in Picture.
    Pip {
        tab_id: String,
        document: (u64, u64),
        ok: bool,
    },
    PipChecked {
        tab_id: String,
        document: (u64, u64),
        kind: Option<PipKind>,
    },
    /// An artwork came back (`{uri, …}` JSON), or didn't.
    Artwork {
        tab_id: String,
        url: String,
        json: Option<String>,
    },
    /// Chrome's cast dialog or a profile's cast routes ("castDialog", "castRoutes").
    Cast {
        name: String,
        json: String,
    },
    CastWatched {
        profile: String,
        ok: bool,
    },
    /// A tab's share went off SHARE_END_MS ago: it's over if it's still off.
    ShareEnded {
        tab_id: String,
    },
    /// An open share picker's screens are due again.
    Sources {
        tab_id: String,
        request_id: String,
    },
    /// A tab's capture source id came back asynchronously (Windows/Linux).
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    CaptureSource {
        tab_id: String,
        request_id: String,
        shared_tab: String,
        source: Option<String>,
    },
}

/// Artworks kept, in memory only (artwork.ts ARTWORK_CACHE_ENTRIES): a private tab's never reach the disk.
const ARTWORK_ENTRIES: usize = 24;
const ARTWORK_MAX_PIXELS: i32 = 256;
/// What the dev harness reads of what was sent, at most.
const SENT_KEPT: usize = 50;

#[derive(Default)]
pub struct Media {
    pub state: MediaState,
    /// The tab each window's sidebar player shows.
    pub player: HashMap<String, String>,
    /// Artworks by (tab, address): None while fetching or when there is none.
    artwork: HashMap<(String, String), Option<Arc<Image>>>,
    artwork_order: Vec<(String, String)>,
    /// What media sent the engine and pages, for the dev harness.
    sent: Vec<Value>,
    started: bool,
    /// The automatic Picture in Picture last given to Chrome, and to each page.
    auto_pip_global: Option<bool>,
    auto_pip_pages: HashMap<String, bool>,
    pip_checks: HashMap<String, (u64, u64)>,
    pip_requests: HashMap<String, (u64, u64)>,
    /// The popovers drawn now, and what the share bars and picker keep between draws.
    popovers: HashMap<popover::Kind, Entity<popover::MediaPopover>>,
    share_views: share::ShareViews,
    /// Screen shares that ended a moment ago, waiting to see the capture stay off.
    ending: HashSet<String>,
}

impl Media {
    fn record(&mut self, entry: Value) {
        if self.sent.len() >= SENT_KEPT {
            self.sent.remove(0);
        }
        self.sent.push(entry);
    }

    /// Media's state and what it sent, for the dev harness.
    pub fn describe(&self) -> Value {
        let mut state = self.state.describe();
        state["sent"] = json!(self.sent);
        state["player"] = json!(self.player);
        state["testMode"] = json!(test_mode());
        state["sessionAnchor"] = json!(self.state.session_list.as_ref().map(|l| l.anchor));
        state
    }

    /// The tab's page view went: the next one is told of Picture in Picture anew, and unless its page was handed to
    /// it, the media goes.
    pub fn page_gone(&mut self, tab_id: &str, handed_off: bool) {
        if !handed_off {
            self.state.page_gone(tab_id);
        }
        self.auto_pip_pages.remove(tab_id);
        self.pip_checks.remove(tab_id);
        self.pip_requests.remove(tab_id);
    }

    /// The artwork of a tab's session, when fetched; a data: PNG or JPEG shows at once.
    pub fn artwork(&self, tab_id: &str, url: &str) -> Option<Arc<Image>> {
        self.artwork
            .get(&(tab_id.to_owned(), url.to_owned()))
            .cloned()
            .flatten()
    }

    fn keep_artwork(&mut self, key: (String, String), image: Option<Arc<Image>>) {
        self.artwork_order.retain(|k| *k != key);
        self.artwork_order.push(key.clone());
        self.artwork.insert(key, image);
        while self.artwork_order.len() > ARTWORK_ENTRIES {
            let old = self.artwork_order.remove(0);
            self.artwork.remove(&old);
        }
    }
}

/// A test instance: see the module's note. Read from the environment, so nothing runs before it's known.
fn test_mode() -> bool {
    static TEST: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        std::env::var_os("BAY_BACKGROUND").is_some_and(|v| !v.is_empty())
    });
    *TEST
}

/// An image from a data: address ("data:image/png;base64,…" or JPEG).
fn data_image(url: &str) -> Option<Arc<Image>> {
    let (head, data) = url.strip_prefix("data:")?.split_once(',')?;
    let format = match head.split(';').next()? {
        "image/png" => ImageFormat::Png,
        "image/jpeg" | "image/jpg" => ImageFormat::Jpeg,
        "image/gif" => ImageFormat::Gif,
        "image/webp" => ImageFormat::Webp,
        _ => return None,
    };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()?;
    Some(Arc::new(Image::from_bytes(format, bytes)))
}

/// A page served from this Mac: a test's silent page, the one kind a test instance sends media commands to.
fn local_page(shell: &Shell, tab_id: &str) -> bool {
    let host = shell
        .store
        .tabs
        .get(tab_id)
        .map(|t| bay_core::input::url::host_of(&t.url))
        .unwrap_or_default();
    host == "127.0.0.1" || host == "localhost"
}

fn browser_id(shell: &Shell, tab_id: &str) -> Option<i64> {
    shell.live(tab_id)?;
    Some(shell.page_facts(tab_id).browser_id).filter(|id| *id > 0)
}

fn tab_for_browser(shell: &Shell, browser_id: i64) -> Option<String> {
    shell
        .store
        .tabs
        .keys()
        .find(|id| shell.live(id).is_some() && shell.page_facts(id).browser_id == browser_id)
        .cloned()
}

// MARK: What the pages report

/// A page view's event, when it's media's: its session, Picture in Picture, a share request or what it captures.
pub fn page_event(shell: &mut Shell, tab_id: &str, name: &str, payload: &Value, cx: &mut App) {
    match name {
        "nowPlaying" => {
            let state = payload
                .get("state")
                .filter(|s| !s.is_null())
                .and_then(|s| serde_json::from_value::<NowPlaying>(s.clone()).ok());
            let now = shell.store.now();
            shell.media.state.set_now_playing(tab_id, state, now);
        }
        "pictureInPicture" => {
            let kind = match payload.get("kind").and_then(Value::as_str) {
                Some("document") => PipKind::Document,
                _ => PipKind::Video,
            };
            let active = payload.get("active").and_then(Value::as_bool) == Some(true);
            shell.media.state.set_pip_state(tab_id, kind, active);
        }
        "displayMediaRequest" => {
            if let Ok(request) = serde_json::from_value::<DisplayRequest>(payload.clone()) {
                request_display_media(shell, tab_id, request, cx);
            }
        }
        "mediaAccess" => {
            let access: MediaAccess = serde_json::from_value(payload.clone()).unwrap_or_default();
            if shell.media.state.set_access(tab_id, access) {
                share_capture_ended(shell, tab_id, cx);
            }
        }
        _ => {}
    }
}

/// A page asks to share a screen: the picker shows it, and the request it replaced hears nothing chosen.
fn request_display_media(shell: &mut Shell, tab_id: &str, request: DisplayRequest, cx: &mut App) {
    let url = shell
        .store
        .tabs
        .get(tab_id)
        .map(|t| t.url.clone())
        .unwrap_or_default();
    if !request.cancelled && !test_mode() {
        sources_later(shell, tab_id, &request.id, cx);
    }
    if let Some(answer) = shell.media.state.shares.request(tab_id, request, &url) {
        resolve(shell, answer);
    }
}

/// Sends `reply` to the shell's queue in `ms`.
fn later(shell: &Shell, ms: f64, reply: Reply, cx: &mut App) {
    let queue = shell.queue();
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(std::time::Duration::from_millis(ms as u64))
            .await;
        let _ = queue.unbounded_send(Inbound::Media(reply));
    })
    .detach();
}

/// Keeps an open picker's screens fresh (watchSources); a test instance keeps the request's own.
fn sources_later(shell: &Shell, tab_id: &str, request_id: &str, cx: &mut App) {
    let reply = Reply::Sources {
        tab_id: tab_id.to_owned(),
        request_id: request_id.to_owned(),
    };
    later(
        shell,
        bay_runtime::media::SHARE_SOURCES_REFRESH_MS,
        reply,
        cx,
    );
}

/// Tells the page what was chosen for its share request.
fn resolve(shell: &mut Shell, answer: Answer) {
    shell.media.record(json!({
        "tab": answer.tab_id, "resolveDisplayMedia": answer.request_id, "source": answer.source_id,
    }));
    if let Some(live) = shell.live(&answer.tab_id) {
        engine::resolve_display_media(live.page(), &answer.request_id, answer.source_id.as_deref());
    }
}

/// The share's capture went off: it's over once it stays off (SHARE_END_MS).
fn share_capture_ended(shell: &mut Shell, tab_id: &str, cx: &mut App) {
    if !shell.media.ending.insert(tab_id.to_owned()) {
        return;
    }
    let reply = Reply::ShareEnded {
        tab_id: tab_id.to_owned(),
    };
    later(shell, bay_runtime::media::SHARE_END_MS, reply, cx);
}

/// An engine's answer came back.
pub fn reply(shell: &mut Shell, reply: Reply, cx: &mut App) {
    match reply {
        Reply::PipChecked {
            tab_id,
            document,
            kind,
        } => {
            if shell.media.pip_checks.get(&tab_id) != Some(&document) {
                return;
            }
            shell.media.pip_checks.remove(&tab_id);
            if shell
                .live(&tab_id)
                .is_some_and(|live| live.document_stamp() == document)
            {
                if let Some(kind) = kind {
                    shell.media.state.set_pip_state(&tab_id, kind, true);
                }
                let toggle = shell.media.state.pip_toggle(&tab_id);
                apply_pip_toggle(shell, &tab_id, toggle);
            }
        }
        Reply::Pip {
            tab_id,
            document,
            ok,
        } => {
            if shell.media.pip_requests.get(&tab_id) != Some(&document) {
                return;
            }
            shell.media.pip_requests.remove(&tab_id);
            if !shell
                .live(&tab_id)
                .is_some_and(|live| live.document_stamp() == document)
            {
                return;
            }
            shell.media.state.pip_requested(&tab_id, ok);
            shell
                .media
                .record(json!({ "tab": tab_id, "pipAnswered": ok }));
        }
        Reply::Artwork { tab_id, url, json } => {
            let image = json
                .and_then(|j| serde_json::from_str::<Value>(&j).ok())
                .and_then(|v| v.get("uri")?.as_str().map(str::to_owned))
                .and_then(|uri| data_image(&uri));
            shell.media.keep_artwork((tab_id, url), image);
        }
        Reply::Cast { name, json } => {
            let payload: Value = serde_json::from_str(&json).unwrap_or_default();
            cast_event(shell, &name, payload);
        }
        Reply::CastWatched { profile, ok } => {
            shell
                .media
                .state
                .casts
                .watch_answered(&profile, ok, shell.store.now());
        }
        Reply::ShareEnded { tab_id } => {
            shell.media.ending.remove(&tab_id);
            let capturing = shell.media.state.capturing_screen(&tab_id);
            shell.media.state.shares.ended(&tab_id, capturing);
        }
        Reply::Sources { tab_id, request_id } => {
            // The request was answered between two reads: there is no picker to tell.
            let request = shell.media.state.shares.request_of(&tab_id);
            if request.is_none_or(|r| r.id != request_id) {
                return;
            }
            if let Some(sources) = engine::display_sources()
                .and_then(|j| serde_json::from_str::<Vec<DisplaySource>>(&j).ok())
            {
                let shares = &mut shell.media.state.shares;
                shares.refreshed(&tab_id, &request_id, sources);
            }
            sources_later(shell, &tab_id, &request_id, cx);
        }
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        Reply::CaptureSource {
            tab_id,
            request_id,
            shared_tab,
            source,
        } => {
            if let Some(answer) =
                shell
                    .media
                    .state
                    .shares
                    .share_tab(&tab_id, &request_id, &shared_tab, source)
            {
                resolve(shell, answer);
            }
        }
    }
}

fn cast_event(shell: &mut Shell, name: &str, payload: Value) {
    match name {
        "castDialog" => {
            let Ok(dialog) =
                serde_json::from_value::<bay_runtime::media::cast::CastDialog>(payload)
            else {
                return;
            };
            let tab = tab_for_browser(shell, dialog.browser_id);
            if let Some(id) = shell.media.state.casts.dialog(dialog, tab.as_deref()) {
                close_cast_dialog(shell, id);
            }
        }
        "castRoutes" => {
            let profile = payload
                .get("profile")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let routes = payload
                .get("routes")
                .cloned()
                .and_then(|r| serde_json::from_value(r).ok())
                .unwrap_or_default();
            shell.media.state.casts.routes.insert(profile, routes);
        }
        _ => {}
    }
}

// MARK: Following the store

/// After each store change: tabs that went forget their media, a page that moved on takes its share request with it,
/// Picture in Picture follows its settings, and each profile's cast routes are watched.
pub fn follow(shell: &mut Shell) {
    if !shell.media.started {
        start(shell);
    }
    let tabs = &shell.store.tabs;
    let media = &mut shell.media;
    media.state.forget_gone(|id| tabs.contains_key(id));
    media.auto_pip_pages.retain(|id, _| tabs.contains_key(id));
    media.artwork.retain(|(id, _), _| tabs.contains_key(id));
    media.artwork_order.retain(|(id, _)| tabs.contains_key(id));
    media.share_views.forget_gone(|id| tabs.contains_key(id));
    // A popover that closed goes, and the keyboard with it.
    let state = &shell.media.state;
    shell.media.popovers.retain(|kind, _| match kind {
        popover::Kind::Share { tab_id } => state.shares.request_of(tab_id).is_some(),
        popover::Kind::Cast { tab_id } => state.casts.dialogs.contains_key(tab_id),
        popover::Kind::Sessions { window_id } => state
            .session_list
            .as_ref()
            .is_some_and(|l| l.window_id == *window_id),
    });
    let windows = &shell.store.windows;
    shell.media.player.retain(|w, _| windows.contains_key(w));
    let moved: Vec<(String, String)> = shell
        .media
        .state
        .shares
        .requests
        .keys()
        .filter_map(|id| Some((id.clone(), shell.store.tabs.get(id)?.url.clone())))
        .collect();
    for (tab, url) in moved {
        if let Some(answer) = shell.media.state.shares.navigated(&tab, &url) {
            resolve(shell, answer);
        }
    }
    // The list goes with its window, and once nothing in it plays or is paused.
    let (state, store) = (&shell.media.state, &shell.store);
    if state
        .session_list
        .as_ref()
        .is_some_and(|l| state.media_tabs_for_window(store, &l.window_id).is_empty())
    {
        shell.media.state.session_list = None;
    }
    follow_auto_pip(shell);
    for profile in shell.media.state.casts.profiles_to_watch(&shell.store) {
        let parent = profile
            .strip_prefix("incognito:")
            .and_then(|id| shell.chrome(id));
        if profile.starts_with("incognito:") && parent.is_none() && !test_mode() {
            shell.media.state.casts.defer_watch(&profile);
            continue;
        }
        if !test_mode() {
            let queue = shell.queue();
            let owner = profile.clone();
            engine::watch_cast_routes(parent, &profile, move |ok| {
                let _ =
                    queue.unbounded_send(Inbound::Media(Reply::CastWatched { profile: owner, ok }));
            });
        }
        shell.media.record(json!({ "watchCastRoutes": profile }));
    }
}

/// Once: the engine's cast events come to the shell, and pages' screen shares to the app's picker.
fn start(shell: &mut Shell) {
    shell.media.started = true;
    let queue = shell.queue();
    engine::on_cast_event(move |name, json| {
        let _ = queue.unbounded_send(Inbound::Media(Reply::Cast {
            name: name.to_owned(),
            json: json.to_owned(),
        }));
    });
    engine::set_display_media_picker(true);
}

/// Chrome's automatic Picture in Picture goes with the app's setting, and each page's with its site and sound
/// (pip.ts useAutoPictureInPicture). A test instance never lets a page float its video out.
fn follow_auto_pip(shell: &mut Shell) {
    let on = bay_runtime::media::state::auto_pip_on(&shell.store);
    if shell.media.auto_pip_global != Some(on) {
        shell.media.auto_pip_global = Some(on);
        shell.media.record(json!({ "autoPictureInPicture": on }));
        engine::set_auto_pip_enabled(on && !test_mode());
    }
    let shown: HashSet<String> = bay_runtime::lifecycle::shown_tabs(&shell.store);
    // Only pages in memory can float their video: the loaded tabs, in the store's order.
    let ids: Vec<String> = shell
        .store
        .tabs
        .keys()
        .filter(|id| shell.live(id).is_some())
        .cloned()
        .collect();
    for id in ids {
        let wants = shell
            .media
            .state
            .auto_pip(&shell.store, &id, shown.contains(&id));
        if shell.media.auto_pip_pages.get(&id) == Some(&wants) {
            continue;
        }
        shell.media.auto_pip_pages.insert(id.clone(), wants);
        if wants {
            shell
                .media
                .record(json!({ "tab": id, "pageAutoPictureInPicture": true }));
        }
        if let Some(live) = shell.live(&id) {
            engine::set_auto_pip(live.page(), wants && !test_mode());
        }
    }
}

// MARK: What the players ask

/// Sends a play, pause, skip or seek to the tab's page.
pub fn send(shell: &mut Shell, tab_id: &str, command: MediaCommand) {
    let (action, seconds) = command.action();
    shell
        .media
        .record(json!({ "tab": tab_id, "command": action, "seconds": seconds }));
    if test_mode() && !local_page(shell, tab_id) {
        return;
    }
    if let Some(live) = shell.live(tab_id) {
        engine::command(live.page(), action, seconds);
    }
}

/// Skips on or back, as the players' skip buttons do.
pub fn skip(shell: &mut Shell, tab_id: &str, seconds: f64) {
    let now = shell.store.now();
    if let Some(command) = shell.media.state.skip(tab_id, seconds, now) {
        send(shell, tab_id, command);
    }
}

/// The seek bar let go at `progress` (0 to 1) of the media.
pub fn seek(shell: &mut Shell, tab_id: &str, progress: f64) {
    let now = shell.store.now();
    let Some(duration) = shell
        .media
        .state
        .sessions
        .get(tab_id)
        .and_then(|s| s.now.duration)
    else {
        return;
    };
    if let Some(command) = shell.media.state.seek_to(tab_id, progress * duration, now) {
        send(shell, tab_id, command);
    }
}

pub fn seek_to_live(shell: &mut Shell, tab_id: &str) {
    let now = shell.store.now();
    if let Some(command) = shell.media.state.seek_to_live(tab_id, now) {
        send(shell, tab_id, command);
    }
}

/// Pause All in the Media Tabs list.
pub fn pause_all(shell: &mut Shell, window_id: &str) {
    for id in shell.media.state.pause_all(&shell.store, window_id) {
        send(shell, &id, MediaCommand::Pause);
    }
}

/// Mutes or unmutes the tab's site, as the players' and the rows' speaker does.
pub fn toggle_site_mute(shell: &mut Shell, tab_id: &str) {
    let muted = shell.store.tabs.get(tab_id).is_some_and(|t| t.muted);
    shell.store.set_site_muted(tab_id, !muted);
}

/// Mutes or unmutes the one tab (the Media Tabs list).
pub fn toggle_mute(shell: &mut Shell, tab_id: &str) {
    let muted = shell.store.tabs.get(tab_id).is_some_and(|t| t.muted);
    shell.store.set_muted(&[tab_id.to_owned()], !muted);
}

/// Back to Tab: the tab's window shows it.
pub fn go_to_tab(shell: &mut Shell, tab_id: &str) {
    shell.media.state.session_list = None;
    shell.store.activate(tab_id, None);
    if let Some(live) = shell.live(tab_id) {
        live.page().command("focus");
    }
}

/// Asks the shown session's artwork of its page once; it shows when it comes back.
pub fn want_artwork(shell: &mut Shell, tab_id: &str, url: &str) {
    let key = (tab_id.to_owned(), url.to_owned());
    if shell.media.artwork.contains_key(&key) {
        return;
    }
    if let Some(image) = data_image(url) {
        return shell.media.keep_artwork(key, Some(image));
    }
    // A tab with no page of its own has no artwork to fetch.
    let Some(live) = shell.live(tab_id) else {
        return;
    };
    let queue = shell.queue();
    let (tab, address) = (tab_id.to_owned(), url.to_owned());
    engine::download_image(live.page(), url, ARTWORK_MAX_PIXELS, move |json| {
        let _ = queue.unbounded_send(Inbound::Media(Reply::Artwork {
            tab_id: tab,
            url: address,
            json,
        }));
    });
    // The answer comes through the queue: nothing until then.
    shell.media.artwork.insert(key, None);
}

// MARK: Picture in Picture

/// Opens or closes the page's Picture in Picture (Site Controls, the menus): togglePictureInPicture.
pub fn toggle_pip(shell: &mut Shell, tab_id: &str) {
    let toggle = shell.media.state.pip_toggle(tab_id);
    shell
        .media
        .record(json!({ "tab": tab_id, "pip": format!("{toggle:?}") }));
    if toggle == PipToggle::Request && !test_mode() {
        let Some(document) = shell.live(tab_id).map(|live| live.document_stamp()) else {
            return;
        };
        if shell.media.pip_checks.get(tab_id) == Some(&document)
            || shell.media.pip_requests.get(tab_id) == Some(&document)
        {
            return;
        }
        shell.media.pip_checks.insert(tab_id.to_owned(), document);
        let (queue, tab) = (shell.queue(), tab_id.to_owned());
        let script = "post(\"result\", JSON.stringify(window.documentPictureInPicture?.window ? 'document' : document.pictureInPictureElement ? 'video' : null))";
        let Some(live) = shell.live(tab_id) else {
            return;
        };
        let page = live.page();
        page.evaluate(script, move |answer| {
            let kind = answer
                .as_deref()
                .and_then(|a| serde_json::from_str::<String>(a).ok())
                .and_then(|s| match s.as_str() {
                    "document" => Some(PipKind::Document),
                    "video" => Some(PipKind::Video),
                    _ => None,
                });
            let _ = queue.unbounded_send(Inbound::Media(Reply::PipChecked {
                tab_id: tab,
                document,
                kind,
            }));
        });
        return;
    }
    apply_pip_toggle(shell, tab_id, toggle);
}

fn apply_pip_toggle(shell: &mut Shell, tab_id: &str, toggle: PipToggle) {
    let test = test_mode();
    match toggle {
        // A test instance's fake: the page answers yes and its window reports open, as the engine's would.
        PipToggle::Request if test => {
            shell.media.state.pip_requested(tab_id, true);
            shell
                .media
                .state
                .set_pip_state(tab_id, PipKind::Video, true);
        }
        PipToggle::Request => {
            let Some(live) = shell.live(tab_id) else {
                return;
            };
            let queue = shell.queue();
            let tab = tab_id.to_owned();
            let document = live.document_stamp();
            engine::request_pip(live.page(), move |ok| {
                let _ = queue.unbounded_send(Inbound::Media(Reply::Pip {
                    tab_id: tab,
                    document,
                    ok,
                }));
            });
            shell.media.pip_requests.insert(tab_id.to_owned(), document);
        }
        PipToggle::ExitVideo | PipToggle::CloseDocument => {
            shell.media.pip_checks.remove(tab_id);
            shell.media.pip_requests.remove(tab_id);
            if test {
                shell
                    .media
                    .state
                    .set_pip_state(tab_id, PipKind::Video, false);
            } else if let Some(live) = shell.live(tab_id) {
                if toggle == PipToggle::CloseDocument {
                    engine::run_script(live.page(), CLOSE_DOCUMENT_PIP);
                } else {
                    engine::exit_pip(live.page());
                }
            }
            shell.media.state.pip_exited(tab_id);
        }
    }
}

// MARK: Sharing

/// The picker's choice: a screen, a window or a tab ("tab:<id>"), or nothing (Cancel).
pub fn answer_share(shell: &mut Shell, tab_id: &str, choice: Option<&str>) {
    let Some(request_id) = shell
        .media
        .state
        .shares
        .request_of(tab_id)
        .map(|r| r.id.clone())
    else {
        return;
    };
    let shared_tab = choice.and_then(|c| c.strip_prefix(bay_runtime::media::share::TAB_CHOICE));
    let answer = match shared_tab {
        Some(shared) => {
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            {
                if test_mode() {
                    shell.media.state.shares.share_tab(
                        tab_id,
                        &request_id,
                        shared,
                        Some(format!("test-capture:{shared}")),
                    )
                } else if let Some(live) = shell.live(shared) {
                    let queue = shell.queue();
                    let (tab, request, shared_tab) =
                        (tab_id.to_owned(), request_id, shared.to_owned());
                    engine::fetch_capture_source_id(live.page(), move |source| {
                        let _ = queue.unbounded_send(Inbound::Media(Reply::CaptureSource {
                            tab_id: tab,
                            request_id: request,
                            shared_tab,
                            source,
                        }));
                    });
                    return;
                } else {
                    shell
                        .media
                        .state
                        .shares
                        .share_tab(tab_id, &request_id, shared, None)
                }
            }
            #[cfg(target_os = "macos")]
            {
                // The capture id is read just before it's used: a renderer change replaces it.
                let source = shell
                    .live(shared)
                    .and_then(|l| engine::capture_source_id(l.page()));
                let source =
                    source.or_else(|| test_mode().then(|| format!("test-capture:{shared}")));
                shell
                    .media
                    .state
                    .shares
                    .share_tab(tab_id, &request_id, shared, source)
            }
        }
        None => shell
            .media
            .state
            .shares
            .answer(tab_id, &request_id, choice.map(str::to_owned)),
    };
    if let Some(answer) = answer {
        resolve(shell, answer);
    }
}

/// ↩ in the picker, and its Share button: what's chosen, if it's still on offer.
fn share_selected(shell: &mut Shell, tab_id: &str) {
    if let Some(choice) = share::chosen(shell, tab_id) {
        answer_share(shell, tab_id, Some(&choice));
    }
}

/// Share This Tab Instead: the engine moves the capturer's share to this tab, and says whether it did.
pub fn share_instead(shell: &mut Shell, capturer: &str, tab_id: &str) {
    shell
        .media
        .record(json!({ "shareInstead": capturer, "tab": tab_id }));
    let moved = if test_mode() {
        true
    } else {
        match (browser_id(shell, capturer), browser_id(shell, tab_id)) {
            (Some(c), Some(t)) => engine::share_tab_instead(c, t),
            _ => false,
        }
    };
    if moved {
        shell.media.state.shares.shared_instead(capturer, tab_id);
    }
}

/// Stop Sharing: the capturer's capture ends.
pub fn stop_sharing(shell: &mut Shell, capturer: &str) {
    shell.media.record(json!({ "stopCapture": capturer }));
    if test_mode() {
        return;
    }
    if let Some(id) = browser_id(shell, capturer) {
        engine::stop_capture(id);
    }
}

// MARK: Casting

/// Cast…: the window's tab opens its cast dialog, or closes the one it has open.
pub fn toggle_cast(shell: &mut Shell, window_id: Option<&str>) {
    let Some(window_id) = shell.store.resolve_window_id(window_id) else {
        return;
    };
    let toggle = shell
        .media
        .state
        .casts
        .toggle(&shell.store, &window_id, |tab| browser_id(shell, tab));
    match toggle {
        Some(bay_runtime::media::cast::CastToggle::Close { dialog_id }) => {
            close_cast_dialog(shell, dialog_id)
        }
        Some(bay_runtime::media::cast::CastToggle::Show { browser_id }) => {
            shell.media.record(json!({ "showCastDialog": browser_id }));
            if !test_mode() {
                engine::cast_show(browser_id);
            }
        }
        None => {}
    }
}

/// Done, Esc, or a click beside the picker: the tab's cast dialog closes.
fn close_cast(shell: &mut Shell, tab_id: &str) {
    if let Some(id) = shell.media.state.casts.dialogs.get(tab_id).map(|d| d.id) {
        close_cast_dialog(shell, id);
    }
}

/// Stop Casting to a device, from the toolbar's menu.
fn stop_route(shell: &mut Shell, window: &str, route: &str) {
    shell.media.record(json!({ "terminateCastRoute": route }));
    if !test_mode() {
        let profile = bay_runtime::media::cast::cast_profile(&shell.store, window);
        engine::stop_cast_route(shell.chrome(window), &profile, route);
    }
}

fn close_cast_dialog(shell: &mut Shell, dialog_id: i64) {
    shell.media.record(json!({ "closeCastDialog": dialog_id }));
    if test_mode() {
        // The engine's answer to a close, as it would come.
        let tab = shell
            .media
            .state
            .casts
            .dialogs
            .iter()
            .find(|(_, d)| d.id == dialog_id)
            .map(|(t, _)| t.clone());
        if let Some(tab) = tab {
            shell.media.state.casts.dialogs.remove(&tab);
        }
        return;
    }
    engine::cast_close(dialog_id);
}

/// A sink chosen: cast to it, or Stop its route.
fn cast_to(shell: &mut Shell, tab_id: &str, sink_id: &str, stop: bool) {
    let Some(dialog) = shell.media.state.casts.dialogs.get(tab_id).cloned() else {
        return;
    };
    let Some(sink) = dialog.sinks.iter().find(|s| s.id == sink_id) else {
        return;
    };
    if stop {
        shell
            .media
            .record(json!({ "stopCasting": dialog.id, "route": sink.route_id }));
        if !test_mode() {
            engine::cast_stop(dialog.id, &sink.route_id);
        }
        return;
    }
    let screen = shell.media.state.casts.casts_screen(tab_id);
    let mode = bay_runtime::media::cast::cast_mode(sink.modes, screen);
    if mode == 0 {
        return;
    }
    shell
        .media
        .record(json!({ "startCasting": dialog.id, "sink": sink.id, "mode": mode }));
    if !test_mode() {
        engine::cast_start(dialog.id, &sink.id, mode);
    }
}

// MARK: The dev harness

/// The harness's media commands (`{"app": "media", "do": …}`): a page's report as the engine sends it
/// (`"event": "nowPlaying" | "pictureInPicture" | "displayMediaRequest" | "mediaAccess", "tab", "payload"`), Chrome's
/// (`"chromeUi": "castDialog" | "castRoutes", "payload"`), or what the views' clicks do (`"do": "toggle" | "skip" |
/// "seek" | "pip" | "share" | "shareInstead" | "stopSharing" | "dismissShare" | "cast" | "castTo" | "castSource" |
/// "sessionList" | "pauseAll" | "mute" | "dismiss" | "selectSource"`, with "tab", "window", "seconds", "progress",
/// "choice", "sink"…).
pub fn dev(shell: &mut Shell, command: &Value, cx: &mut Context<Shell>) {
    let text = |k: &str| command.get(k).and_then(Value::as_str).map(str::to_owned);
    let tab = text("tab").unwrap_or_default();
    let window = text("window");
    if let Some(event) = text("event") {
        let payload = command.get("payload").cloned().unwrap_or(Value::Null);
        page_event(shell, &tab, &event, &payload, cx);
    }
    if let Some(name) = text("chromeUi") {
        let payload = command.get("payload").cloned().unwrap_or(Value::Null);
        cast_event(shell, &name, payload);
    }
    let number = |k: &str| command.get(k).and_then(Value::as_f64).unwrap_or(0.);
    match text("do").as_deref() {
        Some("fixtureCast") if test_mode() => {
            if let Ok(dialog) = serde_json::from_value(command["payload"].clone()) {
                shell.media.state.casts.dialog(dialog, Some(&tab));
            }
        }
        Some("toggle") => send(shell, &tab, MediaCommand::Toggle),
        Some("next") => send(shell, &tab, MediaCommand::Next),
        Some("previous") => send(shell, &tab, MediaCommand::Previous),
        Some("skip") => skip(shell, &tab, number("seconds")),
        Some("seek") => seek(shell, &tab, number("progress")),
        Some("live") => seek_to_live(shell, &tab),
        Some("pip") => toggle_pip(shell, &tab),
        Some("mute") => toggle_mute(shell, &tab),
        Some("muteSite") => toggle_site_mute(shell, &tab),
        Some("dismiss") => shell.media.state.dismiss(&tab),
        Some("goToTab") => go_to_tab(shell, &tab),
        Some("pauseAll") => pause_all(shell, window.as_deref().unwrap_or_default()),
        Some("sessionList") => match window {
            Some(w) => players::toggle_session_list(shell, &w),
            None => shell.media.state.session_list = None,
        },
        Some("selectSource") => {
            if let Some(choice) = text("choice") {
                shell
                    .media
                    .state
                    .shares
                    .selected
                    .insert(tab.clone(), choice);
            }
        }
        Some("share") => answer_share(shell, &tab, text("choice").as_deref()),
        Some("shareInstead") => share_instead(shell, &text("capturer").unwrap_or_default(), &tab),
        Some("stopSharing") => stop_sharing(shell, &text("capturer").unwrap_or_default()),
        Some("dismissShare") => {
            let capturer = text("capturer").unwrap_or_default();
            shell.media.state.shares.dismiss(&capturer, &tab);
        }
        Some("cast") => toggle_cast(shell, window.as_deref()),
        Some("castTo") => cast_to(shell, &tab, &text("sink").unwrap_or_default(), false),
        Some("castStop") => cast_to(shell, &tab, &text("sink").unwrap_or_default(), true),
        Some("castSource") => {
            let screen = command.get("screen").and_then(Value::as_bool) == Some(true);
            shell.media.state.casts.set_screen(&tab, screen);
        }
        _ => {}
    }
    shell.changed(cx);
}
