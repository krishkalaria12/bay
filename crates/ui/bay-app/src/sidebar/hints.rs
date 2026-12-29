//! Holding the Space shortcut modifier reveals the keys in the Space switcher.
use crate::window::BrowserWindow;
use bay_theme::Theme;
use bay_theme::design::{TextRole, corner};
use bay_widgets::{color, ui::typed};
use gpui::{AnyElement, Context, Modifiers, SharedString, div, prelude::*, px};
use std::{collections::BTreeMap, time::Duration};

#[derive(Default)]
pub(crate) struct Hints {
    ticket: u64,
    held: Option<Modifiers>,
    pub spaces: BTreeMap<String, String>,
}

impl BrowserWindow {
    /// The held modifiers were for another shortcut, such as copying. A digit keeps the hints, for going on to the next.
    pub(crate) fn hint_key(&mut self, key: &str, cx: &mut Context<Self>) {
        if !matches!(key.as_bytes(), [b'0'..=b'9']) {
            self.hint_modifiers(Modifiers::default(), cx);
        }
    }

    pub(crate) fn hint_modifiers(&mut self, held: Modifiers, cx: &mut Context<Self>) {
        let hints = &mut self.sidebar.hints;
        hints.ticket = hints.ticket.wrapping_add(1);
        let ticket = hints.ticket;
        hints.held = None;
        if !hints.spaces.is_empty() {
            hints.spaces.clear();
            cx.notify();
        }
        // Space shortcuts use Control on macOS and Alt on Windows and Linux.
        if !(held.control || held.alt) {
            return;
        }
        cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(350))
                .await;
            let _ = view.update(cx, |this, cx| {
                // Modifiers held over the search field are for editing its text.
                if this.sidebar.hints.ticket == ticket && !this.command_bar.read(cx).is_open(cx) {
                    this.sidebar.hints.held = Some(held);
                    this.refresh_hints(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn refresh_hints(&mut self, cx: &Context<Self>) {
        let hints = &mut self.sidebar.hints;
        let Some(held) = hints.held else { return };
        let b = &self.shell.read(cx).store;
        hints.spaces = crate::menu_bar::space_hint_keys(b, held);
    }
}

/// The shortcut key over a Space's icon.
pub(crate) fn badge(label: &str, size: f32, theme: &Theme) -> AnyElement {
    typed(div(), TextRole::Badge)
        .size(px(size))
        .flex_none()
        .rounded(px(corner::MARK))
        .flex()
        .items_center()
        .justify_center()
        .bg(color(&theme.text_primary))
        .text_color(color(&theme.panel))
        .pointer_events_none()
        .child(SharedString::from(label.to_owned()))
        .into_any_element()
}
