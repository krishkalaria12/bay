//! The top layout's toolbar while reading (toolbar/AutoHideToolbar.tsx): a site-name strip, a delayed hover peek,
//! and the page translated beneath it without repeated viewport resizes.

use crate::app::Shell;
use crate::window::BrowserWindow;
use bay_runtime::toolbar_auto_hide::{Frame, Mode, Toolbar};
use bay_theme::Theme;
use bay_theme::design::{TextRole, corner};
use bay_widgets::color;
use bay_widgets::ui::{Ring, focus_ring, ink, typed};
use gpui::{
    AnyElement, App, BorrowAppContext, Context, Entity, Global, SharedString, div, prelude::*, px,
};
use serde_json::Value;
#[cfg(feature = "harness")]
use serde_json::json;
use std::collections::HashMap;
use std::time::Duration;

pub const STRIP_HEIGHT: f32 = 20.;

#[derive(Default)]
struct State {
    tabs: HashMap<String, Toolbar>,
    shown: HashMap<String, String>,
    frames: HashMap<String, Frame>,
    hover_generation: HashMap<String, u64>,
    shell: Option<Entity<Shell>>,
}
impl Global for State {}
fn state(cx: &mut App) -> &mut State {
    cx.default_global::<State>()
}

fn refresh_tab(tab: &str, cx: &mut App) {
    if let Some(shell) = cx.try_global::<State>().and_then(|s| s.shell.clone()) {
        crate::host::refresh_tab_window(&shell, tab, cx);
    } else {
        cx.refresh_windows();
    }
}

pub fn start(shell: &Entity<Shell>, cx: &mut App) {
    state(cx).shell = Some(shell.clone());
    cx.observe(shell, |shell, cx| {
        cx.update_default_global(|state: &mut State, cx| {
            let b = &shell.read(cx).store;
            state.tabs.retain(|id, _| b.tabs.contains_key(id));
            state.frames.retain(|id, _| b.tabs.contains_key(id));
            state
                .hover_generation
                .retain(|id, _| b.tabs.contains_key(id));
            state.shown.retain(|id, _| b.windows.contains_key(id));
            for window in b.windows.keys() {
                if let Some(tab) = b.active_tab_id(window, None)
                    && state.shown.get(window) != Some(&tab)
                {
                    state.tabs.entry(tab.clone()).or_default().reveal();
                    state.shown.insert(window.clone(), tab);
                }
            }
        });
    })
    .detach();
}

pub fn scroll(shell: &Shell, tab: &str, value: &Value, cx: &mut App) {
    let Some(direction) = value.get("state").and_then(Value::as_str) else {
        return;
    };
    if state(cx)
        .tabs
        .entry(tab.to_owned())
        .or_default()
        .scroll(direction)
    {
        crate::host::refresh_shell_tab(shell, tab, cx);
    }
}

pub fn frame(tab: &str, url: &str, enabled: bool, needs_bar: bool, cx: &mut App) -> Frame {
    let reduced = cx.reduce_motion();
    let state = state(cx);
    let frame = state.tabs.entry(tab.to_owned()).or_default().frame(
        url,
        enabled,
        needs_bar,
        reduced,
        crate::motion::now(),
    );
    state.frames.insert(tab.to_owned(), frame);
    frame
}

pub fn moving(cx: &App) -> bool {
    let now = crate::motion::now();
    cx.try_global::<State>()
        .is_some_and(|s| s.tabs.values().any(|t| t.moving(now)))
}

#[cfg(feature = "harness")]
pub fn describe(tab: &str, cx: &App) -> Value {
    cx.try_global::<State>()
        .and_then(|s| s.frames.get(tab))
        .map_or(
            Value::Null,
            |f| json!({"mode":format!("{:?}",f.mode),"bar":f.bar,"page":f.page,"tall":f.tall}),
        )
}

pub fn reveal(tab: &str, cx: &mut App) {
    state(cx).tabs.entry(tab.to_owned()).or_default().reveal();
    refresh_tab(tab, cx);
}

pub fn peek(tab: &str, on: bool, cx: &mut App) {
    state(cx).tabs.entry(tab.to_owned()).or_default().peek(on);
    refresh_tab(tab, cx);
}

fn hover(tab: &str, on: bool, cx: &mut App) {
    let generation = state(cx)
        .hover_generation
        .entry(tab.to_owned())
        .or_default();
    *generation = generation.wrapping_add(1);
    let (generation, tab) = (*generation, tab.to_owned());
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(Duration::from_millis(if on { 150 } else { 250 }))
            .await;
        cx.update(|cx| {
            if state(cx).hover_generation.get(&tab) == Some(&generation) {
                peek(&tab, on, cx);
            }
        });
    })
    .detach();
}

/// The fixed band and its controls, drawn after the page so a hover peek covers it.
pub fn layer(
    view: &BrowserWindow,
    theme: &Theme,
    tab: &str,
    frame: Frame,
    full_height: f32,
    controls: AnyElement,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let url = view
        .shell
        .read(cx)
        .store
        .tabs
        .get(tab)
        .map(|t| t.url.clone())
        .unwrap_or_default();
    let host = if url.starts_with("file:") {
        "File".to_owned()
    } else {
        bay_runtime::site::controls::host_of(Some(&url))
    };
    let room = full_height - STRIP_HEIGHT;
    // The pane's own card is behind the bar down to the page. Only over the page does the bar need its own.
    let foot = full_height - room * frame.bar as f32;
    let page_top = full_height - room * frame.page as f32;
    let (over, out, click) = (tab.to_owned(), tab.to_owned(), tab.to_owned());
    let mut layer = div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(full_height))
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(foot))
                .occlude(),
        )
        .when(foot > page_top, |d| {
            d.child(
                div()
                    .absolute()
                    .top(px(page_top))
                    .left_0()
                    .right_0()
                    .h(px(foot - page_top))
                    .bg(color(&theme.card)),
            )
        });
    if frame.mode == Mode::Collapsed {
        let fade =
            bay_runtime::motion::interpolate(frame.fade, &[0., 0.5, 1.], &[0., 0., 1.]) as f32;
        let r = &super::toolbar_roles(theme, &url);
        layer = layer.child(
            typed(div(), TextRole::Badge)
                .id("collapsed-toolbar")
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(STRIP_HEIGHT))
                .flex()
                .items_center()
                .justify_center()
                .text_color(ink(r.text_second))
                .role(gpui::Role::Button)
                .aria_label("Show Address Bar")
                .focusable()
                .tab_stop(true)
                .keyboard_click_on_key_down()
                .on_focus_visible_paint(focus_ring(Ring::Within(corner::CONTROL), r))
                .on_hover(move |on, _, cx| hover(&over, *on, cx))
                .on_click(move |_, _, cx| reveal(&click, cx))
                .child(div().opacity(fade).child(SharedString::from(host))),
        );
    }
    if frame.mode != Mode::Collapsed || frame.bar < 0.999 {
        let fade = bay_runtime::motion::interpolate(
            frame.fade,
            &[0., 0.2, 0.4, 0.6, 1.],
            &[1., 0.45, 0.15, 0., 0.],
        ) as f32;
        layer = layer.child(
            div()
                .id("auto-hide-toolbar-controls")
                .absolute()
                .top(px(-3. * frame.bar as f32))
                .left_0()
                .right_0()
                .scale(1. - 0.06 * frame.bar as f32)
                .opacity(fade)
                .on_hover(move |on, _, cx| hover(&out, *on, cx))
                .child(controls),
        );
    }
    layer.into_any_element()
}
