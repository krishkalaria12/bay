//! Cross-platform window caption controls, titlebar clearance and Windows/Linux host hooks.
//!
//! - macOS keeps AppKit's native traffic lights (`LIGHTS_WIDTH = 70.75`).
//! - Windows draws Minimize, Maximize/Restore and Close on the right (`46 pt` each) and reports
//!   `BayShell.setWindowCaption` so `FrameWin` drives Windows 11 Snap Layouts (`HTMAXBUTTON`),
//!   DWM dark backdrop and auto-reveal bands.
//! - Linux follows the desktop's configured button order (`BayShell.windowButtonLayout` and
//!   `windowButtonLayout` app events from `WindowButtonLayoutLinux`), drawing the configured left
//!   or right groups (or none if the desktop leaves both empty).

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

use bay_theme::Theme;
use bay_theme::design::Ground;
use bay_widgets::{Icon, layout, ui::ink};
use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement,
    Role, SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder,
    px,
};
#[cfg(any(target_os = "windows", target_os = "linux"))]
use serde_json::{Value, json};

/// Native macOS traffic-light clearance.
pub const LIGHTS_WIDTH: f32 = 70.75;
/// Windows 11 caption button width in logical points.
pub const CAPTION_BUTTON_WIDTH: f32 = 46.;

/// The red of Windows' own Close button, under the pointer and pressed (0xRRGGBBAA).
const CLOSE_HOVER: u32 = 0xC42B_1CFF;
const CLOSE_PRESSED: u32 = 0xC42B_1CE6;
const GLYPH: f32 = 10.;

static BUTTON_OBSERVER: OnceLock<fn(WindowButton)> = OnceLock::new();

/// Registers a consent-gated telemetry observer for window caption button clicks.
pub fn set_button_observer(observer: fn(WindowButton)) {
    let _ = BUTTON_OBSERVER.set(observer);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowButton {
    Minimize,
    Maximize,
    Close,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowButtonLayout {
    pub left: Vec<WindowButton>,
    pub right: Vec<WindowButton>,
}

impl WindowButtonLayout {
    pub fn is_empty(&self) -> bool {
        self.left.is_empty() && self.right.is_empty()
    }

    #[cfg(any(target_os = "windows", target_os = "linux"))]
    pub fn parse(value: &Value) -> Option<Self> {
        let map = value.as_object()?;
        let side = |key: &str| -> Vec<WindowButton> {
            map.get(key)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter_map(|name| match name {
                    "minimize" => Some(WindowButton::Minimize),
                    "maximize" => Some(WindowButton::Maximize),
                    "close" => Some(WindowButton::Close),
                    _ => None,
                })
                .collect()
        };
        Some(Self {
            left: side("left"),
            right: side("right"),
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ButtonRoom {
    pub left: f32,
    pub right: f32,
}

#[cfg(target_os = "windows")]
#[derive(Clone, Debug, PartialEq)]
struct SentCaption {
    maximize: Option<[i32; 4]>,
    dark: bool,
    reveal: i32,
}

thread_local! {
    static LAYOUT: RefCell<WindowButtonLayout> = RefCell::new(default_layout());
    static REVEALED: RefCell<HashMap<String, bool>> = RefCell::new(HashMap::new());
    #[cfg(target_os = "windows")]
    static SENT: RefCell<HashMap<String, SentCaption>> = RefCell::new(HashMap::new());
}

fn default_layout() -> WindowButtonLayout {
    if cfg!(target_os = "windows") {
        WindowButtonLayout {
            left: Vec::new(),
            right: vec![
                WindowButton::Minimize,
                WindowButton::Maximize,
                WindowButton::Close,
            ],
        }
    } else {
        WindowButtonLayout::default()
    }
}

/// Starts listening to host caption-reveal (Windows) and window-button-layout (Linux) updates.
pub fn start(cx: &mut App) {
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        use futures::{StreamExt, channel::mpsc};

        let (tx, mut rx) = mpsc::unbounded::<(String, Value)>();
        let tx_events = tx.clone();
        bay_engine::chromium::services::subscribe("BayShell", move |event, payload| {
            if event == "onAppEvent" || event == "onWindowEvent" {
                let _ = tx_events.unbounded_send((event.to_owned(), payload));
            }
        });
        #[cfg(target_os = "linux")]
        {
            let tx_initial = tx;
            bay_engine::chromium::services::call(
                "BayShell",
                "windowButtonLayout",
                &json!([]),
                move |answer| {
                    if let Ok(layout) = answer {
                        let _ = tx_initial.unbounded_send((
                            "onAppEvent".to_owned(),
                            json!({"type": "windowButtonLayout", "layout": layout}),
                        ));
                    }
                },
            );
        }
        #[cfg(not(target_os = "linux"))]
        drop(tx);

        cx.spawn(async move |cx| {
            while let Some((event, payload)) = rx.next().await {
                let mut changed = false;
                if event == "onAppEvent"
                    && payload["type"].as_str() == Some("windowButtonLayout")
                    && let Some(next) = WindowButtonLayout::parse(&payload["layout"])
                {
                    LAYOUT.with_borrow_mut(|current| {
                        if *current != next {
                            *current = next;
                            changed = true;
                        }
                    });
                } else if event == "onWindowEvent"
                    && payload["type"].as_str() == Some("caption")
                    && let (Some(id), Some(on)) =
                        (payload["id"].as_str(), payload["revealed"].as_bool())
                {
                    REVEALED.with_borrow_mut(|map| {
                        if map.get(id).copied().unwrap_or(false) != on {
                            map.insert(id.to_owned(), on);
                            changed = true;
                        }
                    });
                }
                if changed {
                    cx.update(|cx| cx.refresh_windows());
                }
            }
        })
        .detach();
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    let _ = cx;
}

/// Removes cached caption state when a window closes.
pub fn forget(window_id: &str) {
    REVEALED.with_borrow_mut(|map| {
        map.remove(window_id);
    });
    #[cfg(target_os = "windows")]
    SENT.with_borrow_mut(|map| {
        map.remove(window_id);
    });
}

/// Current desktop window-button layout.
pub fn layout() -> WindowButtonLayout {
    LAYOUT.with_borrow(Clone::clone)
}

/// Whether the pointer is currently in Windows' hidden-caption reveal band for `window_id`.
pub fn revealed(window_id: &str) -> bool {
    REVEALED.with_borrow(|map| map.get(window_id).copied().unwrap_or(false))
}

/// Outer-edge clearance reserved for window controls on the current desktop.
pub fn room() -> ButtonRoom {
    window_button_room(&layout(), cfg!(target_os = "macos"))
}

/// Pure clearance computation for unit tests and layout helpers.
pub fn window_button_room(layout: &WindowButtonLayout, has_traffic_lights: bool) -> ButtonRoom {
    ButtonRoom {
        left: if has_traffic_lights { LIGHTS_WIDTH } else { 0. }
            + layout.left.len() as f32 * CAPTION_BUTTON_WIDTH,
        right: layout.right.len() as f32 * CAPTION_BUTTON_WIDTH,
    }
}

/// Resolved caption bar geometry for a browser window.
///
/// Follows Arc for Windows and Zen Browser's Single Toolbar layout: when the address bar lives in
/// the sidebar on Windows or Linux, window controls sit flush at `y = 0` in a compact, always-visible
/// `CAPTION_BAR_HEIGHT` (`34 pt`) bar instead of hiding behind hover-reveal or sitting under a menu bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BrowserCaptionMetrics {
    /// Whether a dedicated top caption strip sits above the page card.
    pub caption_bar: bool,
    /// Whether that strip is hidden by the setting: the page runs to the top edge, and the buttons float over it while
    /// the pointer is up there.
    pub floating: bool,
    /// Whether the sidebar starts below `height` so caption buttons on the same edge never collide
    /// with sidebar header controls (e.g., right-hand sidebar on Windows or left-hand buttons on Linux).
    pub sidebar_under_caption: bool,
    /// Caption button hit-test and render height.
    pub height: f32,
    /// Vertical center of the caption button glyphs from `y = 0`.
    pub glyph_center: f32,
}

/// Computes browser window caption strip placement and height for any desktop button layout.
#[allow(clippy::too_many_arguments)]
pub fn browser_caption_metrics(
    layout: &WindowButtonLayout,
    fullscreen_page: bool,
    small: bool,
    tab_layout_top: bool,
    sidebar_open: bool,
    sidebar_right: bool,
    address_in_sidebar: bool,
    hide_bar: bool,
    small_bar_height: f32,
    toolbar_height: f32,
) -> BrowserCaptionMetrics {
    let own_bar =
        !fullscreen_page && !small && !tab_layout_top && address_in_sidebar && !layout.is_empty();
    let floating = own_bar && hide_bar;
    let caption_bar = own_bar && !hide_bar;
    let sidebar_under_caption = caption_bar
        && sidebar_open
        && ((sidebar_right && !layout.right.is_empty())
            || (!sidebar_right && !layout.left.is_empty()));
    let (height, glyph_center) = if small {
        (small_bar_height, small_bar_height / 2.)
    } else if tab_layout_top && sidebar_open {
        (layout::TOP_STRIP_HEIGHT, layout::TOP_STRIP_HEIGHT / 2.)
    } else if own_bar {
        (layout::CAPTION_BAR_HEIGHT, layout::CAPTION_BAR_HEIGHT / 2.)
    } else {
        (
            layout::CARD_TOP + toolbar_height,
            layout::CARD_TOP + toolbar_height / 2.,
        )
    };
    BrowserCaptionMetrics {
        caption_bar,
        floating,
        sidebar_under_caption,
        height,
        glyph_center,
    }
}

/// The maximize button's rect `[x, y, w, h]` in window content DIPs, for Windows `HTMAXBUTTON`.
#[cfg(any(target_os = "windows", test))]
pub fn maximize_rect(layout: &WindowButtonLayout, width: f32, height: f32) -> Option<[f32; 4]> {
    if let Some(index) = layout
        .left
        .iter()
        .position(|b| *b == WindowButton::Maximize)
    {
        return Some([
            index as f32 * CAPTION_BUTTON_WIDTH,
            0.,
            CAPTION_BUTTON_WIDTH,
            height,
        ]);
    }
    if let Some(index) = layout
        .right
        .iter()
        .position(|b| *b == WindowButton::Maximize)
    {
        let start = (width - layout.right.len() as f32 * CAPTION_BUTTON_WIDTH).max(0.);
        return Some([
            start + index as f32 * CAPTION_BUTTON_WIDTH,
            0.,
            CAPTION_BUTTON_WIDTH,
            height,
        ]);
    }
    None
}

/// Opens the native Windows/Linux system menu on titlebar right-click.
pub fn on_titlebar_right_click(event: &MouseDownEvent, window: &mut Window, cx: &mut App) {
    #[cfg(not(target_os = "macos"))]
    {
        window.show_window_menu(event.position);
        cx.stop_propagation();
    }
    #[cfg(target_os = "macos")]
    let _ = (event, window, cx);
}

/// Syncs Windows caption hit-test rect (`HTMAXBUTTON`), DWM dark mode and reveal band.
pub fn sync_caption(
    window_id: &str,
    window: &Window,
    width: f32,
    height: f32,
    dark: bool,
    reveal: f32,
    hidden: bool,
) {
    #[cfg(target_os = "windows")]
    {
        let buttons = layout();
        let shown = !window.is_fullscreen() && !hidden;
        let maximize = shown
            .then(|| maximize_rect(&buttons, width, height))
            .flatten()
            .map(|r| r.map(|v| (v * window.interface_scale()).round() as i32));
        let next = SentCaption {
            maximize,
            dark,
            reveal: (reveal * window.interface_scale()).round().max(0.) as i32,
        };
        let unchanged = SENT.with_borrow_mut(|map| {
            if map.get(window_id) == Some(&next) {
                true
            } else {
                map.insert(window_id.to_owned(), next.clone());
                false
            }
        });
        if unchanged {
            return;
        }
        let Some(chrome) = crate::chromium::registered_window(window.window_handle()) else {
            return;
        };
        let native_id = chrome.id().to_owned();
        let maximize_json = next.maximize.map_or(Value::Null, |r| json!(r));
        let args = json!([
            native_id,
            {
                "maximize": maximize_json,
                "dark": next.dark,
                "reveal": next.reveal,
            }
        ]);
        bay_engine::chromium::defer(move || {
            bay_engine::chromium::services::call_parented(
                Some(chrome),
                "BayShell",
                "setWindowCaption",
                &args,
                |_| {},
            );
        });
    }
    #[cfg(not(target_os = "windows"))]
    let _ = (window_id, window, width, height, dark, reveal, hidden);
}

/// Draws Windows or Linux desktop window buttons over the window's top corners, returning `None`
/// on macOS, in fullscreen, when hidden, or when the desktop configures no buttons.
#[allow(clippy::too_many_arguments)]
pub fn render_buttons(
    window_id: &str,
    theme: &Theme,
    width: f32,
    height: f32,
    glyph_center: f32,
    reveal: f32,
    hidden: bool,
    window: &Window,
    on_close: impl Fn(&mut Window, &mut App) + Clone + 'static,
) -> Option<AnyElement> {
    sync_caption(window_id, window, width, height, theme.dark, reveal, hidden);
    let buttons = layout();
    if buttons.is_empty() || window.is_fullscreen() || hidden {
        return None;
    }
    let roles = theme.roles(Ground::Window);
    let maximized = window.is_maximized();
    let glyph_top = (glyph_center - GLYPH / 2.).max(0.);
    let mut groups: Vec<AnyElement> = Vec::new();
    for (side_name, is_left, items) in [
        ("left", true, &buttons.left),
        ("right", false, &buttons.right),
    ] {
        if items.is_empty() {
            continue;
        }
        let mut group = div()
            .id(SharedString::from(format!(
                "caption-group-{window_id}-{side_name}"
            )))
            .absolute()
            .top_0()
            .when(is_left, |d| d.left_0())
            .when(!is_left, |d| d.right_0())
            .h(px(height))
            .flex()
            .flex_row()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        for &button in items {
            let (id_part, icon_name, label, is_close, show_tooltip) = match button {
                WindowButton::Minimize => ("minimize", "window.minimize", "Minimize", false, true),
                WindowButton::Maximize => (
                    "maximize",
                    if maximized {
                        "window.restore"
                    } else {
                        "window.maximize"
                    },
                    if maximized {
                        "Restore Down"
                    } else {
                        "Maximize"
                    },
                    false,
                    !cfg!(target_os = "windows"),
                ),
                WindowButton::Close => ("close", "window.close", "Close", true, true),
            };
            let (hover_bg, active_bg) = if is_close {
                (gpui::rgba(CLOSE_HOVER), gpui::rgba(CLOSE_PRESSED))
            } else {
                (ink(roles.control), ink(roles.control_pressed))
            };
            let icon_color = ink(roles.icon);
            let close_group = SharedString::from(format!("caption-close-{window_id}"));
            let close_cb = on_close.clone();
            let mut el = div()
                .id(SharedString::from(format!("caption-{window_id}-{id_part}")))
                .when(is_close, |d| d.group(close_group.clone()))
                .relative()
                .w(px(CAPTION_BUTTON_WIDTH))
                .h(px(height))
                .role(Role::Button)
                .aria_label(label)
                .hover(move |s| s.bg(hover_bg))
                .active(move |s| s.bg(active_bg))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    if let Some(observer) = BUTTON_OBSERVER.get() {
                        observer(button);
                    }
                    match button {
                        WindowButton::Minimize => window.minimize_window(),
                        WindowButton::Maximize => window.zoom_window(),
                        WindowButton::Close => close_cb(window, cx),
                    }
                })
                .child(
                    div()
                        .absolute()
                        .top(px(glyph_top))
                        .left(px((CAPTION_BUTTON_WIDTH - GLYPH) / 2.))
                        .size(px(GLYPH))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(is_close, |d| {
                            d.group_hover(close_group.clone(), |s| s.opacity(0.))
                        })
                        .child(
                            Icon::new(icon_name)
                                .size(GLYPH)
                                .weight(300)
                                .color(icon_color),
                        ),
                )
                .when(is_close, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(glyph_top))
                            .left(px((CAPTION_BUTTON_WIDTH - GLYPH) / 2.))
                            .size(px(GLYPH))
                            .flex()
                            .items_center()
                            .justify_center()
                            .opacity(0.)
                            .group_hover(close_group.clone(), |s| s.opacity(1.))
                            .child(
                                Icon::new(icon_name)
                                    .size(GLYPH)
                                    .weight(300)
                                    .color(gpui::white().into()),
                            ),
                    )
                });
            if show_tooltip {
                el = el.tooltip(bay_widgets::tooltip(label));
            }
            group = group.child(el);
        }
        groups.push(group.into_any_element());
    }
    Some(
        div()
            .id(SharedString::from(format!("caption-{window_id}")))
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(height))
            .children(groups)
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn windows_layout() -> WindowButtonLayout {
        WindowButtonLayout {
            left: Vec::new(),
            right: vec![
                WindowButton::Minimize,
                WindowButton::Maximize,
                WindowButton::Close,
            ],
        }
    }

    fn linux_left_layout() -> WindowButtonLayout {
        WindowButtonLayout {
            left: vec![
                WindowButton::Close,
                WindowButton::Minimize,
                WindowButton::Maximize,
            ],
            right: Vec::new(),
        }
    }

    #[test]
    fn windows_default_left_sidebar_places_compact_caption_bar_at_top() {
        let m = browser_caption_metrics(
            &windows_layout(),
            false,
            false,
            false,
            true,
            false,
            true,
            false,
            40.,
            layout::TOOLBAR_HEIGHT,
        );
        assert!(m.caption_bar);
        assert!(!m.sidebar_under_caption);
        assert_eq!(m.height, layout::CAPTION_BAR_HEIGHT);
        assert_eq!(m.glyph_center, layout::CAPTION_BAR_HEIGHT / 2.);
    }

    #[test]
    fn windows_right_sidebar_starts_below_caption_bar_to_avoid_button_overlap() {
        let m = browser_caption_metrics(
            &windows_layout(),
            false,
            false,
            false,
            true,
            true,
            true,
            false,
            40.,
            layout::TOOLBAR_HEIGHT,
        );
        assert!(m.caption_bar);
        assert!(m.sidebar_under_caption);
        assert_eq!(m.height, layout::CAPTION_BAR_HEIGHT);
    }

    #[test]
    fn windows_collapsed_sidebar_keeps_caption_bar_visible() {
        let m = browser_caption_metrics(
            &windows_layout(),
            false,
            false,
            false,
            false,
            false,
            true,
            false,
            40.,
            layout::TOOLBAR_HEIGHT,
        );
        assert!(m.caption_bar);
        assert!(!m.sidebar_under_caption);
        assert_eq!(m.height, layout::CAPTION_BAR_HEIGHT);
    }

    #[test]
    fn linux_left_buttons_offset_left_sidebar_below_caption_bar() {
        let m = browser_caption_metrics(
            &linux_left_layout(),
            false,
            false,
            false,
            true,
            false,
            true,
            false,
            40.,
            layout::TOOLBAR_HEIGHT,
        );
        assert!(m.caption_bar);
        assert!(m.sidebar_under_caption);
        assert_eq!(m.height, layout::CAPTION_BAR_HEIGHT);
    }

    #[test]
    fn hiding_the_bar_floats_its_buttons_and_leaves_other_layouts_alone() {
        let metrics = |layout: &WindowButtonLayout, top, address_in_sidebar| {
            browser_caption_metrics(
                layout,
                false,
                false,
                top,
                true,
                false,
                address_in_sidebar,
                true,
                40.,
                layout::TOOLBAR_HEIGHT,
            )
        };
        for buttons in [windows_layout(), linux_left_layout()] {
            let m = metrics(&buttons, false, true);
            assert!(m.floating && !m.caption_bar);
            assert!(!m.sidebar_under_caption, "the sidebar gets its corner back");
            assert_eq!(m.height, layout::CAPTION_BAR_HEIGHT);
        }
        // Tabs on top and the toolbar hold the buttons in a bar that stays.
        assert!(!metrics(&windows_layout(), true, false).floating);
        assert!(!metrics(&windows_layout(), false, false).floating);
        assert!(!metrics(&WindowButtonLayout::default(), false, true).floating);
    }

    #[test]
    fn macos_and_top_layouts_never_add_dedicated_caption_bar() {
        let macos = browser_caption_metrics(
            &WindowButtonLayout::default(),
            false,
            false,
            false,
            true,
            false,
            true,
            false,
            40.,
            layout::TOOLBAR_HEIGHT,
        );
        assert!(!macos.caption_bar);
        assert!(!macos.sidebar_under_caption);

        let top_tabs = browser_caption_metrics(
            &windows_layout(),
            false,
            false,
            true,
            true,
            false,
            false,
            false,
            40.,
            layout::TOOLBAR_HEIGHT,
        );
        assert!(!top_tabs.caption_bar);
        assert_eq!(top_tabs.height, layout::TOP_STRIP_HEIGHT);

        let toolbar = browser_caption_metrics(
            &windows_layout(),
            false,
            false,
            false,
            true,
            false,
            false,
            false,
            40.,
            layout::TOOLBAR_HEIGHT,
        );
        assert!(!toolbar.caption_bar);
        assert_eq!(toolbar.height, layout::CARD_TOP + layout::TOOLBAR_HEIGHT);

        let fullscreen = browser_caption_metrics(
            &windows_layout(),
            true,
            false,
            false,
            true,
            false,
            true,
            false,
            40.,
            layout::TOOLBAR_HEIGHT,
        );
        assert!(!fullscreen.caption_bar);
    }

    #[test]
    fn maximize_rect_aligns_with_top_right_caption_bar() {
        let rect = maximize_rect(&windows_layout(), 1280., layout::CAPTION_BAR_HEIGHT);
        assert_eq!(
            rect,
            Some([
                1280. - 2. * CAPTION_BUTTON_WIDTH,
                0.,
                CAPTION_BUTTON_WIDTH,
                34.
            ])
        );
    }
}
