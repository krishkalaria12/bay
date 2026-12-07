//! Cross-platform window caption controls, titlebar clearance and Windows/Linux host hooks
//! (apps/browser/src/components/window/CaptionButtons.tsx and windowButtons.ts).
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

use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement,
    Role, SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder,
    px,
};
#[cfg(any(target_os = "windows", target_os = "linux", test))]
use serde_json::{Value, json};

/// Native macOS traffic-light clearance (apps/browser/src/lib/constants.ts).
pub const LIGHTS_WIDTH: f32 = 70.75;
/// Windows 11 caption button width in logical points.
pub const CAPTION_BUTTON_WIDTH: f32 = 46.;

const CLOSE_HOVER: &str = "#C42B1C";
const CLOSE_PRESSED: &str = "#C42B1CE6";
const GLYPH: f32 = 10.;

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

    #[cfg(any(target_os = "windows", target_os = "linux", test))]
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
                    let _ = cx.update(|cx| cx.refresh_windows());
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
            .map(|r| r.map(|v| v.round() as i32));
        let next = SentCaption {
            maximize,
            dark,
            reveal: reveal.round().max(0.) as i32,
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
        let Some(chrome) = crate::platform::chromium::registered_window(window.window_handle())
        else {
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
            let hover_bg = color(if is_close {
                CLOSE_HOVER
            } else {
                &theme.toolbar_hover
            });
            let active_bg = color(if is_close {
                CLOSE_PRESSED
            } else {
                &theme.toolbar_pressed
            });
            let icon_color = color(&theme.icon);
            let close_cb = on_close.clone();
            let mut el = div()
                .id(SharedString::from(format!("caption-{window_id}-{id_part}")))
                .relative()
                .w(px(CAPTION_BUTTON_WIDTH))
                .h(px(height))
                .role(Role::Button)
                .aria_label(label)
                .hover(move |s| s.bg(hover_bg))
                .active(move |s| s.bg(active_bg))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| match button {
                    WindowButton::Minimize => window.minimize_window(),
                    WindowButton::Maximize => window.zoom_window(),
                    WindowButton::Close => close_cb(window, cx),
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
                        .child(
                            Icon::new(icon_name)
                                .size(GLYPH)
                                .weight(300)
                                .color(icon_color),
                        ),
                );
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

    #[test]
    fn parses_linux_window_button_layouts() {
        let gnome_right = WindowButtonLayout::parse(&json!({
            "left": [],
            "right": ["minimize", "maximize", "close"]
        }))
        .unwrap();
        assert!(gnome_right.left.is_empty());
        assert_eq!(
            gnome_right.right,
            vec![
                WindowButton::Minimize,
                WindowButton::Maximize,
                WindowButton::Close
            ]
        );

        let ubuntu_left = WindowButtonLayout::parse(&json!({
            "left": ["close", "minimize", "maximize"],
            "right": []
        }))
        .unwrap();
        assert_eq!(
            ubuntu_left.left,
            vec![
                WindowButton::Close,
                WindowButton::Minimize,
                WindowButton::Maximize
            ]
        );
        assert!(ubuntu_left.right.is_empty());

        let empty = WindowButtonLayout::parse(&json!({"left": [], "right": []})).unwrap();
        assert!(empty.is_empty());
    }

    #[test]
    fn room_and_maximize_rect_follow_button_placement() {
        let mac = window_button_room(&WindowButtonLayout::default(), true);
        assert_eq!(
            mac,
            ButtonRoom {
                left: LIGHTS_WIDTH,
                right: 0.
            }
        );

        let win = WindowButtonLayout {
            left: Vec::new(),
            right: vec![
                WindowButton::Minimize,
                WindowButton::Maximize,
                WindowButton::Close,
            ],
        };
        assert_eq!(
            window_button_room(&win, false),
            ButtonRoom {
                left: 0.,
                right: 3. * CAPTION_BUTTON_WIDTH
            }
        );
        assert_eq!(
            maximize_rect(&win, 1000., 42.),
            Some([
                1000. - 2. * CAPTION_BUTTON_WIDTH,
                0.,
                CAPTION_BUTTON_WIDTH,
                42.
            ])
        );

        let linux_left = WindowButtonLayout {
            left: vec![WindowButton::Close, WindowButton::Maximize],
            right: Vec::new(),
        };
        assert_eq!(
            window_button_room(&linux_left, false),
            ButtonRoom {
                left: 2. * CAPTION_BUTTON_WIDTH,
                right: 0.
            }
        );
        assert_eq!(
            maximize_rect(&linux_left, 1000., 42.),
            Some([CAPTION_BUTTON_WIDTH, 0., CAPTION_BUTTON_WIDTH, 42.])
        );
    }
}
