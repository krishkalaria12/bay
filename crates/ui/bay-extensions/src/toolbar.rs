//! The toolbar's extension buttons (components/extensions/ToolbarExtensions.tsx): the pinned actions with their tab's
//! icon, title and badge, and the puzzle piece with the rest, right of the address.

use bay_runtime::extensions::{self as model, Anchor, Extension};
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, App, Bounds, Context, MouseButton, Pixels, SharedString, Window, div, prelude::*,
    px, rgb,
};

use super::{set_anchor, state};
use bay_media::MediaWindow;
use bay_widgets::controls::toolbar_button as button;

/// The window's pinned extensions and whether the puzzle button shows.
fn buttons(view: &impl MediaWindow, cx: &App) -> (Vec<Extension>, bool) {
    let b = bay_host::host(cx).store(cx);
    let shown = super::window_extensions(cx, b, view.window_id());
    let refs: Vec<&Extension> = shown.iter().collect();
    let (pinned, overflow) = model::toolbar_extensions(&refs);
    (pinned.into_iter().cloned().collect(), overflow)
}

/// The room the buttons take beside the address (useToolbarExtensionsWidth, the extensions' part).
pub fn width(view: &impl MediaWindow, cx: &App) -> f32 {
    let (pinned, overflow) = buttons(view, cx);
    model::toolbar_width(
        pinned.len()
            + usize::from(overflow)
            + state(cx).map_or(0, |s| s.host.plugin_count())
            + usize::from(bay_media::has_cast(
                &view.media_host(),
                view.window_id(),
                cx,
            )),
    )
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

/// The buttons, placed `right` from the toolbar's end; None when there are none.
pub fn render<W: MediaWindow>(
    view: &W,
    theme: &Theme,
    tab_id: &str,
    top: f32,
    right: f32,
    cx: &mut Context<W>,
) -> Option<AnyElement> {
    let (pinned, overflow) = buttons(view, cx);
    let plugins = state(cx)?.host.plugin_buttons(view.window_id(), theme);
    if pinned.is_empty()
        && !overflow
        && plugins.is_empty()
        && !bay_media::has_cast(&view.media_host(), view.window_id(), cx)
    {
        return None;
    }
    let cast = bay_media::cast_button(&view.media_host(), view.window_id(), theme, cx);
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
    let mut row = div()
        .absolute()
        .top(px(top))
        .right(px(right))
        .flex()
        .flex_row()
        .children(cast)
        .children(plugins);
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
        let mut b = button(
            SharedString::from(format!("extension:{}", ext.id)),
            theme,
            open,
        )
        .aria_label(SharedString::from(look.title.clone()))
        .tooltip(bay_widgets::tooltip(look.title.clone()))
        .child(anchor_probe(format!("{}|{}", view.window_id(), ext.id)))
        .child(match image {
            Some(image) => gpui::img(image)
                .size(px(16.))
                .when(look.dimmed, |i| i.opacity(0.45))
                .into_any_element(),
            None => Icon::new("puzzlepiece.extension")
                .size(14.)
                .color(color(&theme.icon))
                .into_any_element(),
        })
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            let anchor = super::anchor(&w1, &e1);
            super::activate(&w1, &e1, anchor, tab_state.clone(), cx);
        })
        .on_mouse_down(MouseButton::Right, move |_, _, cx| {
            cx.stop_propagation();
            super::extension_menu(&w2, &e2, cx);
        });
        if let Some(badge) = look.badge {
            b = b.child(
                div()
                    .absolute()
                    .right(px(1.))
                    .bottom(px(3.))
                    .min_w(px(13.))
                    .h(px(11.))
                    .px(px(2.5))
                    .rounded(px(3.))
                    .bg(hex(&badge.fill))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(8.5))
                    .line_height(px(11.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(hex(&badge.text_color))
                    .whitespace_nowrap()
                    .child(SharedString::from(badge.text)),
            );
        }
        row = row.child(b);
    }
    if overflow {
        let w = view.window_id().to_owned();
        row = row.child(
            button(SharedString::from("extensions-menu"), theme, false)
                .aria_label("Extensions")
                .tooltip(bay_widgets::tooltip("Extensions"))
                .child(anchor_probe(format!("{}|*", view.window_id())))
                .child(
                    Icon::new("puzzlepiece.extension")
                        .size(14.)
                        .color(color(&theme.icon)),
                )
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    super::overflow_menu(&w, cx);
                }),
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

/// A "#RRGGBB" colour.
pub fn hex(text: &str) -> gpui::Hsla {
    let n = u32::from_str_radix(
        text.trim_start_matches('#').get(..6).unwrap_or("5F6368"),
        16,
    )
    .unwrap_or(0x5F6368);
    rgb(n).into()
}
