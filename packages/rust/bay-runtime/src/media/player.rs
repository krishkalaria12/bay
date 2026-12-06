//! Where the players and their lists go, and how a long title slides (HoverPlayer.tsx, SessionList.tsx,
//! Marquee.tsx).

use super::{MARQUEE_PAUSE_MS, MARQUEE_SPEED, MINI_PLAYER_WIDTH};

/// A sliding title's frame: 30 a second, a point a frame at its speed.
pub const MARQUEE_FRAME_MS: f64 = 1000. / 30.;

/// The hover player's left edge, clear of the sidebar's inner edge (`sidebar_left`: the sidebar's left in the window).
pub fn hover_player_left(sidebar_left: f64, sidebar_width: f64, inset: f64, right: bool) -> f64 {
    if right {
        (sidebar_left + inset - 8. - MINI_PLAYER_WIDTH).max(8.)
    } else {
        sidebar_left + sidebar_width - inset + 8.
    }
}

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
    let height = (56. + rows as f64 * 48.).min(344.).min(window.1 - 16.);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hover_player_sits_beside_the_sidebar_on_the_pages_side() {
        assert_eq!(hover_player_left(0., 260., 8., false), 260.);
        assert_eq!(
            hover_player_left(900., 260., 8., true),
            900. + 8. - 8. - 320.
        );
        assert_eq!(
            hover_player_left(100., 260., 8., true),
            8.,
            "kept in the window"
        );
    }

    #[test]
    fn the_media_list_opens_above_its_button_within_the_window() {
        let (left, top, width, height) =
            session_list_frame((20., 600., 28., 24.), 2, (1200., 800.), false);
        assert_eq!((left, width, height), (20., 400., 152.));
        assert_eq!(top, 600. - 152. - 8.);
        let (left, top, ..) = session_list_frame((1000., 100., 28., 24.), 9, (1200., 800.), true);
        assert_eq!(left, 1000. + 28. - 400.);
        assert_eq!(top, 8., "never above the window");
    }

    #[test]
    fn a_long_title_rests_slides_and_comes_back() {
        // 30 points over: a second's travel each way.
        assert_eq!(marquee_progress(30., 0.), 0.);
        assert_eq!(marquee_progress(30., 1_500.), 0., "rests first");
        assert_eq!(marquee_progress(30., 2_000.), 0.5);
        assert_eq!(marquee_progress(30., 3_500.), 1., "rests at its end");
        assert_eq!(marquee_progress(30., 4_500.), 0.5);
        assert_eq!(marquee_progress(30., 5_000.), 0., "and starts over");
        assert_eq!(marquee_progress(0.4, 2_000.), 0., "a title that fits stays");
        assert_eq!(marquee_fades(0.), (0., 1.));
        assert_eq!(marquee_fades(0.5), (1., 1.));
        assert_eq!(marquee_fades(1.), (1., 0.));
        assert_eq!(hover_segment(0., 40), 0.5 / 40.);
        assert_eq!(hover_segment(1., 40), 39.5 / 40.);
    }

    #[test]
    fn a_resting_title_sleeps_until_it_slides() {
        // 30 points over: rests 1.5 s, slides 1 s, each way.
        assert_eq!(marquee_next_frame(30., 0.), 1_500.);
        assert_eq!(marquee_next_frame(30., 1_000.), 500.);
        assert_eq!(marquee_next_frame(30., 2_000.), MARQUEE_FRAME_MS);
        assert_eq!(marquee_next_frame(30., 2_600.), 1_400., "rests at its end");
        assert_eq!(
            marquee_next_frame(30., 4_200.),
            MARQUEE_FRAME_MS,
            "slides back"
        );
    }
}
