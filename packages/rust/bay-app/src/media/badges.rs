//! The badges on a tab's icon (TabBadges.tsx): Picture in Picture at its top corner, and what its page captures at
//! the bottom one (a screen share's red badge, the camera's or microphone's red dot).

use bay_runtime::media::CAPTURE_RED;
use bay_widgets::{Icon, color};
use gpui::{AnyElement, IntoElement, ParentElement, Styled, div, px, rgba};

use crate::app::Shell;

/// The tab's icon with its badges over it. `pip: false` where Dia shows no Picture in Picture badge (the top strip).
pub fn badged(
    icon: AnyElement,
    shell: &Shell,
    tab_id: &str,
    size: f32,
    pip: bool,
    dark: bool,
) -> AnyElement {
    let state = &shell.media.state;
    let pip_open = pip && state.pip_open.contains_key(tab_id);
    let capture = state.access.get(tab_id).copied();
    if !pip_open && capture.is_none() {
        return icon;
    }
    let d = (size * 0.72).round();
    let mut wrap = div().relative().flex_none().child(icon);
    if pip_open {
        let (fill, glyph) = if dark {
            (rgba(0xFFFFFFE6), rgba(0x1B1618FF))
        } else {
            (rgba(0x000000BF), rgba(0xFFFFFFFF))
        };
        wrap = wrap.child(
            div()
                .absolute()
                .right(px(-d / 3.))
                .top(px(-d / 3.))
                .size(px(d))
                .rounded_full()
                .bg(fill)
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new("pip.fill")
                        .size(d * 0.55)
                        .weight(700)
                        .color(glyph),
                ),
        );
    }
    if let Some(capture) = capture {
        let red = color(CAPTURE_RED);
        wrap = wrap.child(if capture.screen {
            div()
                .absolute()
                .right(px(-d / 3.))
                .bottom(px(-d / 3.))
                .size(px(d))
                .rounded_full()
                .bg(red)
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new("rectangle.inset.filled")
                        .size(d * 0.5)
                        .weight(700)
                        .color(rgba(0xFFFFFFFF)),
                )
        } else {
            let dot = (size * 0.44).round().max(6.);
            div()
                .absolute()
                .right(px(-dot / 4.))
                .bottom(px(-dot / 4.))
                .size(px(dot))
                .rounded_full()
                .bg(red)
                .border(px(1.))
                .border_color(rgba(0x00000040))
        });
    }
    wrap.into_any_element()
}
