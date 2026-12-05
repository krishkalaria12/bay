//! Media's small parts: the buttons and popover frame its views share (ui/primitives.tsx IconButton,
//! toolbar/buttons.tsx PromptButton and Popover), and the frames of the parts a pointer maps onto (a seek bar's, the
//! +N button's), kept as they were last laid out.

use std::cell::RefCell;
use std::collections::HashMap;

use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, Div, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    Stateful, StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px, rgba,
};

thread_local! {
    /// Frames in window points (x, y, width, height), by part key.
    static FRAMES: RefCell<HashMap<String, (f32, f32, f32, f32)>> = RefCell::new(HashMap::new());
}

/// The frame a part had when it was last laid out.
pub fn frame(key: &str) -> Option<(f32, f32, f32, f32)> {
    FRAMES.with_borrow(|f| f.get(key).copied())
}

/// An element that keeps its parent's frame under `key` (absolute over it, taking no clicks).
pub fn keep_frame(key: String) -> impl IntoElement {
    gpui::canvas(
        move |bounds, _, _| {
            let f = (
                f32::from(bounds.origin.x),
                f32::from(bounds.origin.y),
                f32::from(bounds.size.width),
                f32::from(bounds.size.height),
            );
            FRAMES.with_borrow_mut(|frames| frames.insert(key, f));
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

/// A symbol button: the toolbar's hover and press behind it.
pub fn icon_button(
    id: impl Into<SharedString>,
    symbol: &str,
    size: f32,
    side: f32,
    radius: f32,
    tooltip: &str,
    theme: &Theme,
) -> Stateful<Div> {
    div()
        .id(gpui::ElementId::Name(id.into()))
        .size(px(side))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(radius))
        .hover(|b| b.bg(color(&theme.toolbar_hover)))
        .active(|b| b.bg(color(&theme.toolbar_pressed)))
        .role(gpui::Role::Button)
        .aria_label(SharedString::from(tooltip.to_owned()))
        .tooltip(bay_widgets::tooltip(tooltip.to_owned()))
        .child(Icon::new(symbol).size(size).color(color(&theme.icon)))
}

/// A prompt's button (PromptButton): the go colour when primary, a quiet fill otherwise.
pub fn prompt_button(
    id: impl Into<SharedString>,
    title: &str,
    primary: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let dark = theme.dark;
    let plain = |a: f32| {
        if dark {
            gpui::hsla(0., 0., 1., a)
        } else {
            gpui::hsla(0., 0., 0., a)
        }
    };
    div()
        .id(gpui::ElementId::Name(id.into()))
        .h(px(28.))
        .px(px(12.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .role(gpui::Role::Button)
        .aria_label(SharedString::from(title.to_owned()))
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .when(primary, |b| {
            let (hover, press) = if dark {
                (rgba(0xE6D8E2FF), rgba(0xC9B8C5FF))
            } else {
                (rgba(0x1B2640FF), rgba(0x26314AFF))
            };
            b.bg(color(&theme.go_button))
                .text_color(color(&theme.go_button_text))
                .hover(move |b| b.bg(hover))
                .active(move |b| b.bg(press))
        })
        .when(!primary, |b| {
            let (rest, hover, press) = if dark {
                (0.1, 0.14, 0.18)
            } else {
                (0.06, 0.09, 0.12)
            };
            b.bg(plain(rest))
                .text_color(color(&theme.text_primary))
                .hover(move |b| b.bg(plain(hover)))
                .active(move |b| b.bg(plain(press)))
        })
        .child(SharedString::from(title.to_owned()))
}

/// The popover's frame (toolbar/buttons.tsx Popover): its fill, edge and shadow.
pub fn popover(id: &str, width: f32, theme: &Theme) -> Stateful<gpui::VisualEffect> {
    let dark = theme.dark;
    gpui::visual_effect(gpui::VisualEffectMaterial::Menu)
        .blending(gpui::VisualEffectBlending::WithinWindow)
        .state(gpui::VisualEffectState::Active)
        .id(SharedString::from(id.to_owned()))
        .w(px(width))
        .relative()
        .line_height(gpui::relative(1.2))
        .rounded(px(12.))
        .border(px(0.5))
        .border_color(if dark {
            rgba(0xFFFFFF24)
        } else {
            rgba(0x0000001F)
        })
        .shadow(vec![gpui::BoxShadow {
            color: gpui::hsla(0., 0., 0., if dark { 0.45 } else { 0.16 }),
            offset: gpui::point(px(0.), px(8.)),
            blur_radius: px(18.),
            spread_radius: px(0.),
            inset: false,
        }])
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(12.))
                .bg(color(if dark {
                    "rgba(38,36,37,0.72)"
                } else {
                    "rgba(252,251,252,0.7)"
                }))
                .pointer_events_none(),
        )
        .occlude()
        .text_color(color(&theme.text_primary))
}

/// The quiet fill behind a symbol in a popover.
pub fn quiet(dark: bool) -> gpui::Rgba {
    if dark {
        rgba(0xFFFFFF14)
    } else {
        rgba(0x0000000D)
    }
}

/// A one-line label that ends in an ellipsis.
pub fn line(text: impl Into<SharedString>, size: f32) -> Div {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(size))
        .child(text.into())
}

/// A tab's icon as the sidebar draws it.
pub fn tab_icon(
    shell: &gpui::Entity<crate::app::Shell>,
    tab_id: &str,
    size: f32,
    theme: &Theme,
    cx: &mut gpui::App,
) -> AnyElement {
    let (profile, url, icon) = {
        let b = &shell.read(cx).store;
        match b.tabs.get(tab_id) {
            Some(t) => (
                b.engine_profile(&t.space_id),
                t.url.clone(),
                t.favicon.clone(),
            ),
            None => return div().size(px(size)).into_any_element(),
        }
    };
    let image = shell.update(cx, |shell, _| {
        shell.engine.favicon(&profile, &url, icon.as_deref())
    });
    match image {
        Some(image) => gpui::img(image)
            .size(px(size))
            .rounded(px(3.))
            .into_any_element(),
        None => Icon::new("globe")
            .size(size - 2.)
            .color(color(&theme.icon))
            .into_any_element(),
    }
}
