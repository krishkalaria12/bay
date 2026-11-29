//! Tooltips: the short label a control shows when the pointer rests on it, drawn as the Mac's own (a small rounded
//! label over the window, in the window's appearance).

use gpui::{
    AnyView, App, AppContext, Context, IntoElement, ParentElement, Render, SharedString, Styled,
    Window, WindowAppearance, div, px,
};

pub struct Tooltip {
    text: SharedString,
}

impl Render for Tooltip {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let (fill, edge, ink) = if dark {
            ("#2C2C2EF2", "#FFFFFF24", "#FFFFFFE6")
        } else {
            ("#F6F6F6F2", "#0000001F", "#000000D9")
        };
        div().pt(px(6.)).child(
            div()
                .px(px(7.))
                .py(px(3.))
                .rounded(px(5.))
                .bg(crate::color(fill))
                .border(px(0.5))
                .border_color(crate::color(edge))
                .shadow_md()
                .text_size(px(11.5))
                .text_color(crate::color(ink))
                .child(self.text.clone()),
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
