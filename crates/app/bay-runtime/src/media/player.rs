//! Where the players and their lists go, and how a long title slides (HoverPlayer.tsx, SessionList.tsx,
//! Marquee.tsx).

use super::{MARQUEE_PAUSE_MS, MARQUEE_SPEED};

/// A sliding title's frame: 30 a second, a point a frame at its speed.
pub const MARQUEE_FRAME_MS: f64 = 1000. / 30.;

/// A tab's height in the Media Tabs list, and what's round the list: its heading and edges.
pub const SESSION_ROW: f64 = 44.;
const SESSION_LIST_EDGES: f64 = 42.;

/// The Media Tabs list's frame (left, top, width, height) above its +N button (`anchor`: x, y, width, height), kept in
/// the window.
pub fn session_list_frame(
    anchor: (f64, f64, f64, f64),
    rows: usize,
    window: (f64, f64),
    right: bool,
) -> (f64, f64, f64, f64) {
    let (ax, ay, aw, _) = anchor;
    let width = (window.0 - 16.).min(400.);
    let height = (SESSION_LIST_EDGES + rows as f64 * SESSION_ROW)
        .min(344.)
        .min(window.1 - 16.);
    let x = if right { ax + aw - width } else { ax };
    let left = x.min(window.0 - width - 8.).max(8.);
    let top = (ay - height - 8.).min(window.1 - height - 8.).max(8.);
    (left, top, width, height)
}

/// How far a title `overflow` points wider than its box has slid at `elapsed` ms: it rests, slides to its end at
/// MARQUEE_SPEED, rests, and slides back (0 to 1).
pub fn marquee_progress(overflow: f64, elapsed: f64) -> f64 {
    if overflow < 1. {
        return 0.;
    }
    let travel = overflow / MARQUEE_SPEED * 1000.;
    let leg = MARQUEE_PAUSE_MS + travel;
    let t = elapsed.max(0.) % (2. * leg);
    let (back, t) = if t < leg { (false, t) } else { (true, t - leg) };
    let moved = ((t - MARQUEE_PAUSE_MS) / travel).clamp(0., 1.);
    if back { 1. - moved } else { moved }
}

/// How long (ms) a sliding title keeps its place from `elapsed`: to the end of its rest, or a frame while it slides.
pub fn marquee_next_frame(overflow: f64, elapsed: f64) -> f64 {
    let travel = overflow / MARQUEE_SPEED * 1000.;
    let t = elapsed.max(0.) % (MARQUEE_PAUSE_MS + travel);
    if t < MARQUEE_PAUSE_MS {
        MARQUEE_PAUSE_MS - t
    } else {
        MARQUEE_FRAME_MS
    }
}

/// The fades at a sliding title's ends (leading, trailing): the start shows once it moved, the end until it arrives.
pub fn marquee_fades(progress: f64) -> (f64, f64) {
    (
        (progress / 0.03).clamp(0., 1.),
        (1. - (progress - 0.97) / 0.03).clamp(0., 1.),
    )
}

/// The seek bar's hover: the middle of the segment under the pointer (`at`: 0 to 1 across the bar).
pub fn hover_segment(at: f64, segments: usize) -> f64 {
    let n = segments.max(1) as f64;
    let i = (at.clamp(0., 1.) * n).floor().min(n - 1.);
    (i + 0.5) / n
}
