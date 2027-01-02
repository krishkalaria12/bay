//! What sits on a site's page and its address (components/site): Site Controls (controls.rs), the zoom button and
//! bubble (zoom.rs), the link preview (preview.rs) and the selection popover (selection.rs). Each tab's part is
//! bay-runtime's `SiteTabs`, kept here as a global; the page's events reach it from the shell (`page_event`).

mod address;
mod controls;
pub mod developer;
pub mod palette;
mod preview;
mod repair;
mod selection;
pub mod toolbar;
mod zoom;

use std::time::Duration;

use bay_engine::api::calls::{SiteDataClear, SiteSettings, SiteSettingsGet, SiteSettingsSet};
use bay_engine::api::{Refused, Service};
use bay_runtime::site::controls::{self as model, Blocker, Cleared, SecurityInfo, origin_of};
use bay_runtime::site::{Popover, Reaction, SiteTabs};
use bay_theme::Theme;
use gpui::{AnyElement, App, Context, Entity, Global, Window};
use serde_json::{Value, json};

use crate::app::Shell;
use crate::prompts::{ConfirmOptions, when_confirmed};
use crate::toast::{Toast, show};
use crate::window::BrowserWindow;

pub(crate) use address::{copy_page_url, toolbar_roles, url_menu};
pub use address::{
    label, sidebar_field_accessories, sidebar_label, toolbar_accessories, toolbar_padding,
};
pub use bay_widgets::copy_text;
pub use bay_widgets::{fade_text, fade_text_over};
pub use controls::sidebar_controls;
pub use selection::{copy_link_to_selection, quoted};

/// Every tab's site chrome.
#[derive(Default)]
pub struct SiteState {
    pub tabs: SiteTabs,
    developer: bay_runtime::site::developer::Developer,
    shell: Option<Entity<Shell>>,
}

impl Global for SiteState {}

/// Keeps the shell for the commands, and the pages' "Search … for" menu item named after the default engine
/// (startSelectionTools).
pub fn start(shell: &Entity<Shell>, cx: &mut App) {
    state(cx).shell = Some(shell.clone());
    toolbar::start(shell, cx);
    let mut named = String::new();
    let mut name_engine = move |shell: &Entity<Shell>, cx: &App| {
        let name = shell.read(cx).store.settings.search_engine().name;
        if name != named {
            crate::platform::site::set_search_engine_name(&name);
            named = name;
        }
    };
    developer::follow(shell, cx);
    cx.observe(shell, |shell, cx| developer::follow(&shell, cx))
        .detach();
    name_engine(shell, cx);
    cx.observe(shell, move |shell, cx| name_engine(&shell, cx))
        .detach();
}

/// One of the app's commands on the tab's page, run once the shell's update is over: "copyUrl", "share" or
/// "clearCookiesAndCache".
pub fn command(command: &str, tab_id: &str, cx: &mut App) {
    let (command, tab_id) = (command.to_owned(), tab_id.to_owned());
    cx.defer(move |cx| {
        let Some(shell) = state(cx).shell.clone() else {
            return;
        };
        match command.as_str() {
            "copyUrl" => address::copy_page_url(&shell, &tab_id, cx),
            "share" => share_page(&shell, &tab_id, cx),
            "clearCookiesAndCache" => clear_cookies_and_cache(&shell, &tab_id, false, cx),
            "siteControls" => open_controls(&shell, &tab_id, cx),
            "toggleDeveloperMode" => developer::toggle(&shell, &tab_id, cx),
            _ => {}
        }
    });
}

/// The share sheet for the tab's page (sharePage).
pub fn share_page(shell: &Entity<Shell>, tab_id: &str, cx: &App) {
    let s = shell.read(cx);
    let (Some(tab), Some(live)) = (s.store.tabs.get(tab_id), s.live(tab_id)) else {
        return;
    };
    if let Some(url) = shared_url(tab) {
        crate::platform::site::share(live.page(), &url, page_title(tab));
    }
}

/// The share sheet for a tab from its menu, at the point the menu opened. The tab isn't shown or loaded for it, so it
/// may be in the background, asleep or in another window.
pub fn share_tab(
    shell: &Entity<Shell>,
    window_id: &str,
    tab_id: &str,
    at: Option<[f64; 2]>,
    cx: &App,
) {
    let b = &shell.read(cx).store;
    let Some((tab, url)) = b.tabs.get(tab_id).and_then(|t| Some((t, shared_url(t)?))) else {
        return;
    };
    bay_parts::share::share_link(&url, page_title(tab), window_id, at);
}

/// The address sharing a tab sends, without its trackers. None for a tab that isn't on a website.
pub fn shared_url(tab: &bay_state::model::Tab) -> Option<String> {
    origin_of(&tab.url)?;
    Some(bay_core::input::clean::clean_url(&tab.url))
}

/// The name a tab's page goes by: the person's, else its own.
fn page_title(tab: &bay_state::model::Tab) -> &str {
    tab.custom_title
        .as_deref()
        .filter(|t| !t.is_empty())
        .unwrap_or(&tab.title)
}

fn state(cx: &mut App) -> &mut SiteState {
    cx.default_global::<SiteState>()
}

fn refresh_tab(tab_id: &str, cx: &mut App) {
    if let Some(shell) = cx.try_global::<SiteState>().and_then(|s| s.shell.clone()) {
        crate::host::refresh_tab_window(&shell, tab_id, cx);
    } else {
        cx.refresh_windows();
    }
}

/// The tab's site chrome as it is now.
pub fn tab(tab_id: &str, cx: &App) -> bay_runtime::site::TabSite {
    cx.try_global::<SiteState>()
        .and_then(|s| s.tabs.get(tab_id).cloned())
        .unwrap_or_default()
}

/// How far the tab's page is zoomed; 1 is its own size.
fn zoom_of(b: &bay_state::Browser, tab_id: &str) -> f64 {
    let zoom = b.tabs.get(tab_id).map_or(1., |t| t.zoom.0);
    if zoom > 0. { zoom } else { 1. }
}

/// What the page's pane shows over it: Site Controls or the zoom bubble (in the toolbar's layout), the selection's bar
/// and a held link's card. `area`: the page's size; `side`: where a popover lines up (right of the toolbar's end, or
/// left at the address's start).
pub fn page_layer(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    area: (f64, f64),
    side: PopoverSide,
    window: &Window,
    cx: &mut Context<BrowserWindow>,
) -> Vec<AnyElement> {
    let zoom = zoom_of(&view.shell.read(cx).store, tab_id);
    let site = tab(tab_id, cx);
    let mut out = Vec::new();
    out.extend(selection::bar(view, theme, tab_id, &site, area, window, cx));
    out.extend(preview::card(view, theme, tab_id, &site, zoom, area, cx));
    match site.popover {
        Some(Popover::SiteControls) if !side.in_sidebar => out.extend(controls::in_page(
            view,
            theme,
            tab_id,
            &site,
            side,
            area.1 as f32,
            cx,
        )),
        Some(Popover::Zoom) => out.extend(zoom::bubble(view, theme, tab_id, side, cx)),
        _ => {}
    }
    out
}

/// Where a pane's popovers line up (TabPageCard's popoverSide).
#[derive(Clone, Copy, Debug)]
pub struct PopoverSide {
    /// Points from the pane's right edge, under the toolbar; else from its left.
    pub right: Option<f32>,
    pub left: f32,
    /// Site Controls opens from the sidebar's field instead (SidebarSiteControls).
    pub in_sidebar: bool,
}

/// The tab's engine profile and its page's origin.
fn site_of(shell: &Shell, tab_id: &str) -> Option<(String, String)> {
    let t = shell.store.tabs.get(tab_id)?;
    Some((shell.store.engine_profile(&t.space_id), origin_of(&t.url)?))
}

/// Opens the popover, or closes it when it's the one open; Site Controls reads the site's settings as it opens.
pub fn toggle(shell: &Entity<Shell>, tab_id: &str, popover: Popover, cx: &mut App) {
    let open = state(cx).tabs.toggle(tab_id, popover);
    if open && popover == Popover::SiteControls {
        crate::library::start(cx);
        load(shell, tab_id, cx);
    }
    crate::host::refresh_tab_window(shell, tab_id, cx);
}

/// Opens Site Controls for the tab (its menu's item).
pub fn open_controls(shell: &Entity<Shell>, tab_id: &str, cx: &mut App) {
    if tab(tab_id, cx).popover != Some(Popover::SiteControls) {
        toggle(shell, tab_id, Popover::SiteControls, cx);
    }
}

pub fn close(tab_id: &str, cx: &mut App) {
    if state(cx).tabs.close(tab_id) {
        refresh_tab(tab_id, cx);
    }
}

/// Runs `then` with the answer in the app, once it comes.
fn when_answered<T: 'static>(
    rx: futures::channel::oneshot::Receiver<T>,
    cx: &mut App,
    then: impl FnOnce(Option<T>, &mut App) + 'static,
) {
    cx.spawn(async move |cx| {
        let answer = rx.await.ok();
        cx.update(|cx| then(answer, cx));
    })
    .detach();
}

/// Asks the engine (a service call) and hands its answer to `then`.
fn ask<S: Service>(
    shell: &Entity<Shell>,
    profile: &str,
    service: S,
    cx: &mut App,
    then: impl FnOnce(Result<S::Answer, Refused>, &mut App) + 'static,
) {
    let (tx, rx) = futures::channel::oneshot::channel();
    shell.update(cx, |shell, _| {
        shell.engine.ask(profile, service, move |answer| {
            let _ = tx.send(answer);
        })
    });
    when_answered(rx, cx, move |a, cx| {
        then(a.unwrap_or_else(|| Err(Refused::unanswered())), cx)
    });
}

/// A content blocker command, its answer to `then`.
fn blocker(command: &str, args: Value, cx: &mut App, then: impl FnOnce(Value, &mut App) + 'static) {
    let (tx, rx) = futures::channel::oneshot::channel::<Value>();
    crate::platform::privacy::content_blocker(command, args, move |answer| {
        let _ = tx.send(answer);
    });
    when_answered(rx, cx, move |a, cx| then(a.unwrap_or(Value::Null), cx));
}

/// What Site Controls shows of the site: its settings, the ad blocker and the connection, read again.
fn load(shell: &Entity<Shell>, tab_id: &str, cx: &mut App) {
    let s = shell.read(cx);
    let site = site_of(s, tab_id);
    if let Some(live) = s.live(tab_id) {
        let (tx, rx) = futures::channel::oneshot::channel::<Option<String>>();
        live.page().security_info(move |json| {
            let _ = tx.send(json);
        });
        let (shell, id) = (shell.clone(), tab_id.to_owned());
        when_answered(rx, cx, move |json, cx| {
            let info = json
                .flatten()
                .and_then(|j| serde_json::from_str::<Value>(&j).ok())
                .and_then(|v| SecurityInfo::parse(&v));
            if info.is_some() {
                state(cx).tabs.tab(&id).security = info;
                crate::host::refresh_tab_window(&shell, &id, cx);
            }
        });
    }
    let Some((profile, origin)) = site else {
        return;
    };
    if let Some(target) = repair::Target::capture(shell.read(cx), tab_id) {
        target.blocking(shell, None, cx);
    }
    read_settings(shell, tab_id, &profile, &origin, cx);
    let host = model::host_of(Some(&origin));
    let (shell, id) = (shell.clone(), tab_id.to_owned());
    blocker("state", json!({}), cx, move |st, cx| {
        let enabled = st.get("enabled").and_then(Value::as_bool).unwrap_or(false);
        blocker("isAllowed", json!({ "host": host }), cx, move |a, cx| {
            let allowed = a.get("allowed").and_then(Value::as_bool).unwrap_or(false);
            state(cx).tabs.tab(&id).blocker = Some(Blocker { enabled, allowed });
            crate::host::refresh_tab_window(&shell, &id, cx);
        });
    });
}

fn read_settings(shell: &Entity<Shell>, tab_id: &str, profile: &str, origin: &str, cx: &mut App) {
    let (id, o) = (tab_id.to_owned(), origin.to_owned());
    if shell.read(cx).store.tab_engine(tab_id) == bay_state::store::WEBKIT {
        let settings = crate::platform::webkit::site_settings(profile, origin);
        if let Ok(settings) = serde_json::from_value(settings) {
            state(cx).tabs.tab(&id).settings = Some((o, SiteSettings { settings }));
            crate::host::refresh_tab_window(shell, &id, cx);
        }
        return;
    }
    let service = SiteSettingsGet {
        origin: origin.to_owned(),
        kind: None,
    };
    let shell_for_refresh = shell.clone();
    ask(shell, profile, service, cx, move |a, cx| {
        if let Ok(settings) = a {
            state(cx).tabs.tab(&id).settings = Some((o, settings));
            crate::host::refresh_tab_window(&shell_for_refresh, &id, cx);
        }
    });
}

/// A permission chosen (setPermission): written for the site, read back; Sound mutes or unmutes the tab too.
pub fn set_permission(shell: &Entity<Shell>, tab_id: &str, kind: &str, value: &str, cx: &mut App) {
    let s = shell.read(cx);
    let Some((profile, origin)) = site_of(s, tab_id) else {
        return;
    };
    if s.store.tab_engine(tab_id) == bay_state::store::WEBKIT {
        crate::platform::webkit::set_site_setting(&profile, &origin, kind, value);
        read_settings(shell, tab_id, &profile, &origin, cx);
        return;
    }
    let service = SiteSettingsSet {
        origin: origin.clone(),
        kind: kind.to_owned(),
        value: value.to_owned(),
    };
    let (shell2, id, p) = (shell.clone(), tab_id.to_owned(), profile.clone());
    ask(shell, &profile, service, cx, move |_, cx| {
        read_settings(&shell2, &id, &p, &origin, cx);
    });
    if kind == "sound" {
        let (id, muted) = (tab_id.to_owned(), value == "block");
        crate::app::update_store(shell, cx, |b| b.set_muted(&[id], muted));
    }
}

/// Block ads and trackers switched (toggleBlocker): the blocker lets the site through or not, the switch shows what
/// it has, and the page loads again for its requests to follow.
pub fn set_blocking(shell: &Entity<Shell>, tab_id: &str, on: bool, cx: &mut App) {
    let s = shell.read(cx);
    let Some(t) = s.store.tabs.get(tab_id) else {
        return;
    };
    let Some(target) = repair::Target::capture(s, tab_id) else {
        return;
    };
    let host = model::host_of(origin_of(&t.url).as_deref());
    let window = t.window_id.clone();
    let (shell, id) = (shell.clone(), tab_id.to_owned());
    blocker(
        "setAllowed",
        json!({ "host": host, "allowed": !on }),
        cx,
        move |answer, cx| {
            let failed = answer.is_null() || answer.get("error").is_some();
            blocker(
                "isAllowed",
                json!({ "host": host.clone() }),
                cx,
                move |a, cx| {
                    if !target.current(shell.read(cx)) {
                        return;
                    }
                    let allowed = a.get("allowed").and_then(Value::as_bool).unwrap_or(false);
                    if let Some(b) = state(cx).tabs.tab(&id).blocker.as_mut() {
                        b.allowed = allowed;
                    }
                    if failed {
                        show(
                            cx,
                            &window,
                            Toast::new(
                                "exclamationmark.triangle",
                                "Couldn’t change the Ad Blocker",
                            )
                            .message(format!("Blocking on {host} is as it was. Try again.")),
                        );
                    } else {
                        shell.read(cx).tab_command(&id, "reload");
                    }
                    crate::host::refresh_tab_window(&shell, &id, cx);
                },
            );
        },
    );
}

/// Clear Cookies and Data (clearData): asked first unless `confirmed`, then the site's cookies and storage go and the
/// page loads again.
pub fn clear_data(shell: &Entity<Shell>, tab_id: &str, confirmed: bool, cx: &mut App) {
    let s = shell.read(cx);
    let Some((profile, origin)) = site_of(s, tab_id) else {
        return;
    };
    let host = model::host_of(Some(&origin));
    let Some(target) = repair::Target::capture(s, tab_id) else {
        return;
    };
    let (title, message) = model::clear_question(&host);
    if !confirmed {
        let options = ConfirmOptions::new(&title, message, "Clear").destructive();
        let (shell, id) = (shell.clone(), tab_id.to_owned());
        return when_confirmed(options, cx, move |cx| {
            if target.current(shell.read(cx)) {
                clear_data(&shell, &id, true, cx);
            }
        });
    }
    let (shell2, id) = (shell.clone(), tab_id.to_owned());
    if s.store.tab_engine(tab_id) == bay_state::store::WEBKIT || profile.starts_with("incognito") {
        let (to, answer) = futures::channel::oneshot::channel();
        if let Some(live) = s.live(tab_id) {
            live.page().clear_site_data(json_reply(to));
        }
        when_answered(answer, cx, move |a, cx| {
            if !target.current(shell2.read(cx)) {
                return;
            }
            let cleared = Cleared::parse(&a.unwrap_or(Value::Null));
            state(cx).tabs.tab(&id).cleared = Some(model::cleared_text(cleared));
            shell2.read(cx).tab_command(&id, "reload");
            crate::host::refresh_tab_window(&shell2, &id, cx);
        });
        return;
    }
    ask(
        shell,
        &profile,
        SiteDataClear { origin },
        cx,
        move |a, cx| {
            if !target.current(shell2.read(cx)) {
                return;
            }
            let cleared = a.map(Cleared::from).unwrap_or_default();
            state(cx).tabs.tab(&id).cleared = Some(model::cleared_text(cleared));
            shell2.read(cx).tab_command(&id, "reload");
            crate::host::refresh_tab_window(&shell2, &id, cx);
        },
    );
}

/// Clear Cookies and Cache (clearSiteData.ts): asked first unless `confirmed`, then the site's cookies and storage go,
/// and the whole space's cache (Chromium clears it only whole), including a private window's in-memory profile.
fn clear_cookies_and_cache(shell: &Entity<Shell>, tab_id: &str, confirmed: bool, cx: &mut App) {
    let s = shell.read(cx);
    let Some(tab) = s.store.tabs.get(tab_id) else {
        return;
    };
    let Some((profile, origin)) = site_of(s, tab_id) else {
        return;
    };
    let window = tab.window_id.clone();
    let private = s.store.windows.get(&window).is_some_and(|w| w.incognito);
    let host = model::host_of(Some(&origin));
    let (title, message) = model::clear_cache_question(&host);
    if !confirmed {
        let options = ConfirmOptions::new(&title, message, "Clear").destructive();
        let (shell, id) = (shell.clone(), tab_id.to_owned());
        return when_confirmed(options, cx, move |cx| {
            clear_cookies_and_cache(&shell, &id, true, cx)
        });
    }
    if s.store.tab_engine(tab_id) == bay_state::store::WEBKIT || private {
        let (to, answer) = futures::channel::oneshot::channel();
        let (shell, id) = (shell.clone(), tab_id.to_owned());
        if let Some(live) = s.live(tab_id) {
            live.page().clear_site_data_and_cache(json_reply(to));
        }
        when_answered(answer, cx, move |a, cx| {
            let cleared = Cleared::parse(&a.unwrap_or(Value::Null));
            cache_cleared(&shell, &id, &window, &host, cleared, cx);
        });
        return;
    }
    let (cleared, cache) = futures::channel::oneshot::channel::<bool>();
    crate::platform::privacy::clear_browsing_data(&profile, &["cache"], None, move |failed| {
        let _ = cleared.send(failed.is_empty());
    });
    let (shell2, id) = (shell.clone(), tab_id.to_owned());
    ask(
        shell,
        &profile,
        SiteDataClear { origin },
        cx,
        move |a, cx| {
            when_answered(cache, cx, move |cache_done, cx| {
                let cleared = Cleared {
                    cache: Some(cache_done == Some(true)),
                    ..a.map(Cleared::from).unwrap_or_default()
                };
                cache_cleared(&shell2, &id, &window, &host, cleared, cx);
            });
        },
    );
}

/// The engine's JSON answer, sent on: null when there's none or it doesn't parse.
fn json_reply(
    to: futures::channel::oneshot::Sender<Value>,
) -> impl FnOnce(Option<String>) + 'static {
    move |a| {
        let _ = to.send(
            a.and_then(|a| serde_json::from_str::<Value>(&a).ok())
                .unwrap_or(Value::Null),
        );
    }
}

/// Clear Cookies and Cache's toast for the answer, and the page loaded again when it worked.
fn cache_cleared(
    shell: &Entity<Shell>,
    tab_id: &str,
    window: &str,
    host: &str,
    cleared: Cleared,
    cx: &mut App,
) {
    let (done, title, message) = model::clear_cache_toast(host, cleared);
    let icon = if done {
        "trash"
    } else {
        "exclamationmark.triangle"
    };
    show(cx, window, Toast::new(icon, title).message(message));
    if done {
        shell.read(cx).tab_command(tab_id, "reload");
    }
}

/// Redraws after `ms`, promoting what has waited (a selection) on the way.
fn redraw_after(shell: &Entity<Shell>, tab_id: &str, ms: f64, cx: &mut App) {
    let (shell, tab_id) = (shell.clone(), tab_id.to_owned());
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(Duration::from_millis(ms.max(0.) as u64 + 5))
            .await;
        cx.update(|cx| {
            let now = shell.read(cx).store.now();
            state(cx).tabs.tick(now);
            crate::host::refresh_tab_window(&shell, &tab_id, cx);
        });
    })
    .detach();
}

/// A page event of the tab's: its popovers, selection, held link and connection follow it, and the page's Search and
/// Copy Link to Highlight run.
pub fn page_event(
    shell: &Shell,
    tab_id: &str,
    name: &str,
    payload: &Value,
    cx: &mut Context<Shell>,
) {
    if name == "pageMessage" && payload.get("kind").and_then(Value::as_str) == Some("scroll") {
        toolbar::scroll(
            shell,
            tab_id,
            payload.get("data").unwrap_or(&Value::Null),
            cx,
        );
        crate::translate::wake(tab_id);
        return;
    }
    if name == "pageMessage" && payload.get("kind").and_then(Value::as_str) == Some("devMode") {
        developer::message(
            shell,
            tab_id,
            payload.get("data").unwrap_or(&Value::Null),
            cx,
        );
        return;
    }
    if name == "command" {
        let text = payload
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let mods = payload.get("modifiers").unwrap_or(&Value::Null);
        let flag = |k: &str| mods.get(k).and_then(Value::as_bool).unwrap_or(false);
        match payload.get("command").and_then(Value::as_str) {
            Some("search") => {
                let entity = cx.entity();
                let (id, text) = (tab_id.to_owned(), text.to_owned());
                let keys = (
                    flag("metaKey") || flag("ctrlKey"),
                    flag("shiftKey"),
                    flag("altKey"),
                    flag("middle"),
                );
                cx.defer(move |cx| selection::search(&entity, &id, &text, keys, cx));
            }
            Some("copyLinkToHighlight") => {
                let (entity, id) = (cx.entity(), tab_id.to_owned());
                cx.defer(move |cx| selection::copy_link_to_selection(&entity, &id, cx));
            }
            _ => {}
        }
        return;
    }
    if name == "ready" {
        state(cx)
            .tabs
            .retain(|id| shell.store.tabs.contains_key(id));
    }
    let now = shell.store.now();
    match state(cx).tabs.page_event(tab_id, name, payload, now) {
        Reaction::None => {}
        Reaction::Redraw => crate::host::refresh_shell_tab(shell, tab_id, cx),
        Reaction::RedrawAfter(ms) => {
            crate::host::refresh_shell_tab(shell, tab_id, cx);
            redraw_after(&cx.entity(), tab_id, ms, cx);
        }
        Reaction::FetchPreview { url, generation } => {
            crate::host::refresh_shell_tab(shell, tab_id, cx);
            preview::fetch(tab_id, &url, generation, cx);
        }
    }
}

/// The harness's site commands: `{"app": "site", "do": …, "tab": id}`. "state" reads the tab's; "toggle" opens or
/// closes Site Controls (`"popover": "zoom"` the bubble); "details" shows its details; "permission" sets `kind` to
/// `value`; "blocking" switches the blocker (`on`); "clearData" and "clearCache" clear without asking; "copyUrl" and "copyLink" copy; "pageCommand" is a page's own
/// command (`data`: {command, text, modifiers}); "more" runs a More menu item
/// (`id`); "message" posts a page message (`kind`, `data`) as the page's script would; "search" and "quote" press the
/// selection's buttons; "preview" presses a link card's button (`id`); "boost" switches one (`id`, `on`).
#[cfg(feature = "harness")]
pub fn dev(command: &Value, shell: &Entity<Shell>, cx: &mut App) -> Result<Value, String> {
    let text = |k: &str| command.get(k).and_then(Value::as_str).unwrap_or_default();
    let tab_id = text("tab").to_owned();
    if !shell.read(cx).store.tabs.contains_key(&tab_id) {
        return Err(format!("no tab {tab_id}"));
    }
    match text("do") {
        "state" => {}
        "toggle" => toggle(
            shell,
            &tab_id,
            if text("popover") == "zoom" {
                Popover::Zoom
            } else {
                Popover::SiteControls
            },
            cx,
        ),
        "details" => {
            let t = state(cx).tabs.tab(&tab_id);
            t.details_open = !t.details_open;
            crate::host::refresh_tab_window(shell, &tab_id, cx);
        }
        "repair" => {
            let t = state(cx).tabs.tab(&tab_id);
            t.repair_open = !t.repair_open;
            crate::host::refresh_tab_window(shell, &tab_id, cx);
        }
        "certificate" => {
            let t = state(cx).tabs.tab(&tab_id);
            t.certificate_open = !t.certificate_open;
            crate::host::refresh_tab_window(shell, &tab_id, cx);
        }
        "permission" => set_permission(shell, &tab_id, text("kind"), text("value"), cx),
        "blocking" => {
            let on = command.get("on").and_then(Value::as_bool).unwrap_or(true);
            set_blocking(shell, &tab_id, on, cx)
        }
        "toolbarReveal" => toolbar::reveal(&tab_id, cx),
        "toolbarPeek" => toolbar::peek(
            &tab_id,
            command.get("on").and_then(Value::as_bool).unwrap_or(false),
            cx,
        ),
        "developer" => developer::toggle(shell, &tab_id, cx),
        "inspect" => developer::set_inspecting(
            shell,
            &tab_id,
            command.get("on").and_then(Value::as_bool).unwrap_or(true),
            cx,
        ),
        "answerDeveloper" => developer::answer(
            shell,
            &tab_id,
            command.get("on").and_then(Value::as_bool).unwrap_or(false),
            cx,
        ),
        "clearData" => clear_data(shell, &tab_id, true, cx),
        "clearCache" => clear_cookies_and_cache(shell, &tab_id, true, cx),
        "copyUrl" => address::copy_page_url(shell, &tab_id, cx),
        "copyLink" => selection::copy_link_to_selection(shell, &tab_id, cx),
        "pageCommand" => {
            let (id, payload) = (
                tab_id.clone(),
                command.get("data").cloned().unwrap_or_default(),
            );
            shell.update(cx, |s, cx| page_event(s, &id, "command", &payload, cx));
        }
        "more" => controls::run_more(shell, &tab_id, text("id"), cx),
        "media" => controls::run_media(shell, &tab_id, text("id"), cx),
        "extension" => {
            let window = shell.read(cx).store.tabs[&tab_id].window_id.clone();
            controls::press_extension(&tab_id, &window, text("id"), None, cx)
        }
        "tile" => controls::run_tile(shell, &tab_id, text("id"), cx),
        "boost" => {
            let on = command.get("on").and_then(Value::as_bool).unwrap_or(true);
            controls::set_boost(shell, text("id"), on, cx)
        }
        "message" => {
            let payload = json!({ "kind": text("kind"), "data": command.get("data").cloned().unwrap_or_default() });
            let id = tab_id.clone();
            shell.update(cx, |s, cx| page_event(s, &id, "pageMessage", &payload, cx));
        }
        "search" => selection::search(
            &shell.clone(),
            &tab_id,
            "",
            (false, false, false, false),
            cx,
        ),
        "quote" => selection::share_quote(shell, &tab_id, cx),
        "preview" => preview::run(shell, &tab_id, text("id"), cx),
        "zoom" => {
            let step = command.get("step").and_then(Value::as_i64).unwrap_or(0) as i32;
            zoom::step(shell, &tab_id, step, cx)
        }
        other => return Err(format!("no site command {other}")),
    }
    Ok(describe(&tab_id, cx))
}

/// The harness's read of the tab named in a site command, before the command runs.
#[cfg(feature = "harness")]
pub fn dev_state(command: &Value, cx: &App) -> Value {
    describe(
        command
            .get("tab")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        cx,
    )
}

/// The tab's site chrome, for the harness.
#[cfg(feature = "harness")]
fn describe(tab_id: &str, cx: &App) -> Value {
    let t = tab(tab_id, cx);
    json!({
        "popover": t.popover.map(|p| format!("{p:?}")),
        "details": t.details_open,
        "repair": t.repair_open,
        "boostsPaused": t.paused_boost_host.is_some(),
        "blockingRepair": t.blocking_repair_action(),
        "certificate": t.certificate_open,
        "cleared": t.cleared,
        "security": t.security.as_ref().map(|s| format!("{:?}", s.level)),
        "settings": t.settings.as_ref().map(|(o, s)| {
            let values = s.settings.iter().map(|(k, v)| (k.clone(), json!(v.value)));
            json!({ "origin": o, "values": values.collect::<serde_json::Map<_, _>>() })
        }),
        "blocker": t.blocker.map(|b| json!({ "enabled": b.enabled, "allowed": b.allowed })),
        "selection": t.shown_selection().map(|s| s.text.clone()),
        "quoting": t.quoting,
        "toolbar": toolbar::describe(tab_id, cx),
        "developerOffer": cx.try_global::<SiteState>().and_then(|s| s.developer.offer(tab_id)),
        "inspecting": cx.try_global::<SiteState>().is_some_and(|s| s.developer.inspecting(tab_id)),
        "preview": t.preview.as_ref().map(|p| {
            let summary = p.summary.as_ref();
            json!({ "url": p.link.url, "title": summary.map(|s| &s.title), "summary": summary.map(|s| &s.text) })
        }),
    })
}
