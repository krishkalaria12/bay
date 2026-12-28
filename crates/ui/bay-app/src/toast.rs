//! A window's toast, shared by every feature: a note at the
//! foot of the window that goes after a moment (4 s with an action, 2.6 s without), or stays while it's sticky. A new
//! toast takes the place of the one shown, and waits its own time.

use std::collections::HashMap;
use std::time::Duration;

use bay_runtime::overlay_motion::ToastMotion;
use bay_theme::Theme;
use bay_theme::design::{TextRole, space};
use bay_widgets::Icon;
use bay_widgets::a11y::spoken;
use bay_widgets::ui::{Button, ButtonSize, Surface, SurfaceRole, ink, solid_look, text};
use gpui::{AnyElement, App, Context, Global, SharedString, div, prelude::*, px};

use crate::window::BrowserWindow;

pub use bay_host::Toast;

#[derive(Clone)]
struct ShownToast {
    id: u64,
    toast: Toast,
    motion: ToastMotion,
}

/// Each window's toast, and the number of the last one shown.
#[derive(Default)]
struct Toasts {
    shown: HashMap<String, ShownToast>,
    seq: u64,
}

impl Global for Toasts {}

fn toasts(cx: &mut App) -> &mut Toasts {
    cx.default_global::<Toasts>()
}

pub fn follow(b: &bay_state::Browser, cx: &mut App) {
    if !cx.has_global::<Toasts>() {
        return;
    }
    toasts(cx).shown.retain(|w, shown| {
        if let Some(id) = shown
            .toast
            .key
            .as_deref()
            .and_then(|k| k.strip_prefix("tidy-tabs:"))
            && bay_runtime::tidy_tabs::latest_edit(b, w) != Some(id)
        {
            shown.toast.action = None;
        }
        b.windows.contains_key(w)
    });
}

/// What the dev harness reads: each window's toast.
pub fn describe(cx: &App) -> serde_json::Value {
    let Some(toasts) = cx.try_global::<Toasts>() else {
        return serde_json::json!({});
    };
    toasts
        .shown
        .iter()
        .map(|(w, shown)| {
            let t = &shown.toast;
            (
                w.clone(),
                serde_json::json!({
                    "title": t.title,
                    "message": t.message,
                    "action": t.action.as_ref().map(|a| &a.title),
                    "progress": shown.motion.value(crate::motion::now(), cx.reduce_motion()),
                }),
            )
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
}

fn hide(cx: &mut App, window_id: &str, id: u64) {
    let toasts = toasts(cx);
    if toasts
        .shown
        .get(window_id)
        .is_some_and(|shown| shown.id == id)
    {
        toasts.shown.remove(window_id);
        cx.refresh_windows();
    }
}

/// Whether the window's toast still comes or goes: the window draws every frame until it lands.
pub fn moving(window_id: &str, cx: &App) -> bool {
    cx.try_global::<Toasts>()
        .and_then(|toasts| toasts.shown.get(window_id))
        .is_some_and(|shown| {
            shown
                .motion
                .moving(crate::motion::now(), cx.reduce_motion())
        })
}

/// Takes a dismissed toast away once it has faded.
fn hide_when_gone(cx: &mut App, window_id: &str, id: u64) {
    let window = window_id.to_owned();
    let fade = if cx.reduce_motion() {
        Duration::ZERO
    } else {
        Duration::from_secs_f64(ToastMotion::LEAVE)
    };
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(fade).await;
            let done = cx.update(|cx| {
                let (now, reduced) = (crate::motion::now(), cx.reduce_motion());
                let shown = toasts(cx).shown.get(&window).filter(|shown| shown.id == id);
                let done = shown.is_none_or(|shown| shown.motion.gone(now, reduced));
                if done {
                    hide(cx, &window, id);
                }
                done
            });
            if done {
                break;
            }
        }
    })
    .detach();
}

fn dismiss(cx: &mut App, window_id: &str, id: u64) {
    let now = crate::motion::now();
    let reduced = cx.reduce_motion();
    if let Some(shown) = toasts(cx)
        .shown
        .get_mut(window_id)
        .filter(|shown| shown.id == id)
    {
        shown.motion.dismiss(now, reduced);
        hide_when_gone(cx, window_id, id);
        cx.refresh_windows();
    }
}

/// Removes only the keyed toast, leaving a newer unrelated note in place.
pub fn hide_key(cx: &mut App, window_id: &str, key: &str) {
    let id = toasts(cx)
        .shown
        .get(window_id)
        .filter(|shown| shown.toast.key.as_deref() == Some(key))
        .map(|shown| shown.id);
    if let Some(id) = id {
        dismiss(cx, window_id, id);
    }
}

/// Shows `toast` in the window (showToast), in place of the one shown.
pub fn show(cx: &mut App, window_id: &str, toast: Toast) {
    let toasts = toasts(cx);
    let before = toasts
        .shown
        .get(window_id)
        .filter(|shown| shown.toast.key.is_some() && shown.toast.key == toast.key)
        .map(|shown| (shown.id, shown.toast.sticky, shown.motion));
    let id = before.map_or_else(
        || {
            toasts.seq += 1;
            toasts.seq
        },
        |(id, _, _)| id,
    );
    let (sticky, duration) = (toast.sticky, toast.duration());
    let motion = before.map_or_else(
        || ToastMotion::new(crate::motion::now()),
        |(_, _, motion)| motion,
    );
    toasts
        .shown
        .insert(window_id.to_owned(), ShownToast { id, toast, motion });
    cx.refresh_windows();
    // One already going away keeps its time.
    if sticky || before.is_some_and(|(_, sticky, _)| !sticky) {
        return;
    }
    let window = window_id.to_owned();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(duration).await;
        cx.update(|cx| dismiss(cx, &window, id));
    })
    .detach();
}

/// Presses the button of the window's toast, as a click on it does; whether it has one.
pub fn press_action(cx: &mut App, window_id: &str) -> bool {
    let shown = toasts(cx).shown.get(window_id).cloned();
    let Some((id, action)) = shown.and_then(|shown| Some((shown.id, shown.toast.action?))) else {
        return false;
    };
    hide(cx, window_id, id);
    (action.run)(cx);
    true
}

/// The window's toast, at its foot.
pub fn toast_layer(
    view: &BrowserWindow,
    theme: &Theme,
    cx: &mut Context<BrowserWindow>,
) -> Option<AnyElement> {
    let shown = cx.try_global::<Toasts>()?.shown.get(&view.id)?.clone();
    let (id, toast) = (shown.id, shown.toast);
    let progress = shown.motion.value(crate::motion::now(), cx.reduce_motion()) as f32;
    let window_id = view.id.clone();
    let look = solid_look(SurfaceRole::Toast, theme);
    let r = &look.roles;
    let button =
        |label: &'static str| Button::new("toast-action", label, r).size(ButtonSize::Small);
    let action = if let Some(action) = toast.action.clone() {
        Some(
            Button::new("toast-action", action.title, r)
                .size(ButtonSize::Small)
                .on_click(move |_, _, cx| {
                    press_action(cx, &window_id);
                }),
        )
    } else if let Some(path) = toast.reveal.clone() {
        Some(
            button(bay_runtime::downloads::show_file_title()).on_click(move |_, _, cx| {
                use crate::platform::files::FileAction;
                use crate::platform::files::file_action;
                file_action(FileAction::Reveal, &path);
                hide(cx, &window_id, id);
            }),
        )
    } else {
        let shell = view.shell.clone();
        toast.quote_link.clone().map(|tab| {
            button("Copy Quote Link").on_click(move |_, _, cx| {
                hide(cx, &window_id, id);
                crate::site::copy_link_to_selection(&shell, &tab, cx);
            })
        })
    };
    let secondary = toast.secondary.clone().map(|action| {
        let window = view.id.clone();
        Button::new("toast-secondary", action.title, r)
            .size(ButtonSize::Small)
            .on_click(move |_, _, cx| {
                hide(cx, &window, id);
                (action.run)(cx);
            })
    });
    let said = match &toast.message {
        Some(message) => format!("{}, {message}", toast.title),
        None => toast.title.to_string(),
    };
    let mut words =
        div()
            .flex_1()
            .min_w_0()
            .child(text(TextRole::Label, r.text, toast.title.clone()));
    if let Some(message) = toast.message.clone() {
        words = words.child(text(TextRole::Support, r.text_second, message));
    }
    let card = spoken(div().id(SharedString::from(format!("toast-{id}"))), said)
        .max_w(px(420.))
        .when(action.is_some(), |c| c.occlude())
        .mt(px(space::ITEM * (1. - progress)))
        .child(
            Surface::new("toast-surface", &look)
                .shown(progress.clamp(0., 1.))
                .child(
                    div()
                        .px(px(space::ROW))
                        .py(px(space::ITEM))
                        .flex()
                        .items_center()
                        .gap(px(space::ITEM))
                        .child(
                            Icon::new(toast.icon)
                                .size(TextRole::PanelTitle.size())
                                .color(ink(r.icon)),
                        )
                        .child(words)
                        .children(action)
                        .children(secondary),
                ),
        );
    Some(
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(22.))
            .flex()
            .justify_center()
            .when(
                toast.action.is_none() && toast.reveal.is_none() && toast.quote_link.is_none(),
                |d| d.pointer_events_none(),
            )
            .child(card)
            .into_any_element(),
    )
}
