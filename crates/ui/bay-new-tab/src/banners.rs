//! New Tab's diagnostics request and default-browser trial check-in.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use bay_runtime::motion::Spring;
use bay_theme::Theme;
use bay_theme::design::{Roles, TextRole, corner, space};
use bay_widgets::ui::{
    Button, ButtonKind, ButtonSize, IconButton, IconButtonSize, Surface, SurfaceRole, icon_tile,
    ink, picture_button, solid_look, text,
};
use bay_widgets::{Icon, motion};
use gpui::{AnyElement, App, Div, Global, MouseButton, SharedString, div, img, prelude::*, px};

use crate::{FOOT, INSET, NewTab, over_page};

/// How wide a banner is.
const WIDTH: f32 = 320.;

#[derive(Clone, Copy, Default)]
struct State {
    hovered: bool,
    pressed: bool,
    leaving: bool,
}
#[derive(Default)]
struct Banners(HashMap<(String, bool), State>);
impl Global for Banners {}

/// Count each tab only once across repaints. No tab identifiers are persisted.
#[derive(Default)]
struct AskTabs(HashSet<String>);
impl Global for AskTabs {}

pub fn ask_shown_tabs(cx: &App) -> usize {
    cx.try_global::<AskTabs>().map_or(0, |shown| shown.0.len())
}

fn state(window: &str, check_in: bool, cx: &mut App) -> State {
    *cx.default_global::<Banners>()
        .0
        .entry((window.to_owned(), check_in))
        .or_default()
}

fn hover(window: &str, hovered: bool, cx: &mut App) {
    cx.default_global::<Banners>()
        .0
        .entry((window.to_owned(), true))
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
    host: &std::rc::Rc<dyn bay_host::AppHost>,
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
    let (host, window) = (host.clone(), window.to_owned());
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
                    host.run_command(&window, "sendFeedback", cx);
                }
            } else if let Some(share) = share {
                host.set_sharing(share, "ask", cx);
            } else {
                host.dismiss_ask(cx);
            }
        });
    })
    .detach();
    cx.refresh_windows();
}

fn close(view: &NewTab, roles: &Roles, check_in: bool) -> IconButton {
    let (host, window) = (view.host.clone(), view.id.to_owned());
    let id = if check_in {
        "check-in-dismiss"
    } else {
        "telemetry-dismiss"
    };
    IconButton::new(id, "xmark", "Dismiss", roles)
        .size(IconButtonSize::Small)
        .on_click(move |_, _, cx| leave(&host, &window, check_in, false, None, cx))
}

/// Asks how Bay is going. All of it but the close button opens feedback.
fn check_in_body(view: &NewTab, roles: &Roles) -> Div {
    const PICTURE: f32 = 37.;
    let window = || view.id.to_owned();
    let (over, down, up, out) = (window(), window(), window(), window());
    let words = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(space::HAIR))
        .child(text(TextRole::Label, roles.text, "How are you liking Bay?").truncate())
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::TIGHT))
                .child(text(
                    TextRole::Support,
                    roles.text_second,
                    "Leave us feedback",
                ))
                .child(
                    Icon::new("arrow.up.right")
                        .size(9.)
                        .weight(500)
                        .color(ink(roles.text_second)),
                ),
        );
    let feedback = div()
        .id("check-in-feedback")
        .child(motion::probe(view.id, "check-in-feedback"))
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(space::ITEM))
        .rounded(px(corner::CONTROL))
        .on_hover(move |hovered, _, cx| hover(&over, *hovered, cx))
        .on_mouse_down(MouseButton::Left, move |_, _, cx| press(&down, true, cx))
        .on_mouse_up(MouseButton::Left, move |_, _, cx| press(&up, false, cx))
        .on_mouse_up_out(MouseButton::Left, move |_, _, cx| press(&out, false, cx))
        .child(
            img(bay_parts::import::app_icon())
                .flex_none()
                .size(px(PICTURE)),
        )
        .child(words);
    let (host, window) = (view.host.clone(), window());
    div()
        .p(px(space::SMALL))
        .flex()
        .items_center()
        .gap(px(space::TIGHT))
        .child(picture_button(
            feedback,
            "How are you liking Bay? Leave us feedback",
            corner::CONTROL,
            roles,
            move |_, _, cx| leave(&host, &window, true, true, None, cx),
        ))
        .child(close(view, roles, true))
}

/// Asks whether Bay may send crash reports and usage. Neither answer stands out.
fn telemetry_body(view: &NewTab, roles: &Roles) -> Div {
    let answer = |id: &'static str, title: &'static str, share: bool| {
        let (host, window) = (view.host.clone(), view.id.to_owned());
        Button::new(id, title, roles)
            .size(ButtonSize::Small)
            .on_click(move |_, _, cx| leave(&host, &window, false, false, Some(share), cx))
    };
    let host = view.host.clone();
    let sent = Button::new("telemetry-details", "What\u{2019}s Sent", roles)
        .kind(ButtonKind::Plain)
        .size(ButtonSize::Small)
        .on_click(move |_, _, cx| host.whats_sent(cx));
    let words = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(space::HAIR))
        .child(
            text(TextRole::Label, roles.text, "Help fix Bay?").pr(px(IconButtonSize::Small.side())),
        )
        .child(text(
            TextRole::Support,
            roles.text_second,
            "Share anonymous crash reports and usage stats. You can turn off the separate daily count in Settings.",
        ));
    div()
        .p(px(space::ROW))
        .flex()
        .flex_col()
        .gap(px(space::ROW))
        .child(
            div()
                .flex()
                .gap(px(space::ITEM))
                .child(icon_tile(roles, "stethoscope"))
                .child(words),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::SMALL))
                .child(sent)
                .child(div().flex_1())
                .child(answer("telemetry-not-now", "Not Now", false))
                .child(answer("telemetry-share", "Share", true)),
        )
        .child(
            div()
                .absolute()
                .top(px(space::SMALL))
                .right(px(space::SMALL))
                .child(close(view, roles, false)),
        )
}

pub fn render(view: &NewTab, theme: &Theme, check_in: bool, cx: &mut App) -> AnyElement {
    if !check_in
        && ask_shown_tabs(cx) < 1000
        && let Some(tab) = view.host.store(cx).active_tab_id(view.id, None)
    {
        cx.default_global::<AskTabs>().0.insert(tab);
    }
    let s = state(view.id, check_in, cx);
    let id = if check_in { "check-in" } else { "telemetry" };
    let opacity = motion::timing(
        view.id,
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
    let scale = motion::spring(
        view.id,
        &format!("{id}-scale"),
        1.,
        target,
        Spring::response(0.2, 0.5),
        cx,
    );
    let scale = if s.leaving {
        motion::timing(
            view.id,
            &format!("{id}-leave-scale"),
            f64::from(scale),
            0.98,
            (0.22, 0., motion::QUAD_OUT),
            cx,
        )
    } else {
        scale
    };
    let look = solid_look(SurfaceRole::Toast, theme);
    let body = if check_in {
        check_in_body(view, &look.roles)
    } else {
        telemetry_body(view, &look.roles)
    };
    div()
        .child(motion::probe(view.id, id))
        .id(SharedString::from(format!("new-tab-{id}")))
        .absolute()
        .right(px(INSET))
        .bottom(px(FOOT))
        .w(px(WIDTH))
        .when(s.leaving, |d| d.pointer_events_none())
        .scale(scale)
        .child(
            Surface::new("banner-surface", &look)
                .shown(opacity)
                .child(over_page(body)),
        )
        .into_any_element()
}
