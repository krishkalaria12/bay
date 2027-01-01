//! The extensions toolbar, popups and side panels (components/extensions state.ts, store.ts, ToolbarExtensions.tsx,
//! geometry.ts, constants.ts): which extensions a window shows, what their buttons show, where a popup goes, what a
//! click on an action does, and the menus. The app asks the engine and draws; the decisions are here.

pub mod search_engines;
pub mod service;
pub mod side_panels;
pub mod tabs;
pub mod web_store;

use std::collections::HashMap;

use bay_state::Browser;
use serde_json::Value;

use crate::layout::toolbar::BUTTON;
pub use crate::settings_panes::extensions::Extension;

/// A side panel's width range and header (SidePanel.tsx).
pub const SIDE_PANEL_MIN_WIDTH: f32 = 320.;
pub const SIDE_PANEL_MAX_WIDTH: f32 = 600.;
pub const SIDE_PANEL_WIDTH: f32 = 360.;
pub const SIDE_PANEL_HEADER: f32 = 40.;
/// How far a side panel's edge stretches past its range, and how soon (window/constants.ts).
const RESIZE_BAND: f32 = 36.;
const RESIZE_BAND_SCALE: f32 = 90.;
/// An action popup's size range (ExtensionOverlays.tsx).
pub const POPUP_MIN_SIZE: (f32, f32) = (25., 25.);
pub const POPUP_MAX_SIZE: (f32, f32) = (800., 600.);
/// Where Add Extension… goes (openWebStore).
pub const WEB_STORE_EXTENSIONS: &str = "https://chromewebstore.google.com/category/extensions";

/// Each profile's installed extensions, as the engine listed them (useExtensions.lists).
pub type Lists = HashMap<String, Vec<Extension>>;

/// The window, selected tab and document that initiated an asynchronous extension action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionContext {
    window_id: String,
    tab_id: Option<String>,
    profile: String,
    page_profile: String,
    document: Option<(u64, u64)>,
}

impl ActionContext {
    pub fn capture(
        b: &Browser,
        window_id: &str,
        document: impl FnOnce(&str) -> Option<(u64, u64)>,
    ) -> Option<Self> {
        b.windows.get(window_id)?;
        let tab_id = b.active_tab_id(window_id, None);
        let stamp = tab_id.as_deref().and_then(document);
        Some(Self {
            window_id: window_id.to_owned(),
            tab_id,
            profile: extension_profile(b, Some(window_id)),
            page_profile: page_profile(b, window_id),
            document: stamp,
        })
    }
}

// MARK: Profiles and windows (store.ts)

/// Whether the window is private.
pub fn is_private(b: &Browser, window_id: &str) -> bool {
    b.windows.get(window_id).is_some_and(|w| w.incognito)
}

/// The profile whose extensions a window lists: a private window's are the default profile's, off the record.
pub fn extension_profile(b: &Browser, window_id: Option<&str>) -> String {
    match window_id.and_then(|id| b.windows.get(id)) {
        Some(w) if !w.incognito => b.engine_profile(&w.space_id),
        _ => String::new(),
    }
}

/// The engine profile an extension's popup or side panel runs in: a private window's own.
pub fn page_profile(b: &Browser, window_id: &str) -> String {
    match b.windows.get(window_id) {
        Some(w) if w.incognito => b.engine_profile(&w.space_id),
        _ => extension_profile(b, Some(window_id)),
    }
}

/// Whether a window shows an extension: one that's on, and in a private window one the user let in (Chrome hosts
/// split-mode pages in the private profile and spanning ones in the original; both work once allowed).
pub fn shows_extension(private: bool, ext: &Extension) -> bool {
    ext.enabled && (!private || ext.incognito)
}

/// The extensions a window shows, by name.
pub fn window_extensions<'a>(lists: &'a Lists, b: &Browser, window_id: &str) -> Vec<&'a Extension> {
    if !b.windows.contains_key(window_id) {
        return Vec::new();
    }
    let private = is_private(b, window_id);
    lists
        .get(&extension_profile(b, Some(window_id)))
        .map(|list| {
            list.iter()
                .filter(|x| shows_extension(private, x))
                .collect()
        })
        .unwrap_or_default()
}

/// The extension the window shows by this id (shownIn).
pub fn shown_in<'a>(
    lists: &'a Lists,
    b: &Browser,
    window_id: &str,
    id: &str,
) -> Option<&'a Extension> {
    window_extensions(lists, b, window_id)
        .into_iter()
        .find(|x| x.id == id)
}

/// A list as the toolbar keeps it: by name, case aside.
pub fn sort_by_name(list: &mut [Extension]) {
    list.sort_by_key(|x| x.name.to_lowercase());
}

// MARK: Toolbar (ToolbarExtensions.tsx)

/// The toolbar's pinned extensions, and whether any are left for the puzzle menu.
pub fn toolbar_extensions<'a>(shown: &[&'a Extension]) -> (Vec<&'a Extension>, bool) {
    let pinned = shown.iter().copied().filter(|x| x.pinned).collect();
    (pinned, shown.iter().any(|x| !x.pinned))
}

// MARK: Side panel (SidePanel.tsx, useResizeDrag.ts)

/// The room a panel takes beside the card, `appear` of the way in (0 to 1).
pub fn side_panel_room(width: f32, appear: f32, card_inset: f32) -> f32 {
    appear * (width + card_inset - 1.)
}

/// A panel's width while its edge is dragged: past its range it stretches less and less.
pub fn drag_width(width: f32) -> f32 {
    let band = |over: f32| RESIZE_BAND * (1. - (-over / RESIZE_BAND_SCALE).exp());
    if width > SIDE_PANEL_MAX_WIDTH {
        SIDE_PANEL_MAX_WIDTH + band(width - SIDE_PANEL_MAX_WIDTH)
    } else if width < SIDE_PANEL_MIN_WIDTH {
        SIDE_PANEL_MIN_WIDTH - band(SIDE_PANEL_MIN_WIDTH - width)
    } else {
        width
    }
}

/// The pointer width represented by a stretched edge, so grabbing while settling does not jump.
pub fn unstretch_width(width: f32) -> f32 {
    let unband = |stretch: f32| {
        -RESIZE_BAND_SCALE * (1. - stretch.min(RESIZE_BAND - 0.01) / RESIZE_BAND).ln()
    };
    if width > SIDE_PANEL_MAX_WIDTH {
        SIDE_PANEL_MAX_WIDTH + unband(width - SIDE_PANEL_MAX_WIDTH)
    } else if width < SIDE_PANEL_MIN_WIDTH {
        SIDE_PANEL_MIN_WIDTH - unband(SIDE_PANEL_MIN_WIDTH - width)
    } else {
        width
    }
}

/// useResizeDrag's 260 ms settle, using Easing.out(Easing.back(1.2)).
pub fn side_panel_settle(from: f32, to: f32, elapsed: f64) -> f32 {
    let t = (elapsed / 0.260).clamp(0., 1.) as f32 - 1.;
    from + (to - from) * (1. + t * t * (2.2 * t + 1.2))
}

/// The width kept when the edge is let go.
pub fn settled_width(width: f32) -> f32 {
    width.clamp(SIDE_PANEL_MIN_WIDTH, SIDE_PANEL_MAX_WIDTH)
}

/// An action's state for a tab, as the engine answers it (ActionState).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ActionState {
    pub badge_text: String,
    pub badge_color: Option<String>,
    pub badge_text_color: Option<String>,
    pub title: String,
    pub popup: String,
    pub enabled: bool,
    pub icon: String,
}

/// The states NNCoreHost.actionStates answers: one per extension id.
pub fn parse_action_states(answer: &Value) -> HashMap<String, ActionState> {
    let text = |v: &Value, key: &str| {
        v.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let color = |v: &Value, key: &str| {
        v.get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    answer
        .as_object()
        .map(|states| {
            states
                .iter()
                .filter(|(_, v)| v.is_object())
                .map(|(id, v)| {
                    let state = ActionState {
                        badge_text: text(v, "badgeText"),
                        badge_color: color(v, "badgeColor"),
                        badge_text_color: color(v, "badgeTextColor"),
                        title: text(v, "title"),
                        popup: text(v, "popup"),
                        enabled: v.get("enabled").and_then(Value::as_bool).unwrap_or(true),
                        icon: text(v, "icon"),
                    };
                    (id.clone(), state)
                })
                .collect()
        })
        .unwrap_or_default()
}

/// What a toolbar button shows: its tooltip, icon (None: the puzzle piece), badge and whether it's dimmed.
#[derive(Clone, Debug, PartialEq)]
pub struct ButtonLook {
    pub title: String,
    pub icon: Option<String>,
    pub badge: Option<Badge>,
    pub dimmed: bool,
}

/// A badge's text (four characters at most) and colours.
#[derive(Clone, Debug, PartialEq)]
pub struct Badge {
    pub text: String,
    pub fill: String,
    pub text_color: String,
}

/// The button for an extension in the tab's state (ExtensionButton): the tab's title, icon and badge first, then the
/// manifest's.
pub fn button_look(ext: &Extension, state: Option<&ActionState>) -> ButtonLook {
    let first = |a: Option<&str>, b: Option<&str>, c: &str| {
        a.filter(|s| !s.is_empty())
            .or(b.filter(|s| !s.is_empty()))
            .unwrap_or(c)
            .to_owned()
    };
    let title = first(
        state.map(|s| s.title.as_str()),
        ext.action_title.as_deref(),
        &ext.name,
    );
    let icon = first(
        state.map(|s| s.icon.as_str()),
        ext.action_icon.as_deref(),
        &ext.icon,
    );
    let badge = state.filter(|s| !s.badge_text.is_empty()).map(|s| {
        let fill = badge_fill(s.badge_color.as_deref());
        Badge {
            text: s.badge_text.chars().take(4).collect(),
            text_color: s
                .badge_text_color
                .clone()
                .unwrap_or_else(|| contrast_text(&fill).to_owned()),
            fill,
        }
    });
    ButtonLook {
        title,
        icon: (!icon.is_empty()).then_some(icon),
        badge,
        dimmed: state.is_some_and(|s| !s.enabled),
    }
}

/// A badge's fill: its colour, else Chrome's grey (an unset colour comes as black).
pub fn badge_fill(color: Option<&str>) -> String {
    match color {
        Some(c) if !c.is_empty() && !c.eq_ignore_ascii_case("#000000") => c.to_owned(),
        _ => "#5F6368".to_owned(),
    }
}

/// Black or white text, whichever reads on `hex` (contrastText).
pub fn contrast_text(hex: &str) -> &'static str {
    let n =
        u32::from_str_radix(hex.trim_start_matches('#').get(..6).unwrap_or("0"), 16).unwrap_or(0);
    let (r, g, b) = ((n >> 16) & 255, (n >> 8) & 255, n & 255);
    if 0.299 * r as f64 + 0.587 * g as f64 + 0.114 * b as f64 > 160. {
        "#000000"
    } else {
        "#FFFFFF"
    }
}

/// A tab's states come a moment after it's shown: until they do, the button keeps what it showed (rather than flash
/// the manifest's icon without the badge).
pub fn shown_state<'a>(
    fetched: Option<&'a HashMap<String, ActionState>>,
    held: Option<&'a ActionState>,
    id: &str,
) -> Option<&'a ActionState> {
    match fetched {
        Some(states) => states.get(id),
        None => held,
    }
}

/// The extensions whose state the toolbar asks for in a window: those with an action that are pinned or have the
/// popup open (actions.ts pass).
pub fn action_ids(shown: &[&Extension], popup_extension: Option<&str>) -> Vec<String> {
    shown
        .iter()
        .filter(|x| {
            x.has_action != Some(false) && (x.pinned || popup_extension == Some(x.id.as_str()))
        })
        .map(|x| x.id.clone())
        .collect()
}

/// Windows that need a toolbar read. The idle fallback only asks the focused
/// window. The palette also needs unpinned actions while it is open.
pub fn action_windows<'a>(
    lists: &'a Lists,
    b: &'a Browser,
    popup: Option<(&'a str, &'a str)>,
    fallback: bool,
) -> impl Iterator<Item = (&'a str, Vec<String>)> {
    let focus = fallback
        .then(|| b.resolve_window_id(b.ui.focused_window_id.as_deref()))
        .flatten();
    b.window_order.iter().filter_map(move |window| {
        if fallback && focus.as_ref() != Some(window) {
            return None;
        }
        let shown = window_extensions(lists, b, window);
        let open = popup.filter(|(w, _)| *w == window).map(|(_, id)| id);
        let ids = polled_actions(b, window, &shown, open);
        (!ids.is_empty()).then_some((window.as_str(), ids))
    })
}

// Include unpinned actions in the existing poll only while the palette can display them.
fn polled_actions(
    b: &Browser,
    window: &str,
    shown: &[&Extension],
    popup: Option<&str>,
) -> Vec<String> {
    if b.window_ui
        .get(window)
        .is_some_and(|ui| ui.panel.open && ui.panel.mode.as_deref() != Some("searchTabs"))
    {
        shown
            .iter()
            .filter(|ext| ext.has_action != Some(false))
            .map(|ext| ext.id.clone())
            .collect()
    } else {
        action_ids(shown, popup)
    }
}

// MARK: Action popups (state.ts activateExtension, geometry.ts)

/// Where a toolbar button is in the window (its frame from the window's top-left).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Anchor {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Anchor {
    /// A button the window doesn't show: off its right edge, as bridge.ts's fallback.
    pub const OFF_TOOLBAR: Anchor = Anchor {
        x: 100_000.,
        y: 13.,
        width: BUTTON,
        height: BUTTON,
    };
}

/// A popup's frame in its window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopupFrame {
    pub width: f32,
    pub height: f32,
    pub left: f32,
    pub top: f32,
}

/// A popup's frame: under its button, its right edge on the button's, inside the window (extensionPopupGeometry).
pub fn popup_geometry(anchor: Anchor, size: (f32, f32), window: (f32, f32)) -> PopupFrame {
    let width = (size.0 + 1.).min((window.0 - 16.).max(1.));
    let height = (size.1 + 1.).min((window.1 - 16.).max(1.));
    let left = (anchor.x + anchor.width - width)
        .min(window.0 - width - 8.)
        .max(8.);
    let top = (anchor.y + anchor.height + 6.)
        .min(window.1 - height - 8.)
        .max(8.);
    PopupFrame {
        width,
        height,
        left,
        top,
    }
}

/// A popup page's measured size, within POPUP_MIN_SIZE and POPUP_MAX_SIZE.
pub fn popup_size(width: f32, height: f32) -> (f32, f32) {
    (
        width.clamp(POPUP_MIN_SIZE.0, POPUP_MAX_SIZE.0),
        height.clamp(POPUP_MIN_SIZE.1, POPUP_MAX_SIZE.1),
    )
}

/// The script a popup's page runs to say its size, or to wait for its next change (ExtensionOverlays MEASURE): it
/// posts `{w, h}` as JSON text.
pub const MEASURE_POPUP: &str = r#"
const measure = () => {
  const d = document.documentElement, b = document.body;
  return { w: Math.ceil(Math.max(d.scrollWidth, b ? b.scrollWidth : 0)), h: Math.ceil(Math.max(d.scrollHeight, b ? b.scrollHeight : 0)) };
};
const last = window.__baySize;
const now = measure();
if (!last || last.w !== now.w || last.h !== now.h) {
  window.__baySize = now;
  post("result", JSON.stringify(now));
} else {
  const ro = new ResizeObserver(() => {
    const m = measure();
    if (m.w === window.__baySize.w && m.h === window.__baySize.h) return;
    ro.disconnect();
    window.__baySize = m;
    post("result", JSON.stringify(m));
  });
  ro.observe(document.documentElement);
  if (document.body) ro.observe(document.body);
}"#;

/// The size a measure's answer gives, within the popup's range.
pub fn parse_measure(answer: &str) -> Option<(f32, f32)> {
    let mut value: Value = serde_json::from_str(answer).ok()?;
    // An evaluation's answer can come as the JSON text the script returned.
    if let Some(text) = value.as_str() {
        value = serde_json::from_str(text).ok()?;
    }
    let w = value.get("w")?.as_f64()? as f32;
    let h = value.get("h")?.as_f64()? as f32;
    Some(popup_size(w, h))
}

/// An extension page by its manifest path (`chrome-extension://<id>/<path>`).
pub fn extension_page(id: &str, path: &str) -> String {
    format!(
        "chrome-extension://{id}/{}",
        path.strip_prefix('/').unwrap_or(path)
    )
}

/// What a click on an extension's action does.
#[derive(Clone, Debug, PartialEq)]
pub enum Activation {
    /// Its popup was open in this window: it closes.
    ClosePopup,
    /// Its menu shows (it's off, or it has nothing to show).
    Menu,
    /// Nothing more: the engine ran it, or the window doesn't show it.
    Nothing,
    /// Its side panel opens or closes.
    ToggleSidePanel,
    /// Its popup opens at this page.
    Popup(String),
}

/// What happens before the engine is asked: None when the engine runs the action.
pub fn before_action(popup_open_here: bool, ext: &Extension, shown: bool) -> Option<Activation> {
    if popup_open_here {
        Some(Activation::ClosePopup)
    } else if !ext.enabled {
        Some(Activation::Menu)
    } else if !shown {
        Some(Activation::Nothing)
    } else {
        None
    }
}

/// Whether the tab's own popup must be asked for: the engine said popup, and the click came with no state (the
/// extensions menu and shortcuts pass none; the tab's popup may not be the manifest's).
pub fn needs_state(result: Option<&str>, state: Option<&ActionState>, browser_id: i64) -> bool {
    state.is_none() && result == Some("popup") && browser_id != 0
}

/// What the engine's answer to the action means (`result`: "none", "popup", "sidePanel", or None without a page),
/// with the tab's state for it. `shown`: the window still shows the extension (private access may have gone).
pub fn after_action(
    result: Option<&str>,
    state: Option<&ActionState>,
    ext: &Extension,
    shown: bool,
) -> Activation {
    if !shown {
        return Activation::Nothing;
    }
    let url = match state {
        Some(s) => s.popup.clone(),
        None => ext
            .popup
            .as_deref()
            .map(|p| extension_page(&ext.id, p))
            .unwrap_or_default(),
    };
    match result {
        Some("none") => Activation::Nothing,
        Some("sidePanel") => Activation::ToggleSidePanel,
        _ if url.is_empty() => {
            if result.is_none() {
                Activation::Menu
            } else {
                Activation::Nothing
            }
        }
        _ => Activation::Popup(url),
    }
}

// MARK: Menus

/// A line of a menu the toolbar shows: an item, or a separator.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuLine {
    Item {
        id: String,
        title: String,
        enabled: bool,
        symbol: Option<&'static str>,
    },
    Separator,
}

fn item(id: &str, title: &str, enabled: bool, symbol: Option<&'static str>) -> MenuLine {
    MenuLine::Item {
        id: id.to_owned(),
        title: title.to_owned(),
        enabled,
        symbol,
    }
}

/// The puzzle button's menu (OverflowButton): the window's extensions, then Pin, Manage and Add.
pub fn overflow_menu(shown: &[&Extension]) -> Vec<MenuLine> {
    let mut lines: Vec<MenuLine> = shown
        .iter()
        .map(|x| {
            item(
                &format!("open:{}", x.id),
                &x.name,
                true,
                x.pinned.then_some("pin.fill"),
            )
        })
        .collect();
    if !shown.is_empty() {
        lines.push(MenuLine::Separator);
    }
    lines.extend([
        item("pin", "Pin Extensions…", true, Some("pin")),
        item(
            "manage",
            "Manage Extensions…",
            true,
            Some("puzzlepiece.extension"),
        ),
        item("add", "Add Extension…", true, Some("plus")),
    ]);
    lines
}

/// An extension's own menu (showExtensionMenu): its name, Options, its side panel, Pin, Turn On or Off, Remove and
/// Manage.
pub fn extension_menu(ext: &Extension, side_panel_open: bool) -> Vec<MenuLine> {
    let mut lines = vec![
        item("name", &ext.name, false, None),
        MenuLine::Separator,
        item(
            "options",
            "Options",
            ext.options_url.is_some() && ext.enabled,
            None,
        ),
    ];
    if ext.side_panel.is_some() && ext.enabled {
        lines.push(item(
            "sidePanel",
            if side_panel_open {
                "Close Side Panel"
            } else {
                "Open Side Panel"
            },
            true,
            None,
        ));
    }
    lines.extend([
        if ext.pinned {
            item("pin", "Unpin", true, Some("pin.slash"))
        } else {
            item("pin", "Pin", true, Some("pin"))
        },
        item(
            "enable",
            if ext.enabled { "Turn Off" } else { "Turn On" },
            true,
            None,
        ),
        MenuLine::Separator,
        item("remove", "Remove Extension…", ext.may_modify, None),
        item("manage", "Manage Extensions…", true, None),
    ]);
    lines
}

/// The menu bar's Extensions items for a window (extensionMenu): id, title and icon.
pub fn menu_bar_items(shown: &[&Extension]) -> Vec<(String, String, String)> {
    shown
        .iter()
        .map(|x| {
            let icon = x
                .action_icon
                .clone()
                .filter(|i| !i.is_empty())
                .unwrap_or_else(|| x.icon.clone());
            (x.id.clone(), x.name.clone(), icon)
        })
        .collect()
}

// MARK: Installing (state.ts, ExtensionOverlays.tsx InstallDialog)

/// Whether text is an extension's id: 32 letters a to p.
pub fn is_extension_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| (b'a'..=b'p').contains(&b))
}

/// The extension a Chrome Web Store link (or a bare id) names (webStoreExtensionId).
pub fn web_store_extension_id(url_or_id: &str) -> Option<String> {
    let s = url_or_id.trim();
    if is_extension_id(s) {
        return Some(s.to_owned());
    }
    let url = url::Url::parse(s).ok()?;
    let host = url.host_str()?;
    let store = host == "chromewebstore.google.com"
        || (host == "chrome.google.com" && url.path().starts_with("/webstore/"));
    if !store {
        return None;
    }
    url.path()
        .split('/')
        .find(|part| is_extension_id(part))
        .map(str::to_owned)
}

/// The install dialog's title and button for the engine's kind of question ("install", "re-enable", "permissions"…).
pub fn install_words(kind: Option<&str>, name: &str) -> (String, &'static str) {
    match kind {
        Some("re-enable") => (format!("Turn “{name}” back on?"), "Turn On"),
        Some("permissions") => (format!("“{name}” needs new permissions"), "Allow"),
        _ => (format!("Add “{name}”?"), "Add Extension"),
    }
}

/// `text` in at most `max` characters, its middle left out (a folder's path keeps its ends).
pub fn middle_ellipsis(text: &str, max: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max {
        return text.to_owned();
    }
    let kept = max.saturating_sub(1);
    let head = kept / 2;
    let tail = &chars[chars.len() - (kept - head)..];
    let head = chars[..head].iter();
    head.chain(&['…']).chain(tail).collect()
}

/// What an unpacked extension's permissions let it do, as Chrome words it (permissionWarnings).
pub fn permission_warnings(permissions: &[String], host_permissions: &[String]) -> Vec<String> {
    let mut warnings: Vec<String> = Vec::new();
    let has = |p: &str| permissions.iter().any(|x| x == p);
    let hosts: Vec<&String> = host_permissions
        .iter()
        .filter(|h| {
            !["chrome:", "chrome-extension:", "about:", "data:"]
                .iter()
                .any(|s| h.starts_with(s))
        })
        .collect();
    let all_scheme = |h: &str| {
        ["*", "http", "https", "ws", "wss"]
            .iter()
            .any(|scheme| h.starts_with(&format!("{scheme}://*/")))
    };
    let all_hosts = hosts.iter().any(|h| *h == "<all_urls>" || all_scheme(h)) || has("debugger");
    if all_hosts || has("proxy") || has("pageCapture") || has("debugger") {
        warnings.push("Read and change all your data on all websites".into());
    } else if !hosts.is_empty() {
        let mut names: Vec<String> = Vec::new();
        for label in hosts.iter().filter_map(|h| host_label(h)) {
            if !names.contains(&label) {
                names.push(label);
            }
        }
        match names.as_slice() {
            [] => {}
            [a] => warnings.push(format!("Read and change your data on {a}")),
            [a, b] => warnings.push(format!("Read and change your data on {a} and {b}")),
            [a, b, c] => warnings.push(format!("Read and change your data on {a}, {b}, and {c}")),
            _ => warnings.push("Read and change your data on a number of websites".into()),
        }
    }
    let clipboard = has("clipboardRead") && has("clipboardWrite");
    if clipboard {
        warnings.push("Read and modify data you copy and paste".into());
    }
    for (permission, message) in PERMISSION_WARNINGS {
        if clipboard && permission.starts_with("clipboard") {
            continue;
        }
        if has(permission) {
            warnings.push(message.to_owned());
        }
    }
    if has("declarativeNetRequest") && !all_hosts && !has("declarativeNetRequestWithHostAccess") {
        warnings.push("Block content on any page".into());
    }
    let browsing = has("history");
    if !browsing && (has("tabs") || has("webNavigation")) && !all_hosts {
        warnings.push("Read your browsing history".into());
    }
    if browsing {
        warnings.push("Read and change your browsing history on all your signed-in devices".into());
    }
    let mut seen = Vec::new();
    warnings.retain(|w| {
        let fresh = !seen.contains(w);
        seen.push(w.clone());
        fresh
    });
    warnings
}

fn host_label(pattern: &str) -> Option<String> {
    let (_, rest) = pattern.split_once("://")?;
    let (wild, rest) = match rest.strip_prefix("*.") {
        Some(rest) => (true, rest),
        None => (false, rest),
    };
    let host = rest.split('/').next().filter(|h| !h.is_empty())?;
    Some(if wild {
        format!("all {host} sites")
    } else {
        host.to_owned()
    })
}

const PERMISSION_WARNINGS: [(&str, &str); 20] = [
    ("bookmarks", "Read and change your bookmarks"),
    ("clipboardRead", "Read data you copy and paste"),
    ("clipboardWrite", "Modify data you copy and paste"),
    (
        "contentSettings",
        "Change your settings that control websites’ access to features such as cookies, JavaScript, plugins, geolocation, microphone, camera etc.",
    ),
    ("desktopCapture", "Capture content of your screen"),
    ("downloads", "Manage your downloads"),
    ("downloads.open", "Open downloaded files"),
    ("geolocation", "Detect your physical location"),
    ("management", "Manage your apps, extensions, and themes"),
    (
        "nativeMessaging",
        "Communicate with cooperating native applications",
    ),
    ("notifications", "Display notifications"),
    ("privacy", "Change your privacy-related settings"),
    ("readingList", "Read and change entries in the reading list"),
    (
        "sessions",
        "Read your browsing history on all your signed-in devices",
    ),
    ("system.storage", "Identify and eject storage devices"),
    ("tabCapture", "Capture content of your screen"),
    ("tabGroups", "View and manage your tab groups"),
    (
        "topSites",
        "Read a list of your most frequently visited websites",
    ),
    ("ttsEngine", "Read all text spoken using synthesized speech"),
    (
        "webAuthenticationProxy",
        "Read and change all your data on all websites",
    ),
];

#[cfg(test)]
mod tests;
