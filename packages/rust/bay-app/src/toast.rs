//! A window's toast (components/ui/toasts.ts, split/SplitChrome.tsx SplitToast), shared by every feature: a note at the
//! foot of the window that goes after a moment (4 s with an action, 2.6 s without), or stays while it's sticky. A new
//! toast takes the place of the one shown, and waits its own time.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use bay_runtime::overlay_motion::ToastMotion;
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{AnyElement, App, Context, Global, Role, SharedString, div, prelude::*, px};

use crate::window::BrowserWindow;

/// A toast's own button: its title and what it runs.
#[derive(Clone)]
pub struct ToastAction {
    title: &'static str,
    run: Rc<dyn Fn(&mut App)>,
}

impl std::fmt::Debug for ToastAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.title)
    }
}

impl PartialEq for ToastAction {
    fn eq(&self, other: &Self) -> bool {
        self.title == other.title && Rc::ptr_eq(&self.run, &other.run)
    }
}

/// A toast to show.
#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub icon: &'static str,
    pub title: String,
    pub message: Option<String>,
    pub sticky: bool,
    /// A file its action shows in Finder.
    pub reveal: Option<String>,
    /// The tab whose selection its Copy Quote Link copies a link to.
    pub quote_link: Option<String>,
    pub action: Option<ToastAction>,
    /// A toast that changes in place: one with the same key keeps its entrance, and can be taken away by it.
    pub key: Option<String>,
    /// How long it stays, when not the usual time.
    pub stays: Option<Duration>,
}

impl Toast {
    pub fn new(icon: &'static str, title: impl Into<String>) -> Self {
        Self {
            icon,
            title: title.into(),
            message: None,
            sticky: false,
            reveal: None,
            quote_link: None,
            action: None,
            key: None,
            stays: None,
        }
    }

    /// A toast with the icon React's shows when it names none (SplitToast).
    pub fn plain(title: impl Into<String>) -> Self {
        Self::new("rectangle.split.3x1", title)
    }

    pub fn message(mut self, message: impl Into<String>) -> Self {
        self.message = Some(message.into());
        self
    }

    pub fn sticky(mut self) -> Self {
        self.sticky = true;
        self
    }

    pub fn reveal(mut self, path: String) -> Self {
        self.reveal = Some(path);
        self
    }

    pub fn quote_link(mut self, tab_id: &str) -> Self {
        self.quote_link = Some(tab_id.to_owned());
        self
    }

    /// A button that runs `run` and takes the toast away.
    pub fn action(mut self, title: &'static str, run: impl Fn(&mut App) + 'static) -> Self {
        self.action = Some(ToastAction {
            title,
            run: Rc::new(run),
        });
        self
    }

    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn stays_ms(mut self, ms: u64) -> Self {
        self.stays = Some(Duration::from_millis(ms));
        self
    }

    fn duration(&self) -> Duration {
        if let Some(stays) = self.stays {
            return stays;
        }
        let acts = self.reveal.is_some() || self.quote_link.is_some() || self.action.is_some();
        Duration::from_millis(if acts { 4000 } else { 2600 })
    }
}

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
                    "action": t.action.as_ref().map(|a| a.title),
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

fn tick(cx: &mut App, window_id: &str, id: u64) {
    let window = window_id.to_owned();
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
            let moving = cx.update(|cx| {
                let now = crate::motion::now();
                let reduced = cx.reduce_motion();
                let Some(shown) = toasts(cx).shown.get(&window).filter(|shown| shown.id == id)
                else {
                    return false;
                };
                let gone = shown.motion.gone(now, reduced);
                let moving = shown.motion.moving(now, reduced);
                if gone {
                    hide(cx, &window, id);
                }
                cx.refresh_windows();
                moving
            });
            if !moving {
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
        tick(cx, window_id, id);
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
    tick(cx, window_id, id);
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
    let button = |label: &'static str| {
        div()
            .id("toast-action")
            .flex_none()
            .h(px(24.))
            .px(px(10.))
            .flex()
            .items_center()
            .rounded(px(7.))
            .bg(color(&theme.url_pill))
            .hover(|b| b.bg(color(&theme.toolbar_hover)))
            .active(|b| b.bg(color(&theme.toolbar_pressed)))
            .role(Role::Button)
            .text_size(px(12.))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(color(&theme.text_primary))
            .child(label)
    };
    let action = if let Some(action) = toast.action.clone() {
        Some(button(action.title).on_click(move |_, _, cx| {
            press_action(cx, &window_id);
        }))
    } else if let Some(path) = toast.reveal.clone() {
        Some(button("Show in Finder").on_click(move |_, _, cx| {
            use crate::platform::files::FileAction;
            use crate::platform::files::file_action;
            file_action(FileAction::Reveal, &path);
            hide(cx, &window_id, id);
        }))
    } else {
        let shell = view.shell.clone();
        toast.quote_link.clone().map(|tab| {
            button("Copy Quote Link").on_click(move |_, _, cx| {
                hide(cx, &window_id, id);
                crate::site::copy_link_to_selection(&shell, &tab, cx);
            })
        })
    };
    let border = if theme.dark {
        "rgba(255,255,255,0.14)"
    } else {
        "rgba(0,0,0,0.1)"
    };
    let card = gpui::visual_effect(gpui::VisualEffectMaterial::HudWindow)
        .blending(gpui::VisualEffectBlending::WithinWindow)
        .state(gpui::VisualEffectState::Active)
        .id(SharedString::from(format!("toast-{id}")))
        .max_w(px(420.))
        .line_height(gpui::relative(1.2))
        .px(px(16.))
        .py(px(10.))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(px(14.))
        .bg(color(if cfg!(target_os = "macos") {
            if theme.dark {
                "rgba(44,42,43,0.9)"
            } else {
                "rgba(255,255,255,0.92)"
            }
        } else if theme.dark {
            "#2C2A2B"
        } else {
            "#FFFFFF"
        }))
        .border(px(0.5))
        .border_color(color(border))
        .shadow(vec![gpui::BoxShadow {
            color: gpui::hsla(0., 0., 0., if theme.dark { 0.4 } else { 0.14 }),
            offset: gpui::point(px(0.), px(6.)),
            blur_radius: px(16.),
            spread_radius: px(0.),
            inset: false,
        }])
        .role(Role::Status)
        .aria_label(SharedString::from(toast.title.clone()))
        .when(action.is_some(), |c| c.occlude())
        .child(
            div()
                .size(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(toast.icon).size(15.).color(color(&theme.icon))),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(color(&theme.text_primary))
                        .child(SharedString::from(toast.title.clone())),
                )
                .children(toast.message.clone().map(|m| {
                    div()
                        .mt(px(1.))
                        .text_size(px(12.))
                        .text_color(color(&theme.text_secondary))
                        .child(SharedString::from(m))
                })),
        )
        .children(action)
        .opacity(progress.clamp(0., 1.))
        .scale(0.96 + 0.04 * progress)
        .mt(px(10. * (1. - progress)));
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
