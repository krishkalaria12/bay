//! The toolbar's extension buttons (components/extensions/ToolbarExtensions.tsx): the pinned actions with their tab's
//! icon, title and badge, and the puzzle piece with the rest, right of the address.

use bay_runtime::extensions::{self as model, Anchor, Extension};
use bay_runtime::layout::toolbar::BUTTON;
use bay_theme::design::{Roles, TextRole, corner};
use bay_widgets::Icon;
use bay_widgets::ui::{IconButton, ink, picture_button, typed};
use gpui::{
    AnyElement, App, Bounds, Context, MouseButton, Pixels, SharedString, Window, div, prelude::*,
    px, rgb,
};

use super::{set_anchor, state};
use bay_media::MediaWindow;

/// The symbol of an extension with no icon of its own, and of the menu with the rest.
const PUZZLE: &str = "puzzlepiece.extension";

/// The window's pinned extensions and whether the puzzle button shows.
fn buttons(view: &impl MediaWindow, cx: &App) -> (Vec<Extension>, bool) {
    let b = bay_host::host(cx).store(cx);
    let shown = super::window_extensions(cx, b, view.window_id());
    let refs: Vec<&Extension> = shown.iter().collect();
    let (pinned, overflow) = model::toolbar_extensions(&refs);
    (pinned.into_iter().cloned().collect(), overflow)
}

/// How many buttons there are beside the address: the cast, the plugins' and the extensions'.
pub fn count(view: &impl MediaWindow, cx: &App) -> usize {
    let Some(s) = state(cx) else { return 0 };
    let (pinned, overflow) = buttons(view, cx);
    let cast = bay_media::has_cast(&view.media_host(), view.window_id(), cx);
    usize::from(cast) + s.host.plugin_count() + pinned.len() + usize::from(overflow)
}

/// Records a button's frame in its window as it's painted: a popup opens under it.
pub fn anchor_probe(key: String) -> impl IntoElement {
    gpui::canvas(
        move |bounds: Bounds<Pixels>, _: &mut Window, _: &mut App| {
            set_anchor(
                key,
                Anchor {
                    x: f32::from(bounds.origin.x),
                    y: f32::from(bounds.origin.y),
                    width: f32::from(bounds.size.width),
                    height: f32::from(bounds.size.height),
                },
            )
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
}

/// The first `count` of the buttons in a row, on what `r` reads on; None when there are none.
pub fn render<W: MediaWindow>(
    view: &W,
    r: &Roles,
    tab_id: &str,
    count: usize,
    cx: &mut Context<W>,
) -> Option<AnyElement> {
    if count == 0 {
        return None;
    }
    let cast = bay_media::cast_button(&view.media_host(), view.window_id(), r, cx);
    let mut left = count - usize::from(cast.is_some());
    let mut plugins = state(cx)?.host.plugin_buttons(view.window_id(), r);
    plugins.truncate(left);
    left -= plugins.len();
    let (mut pinned, overflow) = buttons(view, cx);
    let overflow = overflow && left > pinned.len();
    pinned.truncate(left);
    let s = state(cx)?;
    let browser_id = s.host.browser_id(tab_id, cx);
    let fetched = (browser_id != 0)
        .then(|| s.actions.get(&browser_id))
        .flatten();
    let popup = s
        .popup
        .as_ref()
        .filter(|p| p.window_id == view.window_id())
        .map(|p| p.extension_id.clone());
    let mut held_now = Vec::new();
    let mut row = div().flex().children(cast).children(plugins);
    for ext in &pinned {
        let key = (view.window_id().to_owned(), ext.id.clone());
        let state = model::shown_state(fetched, s.held.get(&key), &ext.id).cloned();
        if fetched.is_some() {
            held_now.push((key, state.clone()));
        }
        let look = model::button_look(ext, state.as_ref());
        let image = look.icon.as_deref().and_then(super::icon);
        let open = popup.as_deref() == Some(ext.id.as_str());
        let tab_state = fetched.and_then(|f| f.get(&ext.id)).cloned();
        let (w1, w2, e1, e2) = (
            view.window_id().to_owned(),
            view.window_id().to_owned(),
            ext.id.clone(),
            ext.clone(),
        );
        let (rest, lit) = (r.control, r.control_pressed);
        let frame = div()
            .id(SharedString::from(format!("extension:{}", ext.id)))
            .relative()
            .size(px(BUTTON))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(corner::CONTROL))
            .aria_expanded(open)
            .when(open, |b| b.bg(ink(lit)))
            .hover(move |b| b.bg(ink(if open { lit } else { rest })))
            .active(move |b| b.bg(ink(lit)))
            .tooltip(bay_widgets::tooltip(look.title.clone()))
            .child(anchor_probe(format!("{}|{}", view.window_id(), ext.id)))
            .child(match image {
                Some(image) => gpui::img(image)
                    .size(px(16.))
                    .when(look.dimmed, |i| i.opacity(0.45))
                    .into_any_element(),
                None => Icon::new(PUZZLE)
                    .size(14.)
                    .color(ink(r.icon))
                    .into_any_element(),
            })
            .children(
                look.badge
                    .map(|badge| badge_mark(badge.text, hex(&badge.fill), hex(&badge.text_color))),
            );
        let press = move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
            cx.stop_propagation();
            let anchor = super::anchor(&w1, &e1);
            super::activate(&w1, &e1, anchor, tab_state.clone(), cx);
        };
        let b = picture_button(frame, look.title, corner::CONTROL, r, press).on_mouse_down(
            MouseButton::Right,
            move |_, _, cx| {
                cx.stop_propagation();
                super::extension_menu(&w2, &e2, cx);
            },
        );
        row = row.child(b);
    }
    if overflow {
        let w = view.window_id().to_owned();
        let menu = IconButton::new("extensions-menu", PUZZLE, "Extensions", r).on_click(
            move |_, _, cx| {
                cx.stop_propagation();
                super::overflow_menu(&w, cx);
            },
        );
        row = row.child(
            div()
                .relative()
                .child(anchor_probe(format!("{}|*", view.window_id())))
                .child(menu),
        );
    }
    // What the buttons show is kept for the tab's next answer.
    if !held_now.is_empty() {
        cx.defer(move |cx| {
            super::with(cx, |s| {
                for (key, state) in held_now {
                    match state {
                        Some(state) => s.held.insert(key, state),
                        None => s.held.remove(&key),
                    };
                }
            });
        });
    }
    Some(row.into_any_element())
}

/// The count or word an extension puts over its button's corner, in its own colors.
fn badge_mark(text: String, fill: gpui::Hsla, words: gpui::Hsla) -> impl IntoElement {
    typed(div(), TextRole::Badge)
        .absolute()
        .right_0()
        .bottom_0()
        .min_w(px(TextRole::Badge.line()))
        .h(px(TextRole::Badge.line()))
        .px(px(3.))
        .rounded(px(corner::MARK))
        .bg(fill)
        .flex()
        .items_center()
        .justify_center()
        .text_color(words)
        .whitespace_nowrap()
        .child(SharedString::from(text))
}

/// An extension's button as Site Controls' tile draws it: its look on the tab, and that tab's state for its click.
pub fn look(
    ext: &Extension,
    browser_id: i64,
    cx: &App,
) -> (model::ButtonLook, Option<model::ActionState>) {
    let tab_state = state(cx)
        .filter(|_| browser_id != 0)
        .and_then(|s| s.actions.get(&browser_id))
        .and_then(|a| a.get(&ext.id))
        .cloned();
    (model::button_look(ext, tab_state.as_ref()), tab_state)
}

/// A "#RRGGBB" color.
pub fn hex(text: &str) -> gpui::Hsla {
    let n = u32::from_str_radix(
        text.trim_start_matches('#').get(..6).unwrap_or("5F6368"),
        16,
    )
    .unwrap_or(0x5F6368);
    rgb(n).into()
}
