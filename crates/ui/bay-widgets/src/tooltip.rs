//! Tooltips: the short label a control shows when the pointer rests on it, in the window's appearance.

use bay_theme::design::{Depth, Ground, TextRole, corner, space};
use gpui::{
    AnyView, App, AppContext, Context, IntoElement, ParentElement, Render, SharedString, Styled,
    Window, WindowAppearance, div, px,
};

use crate::ui::{IconButtonSize, ink, shadow, text};

pub struct Tooltip {
    text: SharedString,
}

/// GPUI puts a tooltip against the pointer, under it or over it at the window's foot. Room as tall as a control on both
/// sides keeps the label off the control it names.
const ROOM: f32 = IconButtonSize::Regular.side();

impl Render for Tooltip {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let theme = bay_theme::theme_for_rc(if dark {
            "neutral:dark"
        } else {
            "neutral:light"
        });
        let r = theme.roles(Ground::Panel);
        div().py(px(ROOM)).child(
            text(TextRole::Support, r.text, self.text.clone())
                .px(px(space::SMALL))
                .py(px(space::TIGHT))
                .rounded(px(corner::SMALL))
                .bg(ink(r.panel))
                .border(px(1. / window.scale_factor()))
                .border_color(ink(r.panel_edge))
                .shadow(shadow(Depth::Raised, dark)),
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
