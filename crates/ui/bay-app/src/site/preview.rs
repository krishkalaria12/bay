//! The link preview: a link held with ⇧ for five seconds shows
//! what its page says about itself, with Open, Peek, Copy and Close.

use std::time::Duration;

use bay_core::input::url::{host_of, url_for_display};
use bay_runtime::site::TabSite;
use bay_runtime::site::link_preview::{
    CARD_WIDTH, LOADING, PREVIEW_TIMEOUT_MS, Summary, UNREACHABLE, card_origin, request,
    summary_from_answer,
};
use bay_theme::Theme;
use bay_theme::design::TextRole;
use bay_widgets::ui::{Button, ButtonKind, Popover, Question, Side, SurfaceRole, solid_look, text};
use gpui::{AnyElement, App, Context, Entity, prelude::*};
use serde_json::Value;

use super::{copy_text, state};
use crate::app::{Shell, update_store};
use crate::toast::{Toast, show};
use crate::window::BrowserWindow;

fn answered(tab_id: &str, generation: u64, summary: Summary, cx: &mut App) {
    if state(cx).tabs.preview_answered(tab_id, generation, summary) {
        cx.refresh_windows();
    }
}

/// Fetches the link's page for its summary; a page that hasn't answered in eight seconds didn't.
pub fn fetch(tab_id: &str, url: &str, generation: u64, cx: &mut App) {
    let spec = match request(url) {
        Ok(spec) => spec,
        Err(now) => return answered(tab_id, generation, Summary::note(now), cx),
    };
    let (tx, rx) = futures::channel::oneshot::channel::<Option<String>>();
    crate::platform::net::request(&spec.to_string(), move |answer| {
        let _ = tx.send(answer);
    });
    let id = tab_id.to_owned();
    super::when_answered(rx, cx, move |answer, cx| {
        let answer = answer
            .flatten()
            .and_then(|a| serde_json::from_str::<Value>(&a).ok());
        answered(&id, generation, summary_from_answer(answer.as_ref()), cx);
    });
    let id = tab_id.to_owned();
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(Duration::from_millis(PREVIEW_TIMEOUT_MS))
            .await;
        cx.update(|cx| {
            let waiting = super::tab(&id, cx)
                .preview
                .is_some_and(|p| p.generation == generation && p.summary.is_none());
            if waiting {
                answered(&id, generation, Summary::note(UNREACHABLE), cx);
            }
        });
    })
    .detach();
}

/// A card button pressed: "open" loads the link in the tab, "peek" opens it over the page, "copy" copies it and
/// "close" puts the card away.
pub fn run(shell: &Entity<Shell>, tab_id: &str, action: &str, cx: &mut App) {
    let Some(url) = super::tab(tab_id, cx).preview.map(|p| p.link.url) else {
        return;
    };
    state(cx).tabs.clear_preview(tab_id);
    let id = tab_id.to_owned();
    match action {
        "open" => update_store(shell, cx, |b| b.navigate(&id, &url, true)),
        "peek" => update_store(shell, cx, |b| {
            b.open_peek(&id, &url, None, None);
        }),
        "copy" => {
            copy_text(&url, cx);
            if let Some(window) = shell
                .read(cx)
                .store
                .tabs
                .get(tab_id)
                .map(|t| t.window_id.clone())
            {
                show(cx, &window, Toast::new("link", "Copied link"));
            }
        }
        _ => {}
    }
    cx.refresh_windows();
}

/// The card beside the held link.
pub fn card(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    site: &TabSite,
    zoom: f64,
    area: (f64, f64),
    _cx: &mut Context<BrowserWindow>,
) -> Option<AnyElement> {
    let preview = site.preview.clone()?;
    if area.0 <= 0. {
        return None;
    }
    let (left, top) = card_origin(preview.link.rect, zoom, area);
    let summary = preview
        .summary
        .clone()
        .unwrap_or_else(|| Summary::note(LOADING));
    let look = solid_look(SurfaceRole::Popover, theme);
    let r = &look.roles;
    let press = |action: &'static str| {
        let (shell, tab) = (view.shell.clone(), tab_id.to_owned());
        move |_: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut App| {
            cx.stop_propagation();
            run(&shell, &tab, action, cx);
        }
    };
    let url = &preview.link.url;
    let title = if summary.title.is_empty() {
        host_of(url)
    } else {
        summary.title
    };
    let question = Question::new(title, &look)
        .message(summary.text)
        .detail(text(TextRole::Support, r.text_second, url_for_display(url)).line_clamp(2))
        .answer(Button::new("preview-copy", "Copy Link", r).on_click(press("copy")))
        .answer(Button::new("preview-peek", "Peek", r).on_click(press("peek")))
        .answer(
            Button::new("preview-open", "Open", r)
                .kind(ButtonKind::Main)
                .on_click(press("open")),
        )
        .on_close(press("close"));
    let side = Side::Left(left as f32);
    Some(
        Popover::new("link-preview", "Link preview", &look, side, top as f32)
            .width(CARD_WIDTH as f32)
            .child(question)
            .into_any_element(),
    )
}
