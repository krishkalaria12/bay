//! The link preview (components/site/LinkPreviewCard.tsx, linkPreview.ts): a link held with ⇧ for five seconds shows
//! what its page says about itself, with Open, Peek, Copy and Close.

use std::time::Duration;

use bay_runtime::site::TabSite;
use bay_runtime::site::link_preview::{
    CARD_WIDTH, LOADING, PREVIEW_TIMEOUT_MS, UNREACHABLE, card_origin, request, summary_from_answer,
};
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{AnyElement, App, Context, Entity, FontWeight, Role, SharedString, div, prelude::*, px};
use serde_json::Value;

use super::{copy_text, state};
use crate::app::{Shell, update_store};
use crate::capture::toast::{Toast, show};
use crate::window::BrowserWindow;

fn answered(tab_id: &str, generation: u64, summary: String, cx: &mut App) {
    if state(cx).tabs.preview_answered(tab_id, generation, summary) {
        cx.refresh_windows();
    }
}

/// Fetches the link's page for its summary; a page that hasn't answered in eight seconds didn't.
pub fn fetch(tab_id: &str, url: &str, generation: u64, cx: &mut App) {
    let spec = match request(url) {
        Ok(spec) => spec,
        Err(now) => return answered(tab_id, generation, now.to_owned(), cx),
    };
    let (tx, rx) = futures::channel::oneshot::channel::<Option<String>>();
    bay_engine::macos::shell::request(&spec.to_string(), move |answer| {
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
                answered(&id, generation, UNREACHABLE.to_owned(), cx);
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
                show(cx, &window, Toast::new("link", "Copied Link"));
            }
        }
        _ => {}
    }
    cx.refresh_windows();
}

fn action(
    id: &'static str,
    theme: &Theme,
    label: &'static str,
    icon: &'static str,
) -> gpui::Stateful<gpui::Div> {
    let hover = color(&theme.row_hover);
    div()
        .id(id)
        .px(px(8.))
        .py(px(4.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .gap(px(4.))
        .role(Role::Button)
        .hover(move |s| s.bg(hover))
        .child(
            div()
                .size(px(13.))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new(icon)
                        .size(11.)
                        .color(color(&theme.text_secondary)),
                ),
        )
        .child(
            div()
                .text_size(px(12.))
                .line_height(px(15.))
                .text_color(color(&theme.text_primary))
                .child(label),
        )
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
        .unwrap_or_else(|| LOADING.to_owned());
    let buttons = [
        ("preview-open", "Open", "arrow.up.right", "open"),
        ("preview-peek", "Peek", "eye", "peek"),
        ("preview-copy", "Copy", "link", "copy"),
        ("preview-close", "Close", "xmark", "close"),
    ]
    .into_iter()
    .map(|(id, label, icon, act)| {
        let (shell, tab) = (view.shell.clone(), tab_id.to_owned());
        action(id, theme, label, icon).on_click(move |_, _, cx| {
            cx.stop_propagation();
            run(&shell, &tab, act, cx);
        })
    });
    Some(
        div()
            .absolute()
            .left(px(left as f32))
            .top(px(top as f32))
            .w(px(CARD_WIDTH as f32))
            .p(px(12.))
            .rounded(px(12.))
            .bg(color(&theme.panel))
            .border(px(0.5))
            .border_color(color(&theme.panel_border))
            .shadow(vec![gpui::BoxShadow {
                color: gpui::hsla(0., 0., 0., 0.18),
                offset: gpui::point(px(0.), px(6.)),
                blur_radius: px(16.),
                spread_radius: px(0.),
                inset: false,
            }])
            .occlude()
            .child(
                div()
                    .mb(px(6.))
                    .text_size(px(13.))
                    .line_height(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color(&theme.text_primary))
                    .line_clamp(2)
                    .child(SharedString::from(summary)),
            )
            .child(
                div()
                    .mb(px(8.))
                    .text_size(px(11.5))
                    .line_height(px(14.))
                    .text_color(color(&theme.text_secondary))
                    .truncate()
                    .child(SharedString::from(preview.link.url.clone())),
            )
            .child(div().flex().gap(px(6.)).children(buttons))
            .into_any_element(),
    )
}
