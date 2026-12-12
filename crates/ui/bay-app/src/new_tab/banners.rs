//! New Tab's diagnostics request and default-browser trial check-in.

use std::collections::HashMap;
use std::time::Duration;

use bay_runtime::motion::Spring;
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{AnyElement, App, Global, MouseButton, SharedString, div, img, prelude::*, px};

use super::motion;
use crate::window::BrowserWindow;

#[derive(Clone, Copy, Default)]
struct State {
    hovered: bool,
    pressed: bool,
    leaving: bool,
}
#[derive(Default)]
struct Banners(HashMap<(String, bool), State>);
impl Global for Banners {}

fn state(window: &str, check_in: bool, cx: &mut App) -> State {
    *cx.default_global::<Banners>()
        .0
        .entry((window.to_owned(), check_in))
        .or_default()
}

fn hover(window: &str, check_in: bool, hovered: bool, cx: &mut App) {
    cx.default_global::<Banners>()
        .0
        .entry((window.to_owned(), check_in))
        .or_default()
        .hovered = hovered;
    cx.refresh_windows();
}

fn press(window: &str, pressed: bool, cx: &mut App) {
    cx.default_global::<Banners>()
        .0
        .entry((window.to_owned(), true))
        .or_default()
        .pressed = pressed;
    cx.refresh_windows();
}

fn leave(
    shell: &gpui::Entity<crate::app::Shell>,
    window: &str,
    check_in: bool,
    feedback: bool,
    share: Option<bool>,
    cx: &mut App,
) {
    let key = (window.to_owned(), check_in);
    let state = cx
        .default_global::<Banners>()
        .0
        .entry(key.clone())
        .or_default();
    if state.leaving {
        return;
    }
    state.leaving = true;
    let (shell, window) = (shell.clone(), window.to_owned());
    let duration = if motion::reduced(cx) {
        Duration::ZERO
    } else {
        Duration::from_millis(220)
    };
    cx.spawn(async move |cx| {
        cx.background_executor().timer(duration).await;
        cx.update(|cx| {
            cx.default_global::<Banners>().0.remove(&key);
            motion::reset(&window, if check_in { "check-in" } else { "telemetry" }, cx);
            if check_in {
                super::cards::dismiss_check_in(cx);
                if feedback {
                    shell.update(cx, |s, cx| {
                        s.store.ui.focused_window_id = Some(window);
                        crate::commands::run(s, "sendFeedback", cx);
                    });
                }
            } else if let Some(share) = share {
                crate::telemetry::set_sharing(share, cx);
            } else {
                crate::telemetry::dismiss_ask(cx);
            }
        });
    })
    .detach();
    cx.refresh_windows();
}

fn close(view: &BrowserWindow, theme: &Theme, check_in: bool) -> AnyElement {
    let view_id = view.id.clone();
    let shell = view.shell.clone();
    let fill = color(if theme.dark { "#FFFFFF14" } else { "#00000033" });
    let hover = color(if theme.dark { "#FFFFFF4D" } else { "#0000004D" });
    div()
        .id(if check_in {
            "check-in-dismiss"
        } else {
            "telemetry-dismiss"
        })
        .absolute()
        .right(px(-8.))
        .top(px(-8.))
        .size(px(23.))
        .rounded(px(11.5))
        .bg(fill)
        .hover(move |d| d.bg(hover))
        .border(px(1.))
        .border_color(color(if theme.dark { "#FFFFFF1F" } else { "#00000014" }))
        .flex()
        .items_center()
        .justify_center()
        .tooltip(bay_widgets::tooltip("Dismiss"))
        .role(gpui::Role::Button)
        .focusable()
        .tab_stop(true)
        .keyboard_click_on_key_down()
        .on_focus_visible_paint(bay_widgets::controls::focus_ring(theme.dark))
        .aria_label("Dismiss")
        .on_click(move |_, _, cx| {
            leave(&shell, &view_id, check_in, false, None, cx);
        })
        .child(
            Icon::new("xmark")
                .size(10.)
                .weight(500)
                .color(color("#FFFFFFE6")),
        )
        .into_any_element()
}

fn action(view: &BrowserWindow, theme: &Theme, share: bool) -> AnyElement {
    let (shell, window) = (view.shell.clone(), view.id.clone());
    let (base, hover, pressed) = if theme.dark {
        ("#FFFFFF17", "#FFFFFF24", "#FFFFFF2E")
    } else {
        ("#0000000D", "#00000017", "#0000001F")
    };
    let title = if share { "Share" } else { "Not now" };
    div()
        .id(if share {
            "telemetry-share"
        } else {
            "telemetry-not-now"
        })
        .flex_1()
        .h(px(26.))
        .rounded(px(7.))
        .bg(color(base))
        .hover(move |d| d.bg(color(hover)))
        .active(move |d| d.bg(color(pressed)))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(12.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(color(if theme.dark { "#FFFFFFD9" } else { "#000000CC" }))
        .role(gpui::Role::Button)
        .focusable()
        .tab_stop(true)
        .keyboard_click_on_key_down()
        .on_focus_visible_paint(bay_widgets::controls::focus_ring(theme.dark))
        .aria_label(title)
        .on_click(move |_, _, cx| {
            leave(&shell, &window, false, false, Some(share), cx);
        })
        .child(title)
        .into_any_element()
}

pub fn render(view: &BrowserWindow, theme: &Theme, check_in: bool, cx: &mut App) -> AnyElement {
    let s = state(&view.id, check_in, cx);
    let id = if check_in { "check-in" } else { "telemetry" };
    let opacity = motion::timing(
        &view.id,
        &format!("{id}-opacity"),
        0.,
        if s.leaving { 0. } else { 1. },
        (
            if s.leaving { 0.22 } else { 0.3 },
            if check_in { 0.3 } else { 0.6 },
            motion::QUAD_OUT,
        ),
        cx,
    );
    let target = if s.leaving || s.pressed {
        0.98
    } else if check_in && s.hovered {
        1.02
    } else {
        1.
    };
    let spring_scale = motion::spring(
        &view.id,
        &format!("{id}-scale"),
        1.,
        target,
        Spring::response(0.2, 0.5),
        cx,
    );
    let scale = if s.leaving {
        motion::timing(
            &view.id,
            &format!("{id}-leave-scale"),
            f64::from(spring_scale),
            0.98,
            (0.22, 0., motion::QUAD_OUT),
            cx,
        )
    } else {
        motion::spring(
            &view.id,
            &format!("{id}-scale"),
            1.,
            target,
            Spring::response(0.2, 0.5),
            cx,
        )
    };
    let w = view.id.clone();
    let primary = color(if theme.dark { "#FFFFFFCC" } else { "#000000CC" });
    let secondary = color(if theme.dark { "#FFFFFF99" } else { "#00000087" });
    let card = div()
        .child(motion::probe(&view.id, id))
        .id(SharedString::from(format!("new-tab-{id}")))
        .absolute()
        .left(px(8.))
        .top(px(8.))
        .w(px(if check_in { 266. } else { 284. }))
        .rounded(px(10.))
        .border(px(1.))
        .border_color(color(if theme.dark { "#FFFFFF0A" } else { "#00000014" }))
        .bg(color(if theme.dark { "#FFFFFF17" } else { "#FFFFFF80" }))
        .shadow(vec![gpui::BoxShadow {
            color: gpui::hsla(0., 0., 0., if theme.dark { 0.3 } else { 0.1 }),
            offset: gpui::point(px(0.), px(8.)),
            blur_radius: px(24.),
            spread_radius: px(0.),
            inset: false,
        }])
        .opacity(opacity)
        .when(s.leaving, |d| d.pointer_events_none())
        .scale(scale)
        .occlude()
        .on_hover(move |over, _, cx| hover(&w, check_in, *over, cx));
    let card = if check_in {
        let (shell, w) = (view.shell.clone(), view.id.clone());
        let (down, up, out) = (view.id.clone(), view.id.clone(), view.id.clone());
        card.h(px(53.))
            .on_mouse_down(MouseButton::Left, move |_, _, cx| press(&down, true, cx))
            .on_mouse_up(MouseButton::Left, move |_, _, cx| press(&up, false, cx))
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| press(&out, false, cx))
            .child(
                div()
                    .id("check-in-feedback")
                    .child(motion::probe(&view.id, "check-in-feedback"))
                    .size_full()
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .role(gpui::Role::Button)
                    .focusable()
                    .tab_stop(true)
                    .keyboard_click_on_key_down()
                    .on_focus_visible_paint(bay_widgets::controls::focus_ring(theme.dark))
                    .aria_label("How are you liking Bay? Leave us feedback")
                    .on_click(move |_, _, cx| {
                        leave(&shell, &w, true, true, None, cx);
                    })
                    .child(
                        div()
                            .size(px(37.))
                            .rounded(px(6.))
                            .overflow_hidden()
                            .child(img(crate::import::app_icon()).size(px(37.))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .pl(px(4.))
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(13.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(primary)
                                    .child("How are you liking Bay?"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(3.))
                                    .text_size(px(12.))
                                    .text_color(secondary)
                                    .child("Leave us feedback")
                                    .child(
                                        Icon::new("arrow.up.right")
                                            .size(9.)
                                            .weight(500)
                                            .color(secondary),
                                    ),
                            ),
                    ),
            )
    } else {
        let shell = view.shell.clone();
        let space = shell
            .read(cx)
            .store
            .windows
            .get(&view.id)
            .map(|w| w.space_id.clone());
        let body = "Share anonymous crash reports and usage stats. No sites, searches or typing. Ever. What's Sent";
        let link = body.len() - "What's Sent".len()..body.len();
        let text = gpui::StyledText::new(body).with_highlights([(
            link.clone(),
            gpui::HighlightStyle {
                underline: Some(gpui::UnderlineStyle {
                    thickness: px(1.),
                    color: Some(secondary.into()),
                    wavy: false,
                }),
                ..Default::default()
            },
        )]);
        card.p(px(12.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .child(
                        div()
                            .size(px(30.))
                            .flex_none()
                            .rounded(px(7.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(color(if theme.dark { "#FFFFFF14" } else { "#0000000A" }))
                            .child(
                                Icon::new("stethoscope").size(14.).weight(500).color(color(
                                    if theme.dark { "#FFFFFFCC" } else { "#000000B3" },
                                )),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(primary)
                                    .child("Help fix Bay?"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .line_height(px(15.))
                                    .text_color(secondary)
                                    .child(
                                        gpui::InteractiveText::new("telemetry-details", text)
                                            .on_click(vec![link], move |_, _, cx| {
                                                crate::settings_host::open(
                                                    &shell,
                                                    Some("privacy"),
                                                    space.as_deref(),
                                                    cx,
                                                )
                                            }),
                                    ),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(action(view, theme, false))
                    .child(action(view, theme, true)),
            )
    };
    card.when(s.hovered && !s.leaving, |d| {
        d.child(close(view, theme, check_in))
    })
    .into_any_element()
}
