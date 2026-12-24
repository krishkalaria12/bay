//! What shows which tab a command or agent works in: an edge round its page, the agent's cursor where it last pointed,
//! and a ring on the tab in the sidebar or the top strip.

use bay_theme::Theme;
use bay_theme::design::Depth;
use bay_widgets::color;
use bay_widgets::ui::shadow;
use gpui::{AnyElement, App, div, prelude::*, px};

use super::state;

const EDGE: f32 = 2.;
const EDGE_OPACITY: f32 = 0.6;
const CURSOR: f32 = 14.;

/// How strongly the tab shows it's driven, 0 to 1. `chrome_tab` is Chrome's id of it.
fn strength(chrome_tab: i64, cx: &App) -> f32 {
    let Some(s) = state(cx).filter(|_| chrome_tab > 0) else {
        return 0.;
    };
    let strength = s
        .socket
        .driving
        .strength(chrome_tab, super::socket::now_secs());
    if cx.reduce_motion() {
        return strength.ceil() as f32;
    }
    strength as f32
}

/// Whether an edge, a ring or the cursor is coming or going, and needs the next frame.
pub fn moving(cx: &App) -> bool {
    !cx.reduce_motion()
        && state(cx).is_some_and(|s| s.socket.driving.moving(super::socket::now_secs()))
}

/// The accent ring round a driven tab's row, tile or chip, `radius` its corners'.
pub fn ring(chrome_tab: i64, radius: f32, theme: &Theme, cx: &App) -> Option<AnyElement> {
    let strength = strength(chrome_tab, cx);
    (strength > 0.).then(|| {
        div()
            .absolute()
            .inset_0()
            .rounded(px(radius))
            .border(px(1.5))
            .border_color(color(&theme.accent))
            .opacity(EDGE_OPACITY * strength)
            .pointer_events_none()
            .into_any_element()
    })
}

/// The edge round a driven page and the agent's cursor in it; `top` and `radius` are the page's corners. `size` is the
/// page's, which the cursor stays inside.
pub fn page_marks(
    chrome_tab: i64,
    (top, radius): (f32, f32),
    size: (f32, f32),
    theme: &Theme,
    cx: &App,
) -> Vec<AnyElement> {
    let mut marks = Vec::new();
    let shown = strength(chrome_tab, cx);
    if shown > 0. {
        marks.push(
            div()
                .absolute()
                .inset_0()
                .rounded_t(px(top))
                .rounded_b(px(radius))
                .border(px(EDGE))
                .border_color(color(&theme.accent))
                .opacity(EDGE_OPACITY * shown)
                .pointer_events_none()
                .into_any_element(),
        );
    }
    let pointer = state(cx).filter(|_| chrome_tab > 0).and_then(|s| {
        s.socket
            .driving
            .pointer(chrome_tab, super::socket::now_secs())
    });
    if let Some(pointer) = pointer {
        let within = |at: f64, room: f32| (at as f32).clamp(0., room.max(0.)) - CURSOR / 2.;
        let mut fill = color(&theme.accent);
        fill.a *= 0.25;
        marks.push(
            div()
                .absolute()
                .left(px(within(pointer.x, size.0)))
                .top(px(within(pointer.y, size.1)))
                .size(px(CURSOR))
                .rounded_full()
                .border(px(2.))
                .border_color(color(&theme.accent))
                .bg(fill)
                .shadow(shadow(Depth::Knob, theme.dark))
                .opacity(pointer.strength as f32)
                .pointer_events_none()
                .into_any_element(),
        );
    }
    marks
}
