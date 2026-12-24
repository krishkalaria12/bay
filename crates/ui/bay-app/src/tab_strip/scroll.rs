//! The strip scrolls to what matters: the active tab when it, the room or the row changes, and what the keyboard is on.

use std::cell::RefCell;
use std::collections::HashMap;

use bay_runtime::motion::{SWIPE_EASE, Tween};
use bay_runtime::tab_strip::{Layout, NEW_TAB, Target, reveal};
use bay_theme::design::motion;
use gpui::{
    AnyElement, App, AvailableSpace, FadeEdge, FadeMask, IntoElement, ParentElement, ScrollHandle,
    Styled, Window, canvas, div, point, px,
};

use super::{Paint, drag};

/// New Tab and the room before it, at the end of a row that scrolls.
pub(super) const NEW_TAB_ROOM: f32 = NEW_TAB as f32 + 4.;

/// What the strip last scrolled for.
struct Seen {
    key: String,
    view: f64,
    total: f64,
    /// A group was opening or closing, which keeps the row from its full width.
    moving: bool,
}

#[derive(Default)]
struct Strip {
    handle: ScrollHandle,
    run: Option<Tween>,
    seen: Option<Seen>,
}

thread_local! {
    static STRIPS: RefCell<HashMap<String, Strip>> = RefCell::default();
}

/// A scroll by hand ends the strip's own.
pub(super) fn let_go(window_id: &str) {
    STRIPS.with_borrow_mut(|strips| {
        if let Some(strip) = strips.get_mut(window_id) {
            strip.run = None;
        }
    });
}

/// Moves the window's strip along, and answers its scroll.
#[allow(clippy::too_many_arguments)]
pub(super) fn follow(
    window_id: &str,
    row: &Layout,
    active: &str,
    paint: &Paint,
    page_width: f32,
    flare: f32,
    window: &Window,
    cx: &App,
) -> ScrollHandle {
    const KEPT: usize = 32;
    let now = crate::motion::now();
    let moving = super::moving(window_id);
    let flare = f64::from(flare);
    let view = f64::from(page_width - NEW_TAB_ROOM) + flare;
    let stop = match &paint.cursor {
        Some(key) => row.stop(key),
        None => row
            .stops
            .iter()
            .find(|stop| stop.target == Target::Tab(active)),
    };
    STRIPS.with_borrow_mut(|strips| {
        if strips.len() >= KEPT && !strips.contains_key(window_id) {
            strips.clear();
        }
        let strip = strips.entry(window_id.to_owned()).or_default();
        let at = -f64::from(f32::from(strip.handle.offset().x));
        if let Some(stop) = stop.filter(|_| !drag::is_active(window_id))
            && !strip.seen.as_ref().is_some_and(|seen| {
                stop.target.is(&seen.key)
                    && seen.view == view
                    && seen.total == row.total
                    && seen.moving == moving
            })
        {
            let to = reveal(
                strip.run.map_or(at, |run| run.to),
                view,
                row.total + flare * 2.,
                stop.left,
                stop.width + flare * 2.,
            );
            // A window being resized keeps up with its edge.
            let jump = cx.reduce_motion() || strip.seen.as_ref().is_none_or(|s| s.view != view);
            let mut run = strip.run.unwrap_or(Tween::still(at));
            if jump {
                run = Tween::still(to);
            } else if run.to != to {
                run.to(to, motion::SWITCH, SWIPE_EASE, now, 0.);
            }
            strip.run = Some(run);
            strip.seen = Some(Seen {
                key: stop.target.key(),
                view,
                total: row.total,
                moving,
            });
        }
        if let Some(run) = strip.run {
            let x = px(-run.value(now) as f32);
            strip.handle.set_offset(point(x, px(0.)));
            if run.done(now) {
                strip.run = None;
            } else {
                window.request_animation_frame();
            }
        }
        strip.handle.clone()
    })
}

/// The row, fading out toward the ends more of it is past, so no tab is cut through its icon.
pub(super) fn faded(row: impl IntoElement, before: bool, after: bool) -> impl IntoElement {
    const FADE: f32 = 20.;
    let row = row.into_any_element();
    canvas(
        move |bounds, window, cx| {
            // The row takes the room there is, and scrolls the rest.
            let mut row = div()
                .w(bounds.size.width)
                .h(bounds.size.height)
                .flex()
                .child(row)
                .into_any_element();
            let room = bounds.size.map(AvailableSpace::Definite);
            row.layout_as_root(room, window, cx);
            row.prepaint_at(bounds.origin, window, cx);
            row
        },
        move |bounds, mut row: AnyElement, window, cx| {
            let mask = |edge, shown| FadeMask {
                bounds,
                edge,
                length: px(if shown { FADE } else { 0. }),
            };
            let (leading, trailing) = (
                mask(FadeEdge::Leading, before),
                mask(FadeEdge::Trailing, after),
            );
            window.with_fade_mask(leading, |window| {
                window.with_fade_mask(trailing, |window| row.paint(window, cx));
            });
        },
    )
    .size_full()
}
