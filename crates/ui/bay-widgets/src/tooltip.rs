//! Tooltips: the short label a control shows when the pointer rests on it, in the window's own
//! colors.

use std::cell::RefCell;
use std::collections::HashMap;

use bay_theme::Theme;
use bay_theme::design::{Depth, Ground, TextRole, corner, space};
use gpui::{
    AnyView, App, AppContext, Context, IntoElement, ParentElement, Render, SharedString, Styled,
    Window, WindowAppearance, WindowId, div, px,
};

use crate::ui::{IconButtonSize, ink, shadow, text};

thread_local! {
    static THEMES: RefCell<HashMap<WindowId, Theme>> = RefCell::new(HashMap::new());
}

/// Gives the window's tooltips its theme, so they carry its space's colors and Increase Contrast. A window calls this
/// as it draws.
pub fn theme_tooltips(theme: &Theme, window: &Window, cx: &App) {
    let id = window.window_handle().window_id();
    THEMES.with_borrow_mut(|themes| {
        if themes.get(&id) == Some(theme) {
            return;
        }
        if !themes.contains_key(&id) {
            // A new window: forget the closed ones.
            let open: Vec<_> = cx.windows().iter().map(|w| w.window_id()).collect();
            themes.retain(|id, _| open.contains(id));
        }
        themes.insert(id, theme.clone());
    });
}

/// The accent a mod asked for in the window, for what's drawn without the window's roles.
pub(crate) fn own_accent(window: &Window) -> Option<bay_theme::Rgba> {
    let id = window.window_handle().window_id();
    THEMES.with_borrow(|themes| themes.get(&id)?.own_accent())
}

/// The window's theme, or a neutral one in its appearance when it gave none.
fn theme_of(window: &Window) -> Theme {
    let id = window.window_handle().window_id();
    THEMES
        .with_borrow(|themes| themes.get(&id).cloned())
        .unwrap_or_else(|| {
            let dark = matches!(
                window.appearance(),
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            );
            bay_theme::theme_for(if dark {
                "neutral:dark"
            } else {
                "neutral:light"
            })
        })
}

pub struct Tooltip {
    text: SharedString,
}

/// GPUI puts a tooltip against the pointer, under it or over it at the window's foot. Room as tall as a control on both
/// sides keeps the label off the control it names.
const ROOM: f32 = IconButtonSize::Regular.side();

impl Render for Tooltip {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let theme = theme_of(window);
        let r = theme.roles(Ground::Panel);
        div().py(px(ROOM)).child(
            text(TextRole::Support, r.text, self.text.clone())
                .max_w((window.viewport_size().width - px(16.)).clamp(px(64.), px(420.)))
                .px(px(space::SMALL))
                .py(px(space::TIGHT))
                .rounded(px(corner::SMALL))
                .bg(ink(r.panel))
                .border(px(1. / window.scale_factor()))
                .border_color(ink(r.panel_edge))
                .shadow(shadow(Depth::Raised, theme.dark)),
        )
    }
}

/// What `.tooltip(…)` takes: a label with this text.
pub fn tooltip(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tooltip { text: text.clone() }).into()
}
