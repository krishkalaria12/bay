//! The badges on a tab's icon (TabBadges.tsx): Picture in Picture at its top corner, and what its page captures at
//! the bottom one (a screen share's red badge, the camera's or microphone's red dot).

use bay_runtime::media::CAPTURE_RED;
use bay_theme::design::Roles;
use bay_widgets::ui::ink;
use bay_widgets::{Icon, color};
use gpui::{AnyElement, IntoElement, ParentElement, Styled, black, div, px, white};

use bay_runtime::media::MediaState;

/// The tab's icon with its badges over it. `pip`: the colors of its Picture in Picture badge, or
/// None where it has none (the top strip).
pub fn badged(
    icon: AnyElement,
    state: &MediaState,
    tab_id: &str,
    size: f32,
    pip: Option<&Roles>,
) -> AnyElement {
    let pip = pip.filter(|_| state.pip_open.contains_key(tab_id));
    let capture = state.access.get(tab_id).copied();
    if pip.is_none() && capture.is_none() {
        return icon;
    }
    let d = (size * 0.72).round();
    let mut wrap = div().relative().flex_none().child(icon);
    if let Some(r) = pip {
        wrap = wrap.child(
            div()
                .absolute()
                .right(px(-d / 3.))
                .top(px(-d / 3.))
                .size(px(d))
                .rounded_full()
                .bg(ink(r.action))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new("pip.fill")
                        .size(d * 0.55)
                        .weight(700)
                        .color(ink(r.on_action)),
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
                        .color(white().into()),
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
                .border_color(black().opacity(0.25))
        });
    }
    wrap.into_any_element()
}
