//! Player popover geometry, marquee progress, and seek bar hover segments.

use super::{MARQUEE_PAUSE_MS, MARQUEE_SPEED};

pub const MARQUEE_FRAME_MS: f64 = 1000. / 30.;

pub fn session_list_frame(
    (ax, ay, aw, _): (f64, f64, f64, f64),
    rows: usize,
    (ww, wh): (f64, f64),
    right: bool,
) -> (f64, f64, f64, f64) {
    let w = (ww - 16.).min(400.);
    let h = (56. + rows as f64 * 48.).min(344.).min(wh - 16.);
    let x = if right { ax + aw - w } else { ax };
    (
        x.min(ww - w - 8.).max(8.),
        (ay - h - 8.).min(wh - h - 8.).max(8.),
        w,
        h,
    )
}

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

pub fn marquee_next_frame(overflow: f64, elapsed: f64) -> f64 {
    let t = elapsed.max(0.) % (MARQUEE_PAUSE_MS + overflow / MARQUEE_SPEED * 1000.);
    if t < MARQUEE_PAUSE_MS {
        MARQUEE_PAUSE_MS - t
    } else {
        MARQUEE_FRAME_MS
    }
}

pub fn marquee_fades(progress: f64) -> (f64, f64) {
    (
        (progress / 0.03).clamp(0., 1.),
        (1. - (progress - 0.97) / 0.03).clamp(0., 1.),
    )
}

pub fn hover_segment(at: f64, segments: usize) -> f64 {
    let n = segments.max(1) as f64;
    ((at.clamp(0., 1.) * n).floor().min(n - 1.) + 0.5) / n
}
