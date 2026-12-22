//! Holding the modifiers of a numbered shortcut reveals its current target without taking focus.
use crate::window::BrowserWindow;
use bay_theme::Theme;
use bay_widgets::color;
use gpui::{AnyElement, Context, Modifiers, SharedString, div, prelude::*, px};
use std::{collections::BTreeMap, time::Duration};

#[derive(Default)]
pub(crate) struct Hints {
    ticket: u64,
    held: Option<Modifiers>,
    pub tabs: BTreeMap<String, String>,
    pub spaces: BTreeMap<String, String>,
}

impl BrowserWindow {
    pub(crate) fn hint_modifiers(&mut self, held: Modifiers, cx: &mut Context<Self>) {
        let hints = &mut self.sidebar.hints;
        hints.ticket = hints.ticket.wrapping_add(1);
        let ticket = hints.ticket;
        hints.held = None;
        if !hints.tabs.is_empty() || !hints.spaces.is_empty() {
            hints.tabs.clear();
            hints.spaces.clear();
            cx.notify();
        }
        if !(held.control || held.platform || held.shift || held.alt) {
            return;
        }
        cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(350))
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.sidebar.hints.ticket == ticket {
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
        let keys = crate::menu_bar::numbered_keys(b, held);
        hints.tabs = bay_runtime::shortcuts::tab_keys(&b.numbered_tabs(&self.id), &keys);
        hints.spaces = b
            .space_order
            .iter()
            .filter_map(|s| {
                keys.get(&format!("switchSpace|{s}"))
                    .map(|key| (s.clone(), key.clone()))
            })
            .collect();
    }
}

pub(crate) fn badge(label: &str, theme: &Theme) -> AnyElement {
    div()
        .size(px(16.))
        .flex_none()
        .rounded(px(5.))
        .flex()
        .items_center()
        .justify_center()
        .bg(color(&theme.text_primary))
        .text_color(color(&theme.panel))
        .text_size(px(11.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .pointer_events_none()
        .child(SharedString::from(label.to_owned()))
        .into_any_element()
}
