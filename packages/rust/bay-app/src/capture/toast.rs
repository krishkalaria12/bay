//! A window's toast (components/ui/toasts.ts, split/SplitChrome.tsx SplitToast): a note at the foot of the window that
//! goes after a moment (4 s with an action, 2.6 s without), or stays while it's sticky. A new toast takes the place of
//! the one shown, and waits its own time.

use std::collections::HashMap;
use std::time::Duration;

use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{
    Animation, AnimationExt, AnyElement, App, Context, Role, SharedString, div, ease_out_quint,
    prelude::*, px,
};

use crate::window::BrowserWindow;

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
        }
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

    fn duration(&self) -> Duration {
        let acts = self.reveal.is_some() || self.quote_link.is_some();
        Duration::from_millis(if acts { 4000 } else { 2600 })
    }
}

/// Each window's toast, and the number of the last one shown.
#[derive(Default)]
pub struct Toasts {
    shown: HashMap<String, (u64, Toast)>,
    seq: u64,
}

impl Toasts {
    pub fn describe(&self) -> serde_json::Value {
        self.shown
            .iter()
            .map(|(w, (_, t))| {
                (
                    w.clone(),
                    serde_json::json!({ "title": t.title, "message": t.message }),
                )
            })
            .collect::<serde_json::Map<_, _>>()
            .into()
    }
}

fn hide(cx: &mut App, window_id: &str, id: u64) {
    let toasts = &mut super::state(cx).toasts;
    if toasts
        .shown
        .get(window_id)
        .is_some_and(|(shown, _)| *shown == id)
    {
        toasts.shown.remove(window_id);
        cx.refresh_windows();
    }
}

/// Shows `toast` in the window (showToast), in place of the one shown.
pub fn show(cx: &mut App, window_id: &str, toast: Toast) {
    let toasts = &mut super::state(cx).toasts;
    toasts.seq += 1;
    let id = toasts.seq;
    let (sticky, duration) = (toast.sticky, toast.duration());
    toasts.shown.insert(window_id.to_owned(), (id, toast));
    cx.refresh_windows();
    if sticky {
        return;
    }
    let window = window_id.to_owned();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(duration).await;
        cx.update(|cx| hide(cx, &window, id));
    })
    .detach();
}

/// The window's toast, at its foot.
pub fn toast_layer(
    view: &BrowserWindow,
    theme: &Theme,
    cx: &mut Context<BrowserWindow>,
) -> Option<AnyElement> {
    let (id, toast) = cx
        .try_global::<super::CaptureState>()?
        .toasts
        .shown
        .get(&view.id)?
        .clone();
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
    let action = if let Some(path) = toast.reveal.clone() {
        Some(button("Show in Finder").on_click(move |_, _, cx| {
            use bay_engine::macos::shell::{FileAction, file_action};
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
    let (fill, border) = if theme.dark {
        ("rgba(44,42,43,0.9)", "rgba(255,255,255,0.14)")
    } else {
        ("rgba(255,255,255,0.92)", "rgba(0,0,0,0.1)")
    };
    let card = div()
        .id(SharedString::from(format!("toast-{id}")))
        .max_w(px(420.))
        .px(px(16.))
        .py(px(10.))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(px(14.))
        .bg(color(fill))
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
        .with_animation(
            SharedString::from(format!("toast-in-{id}")),
            Animation::new(Duration::from_millis(320)).with_easing(ease_out_quint()),
            |card, t| card.opacity(t).mt(px(10. * (1. - t))),
        );
    Some(
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(22.))
            .flex()
            .justify_center()
            .child(card)
            .into_any_element(),
    )
}
