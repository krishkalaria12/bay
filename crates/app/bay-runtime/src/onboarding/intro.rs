//! Intro.tsx's cues and interrupted Skip exit, in seconds supplied by the host.

use crate::motion::{Curve, Spring};

pub const END: f64 = 4.280;

#[derive(Clone, Copy, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Frame {
    pub icon: f64,
    pub letters: [f64; 3],
    pub tagline: f64,
    pub exit: f64,
    pub opacity: f64,
    pub zoom: f64,
    pub done: bool,
}

/// `skip` is the time and exit value when Skip interrupted the automatic exit.
pub fn frame(time: f64, skip: Option<(f64, f64)>) -> Frame {
    let cue = |at: f64, dur: f64| Curve::OutCubic.eval((time - at) / dur);
    let (exit, done) = match skip {
        Some((at, from)) => (
            from + (1. - from) * Curve::OutQuad.eval((time - at) / 0.280),
            time >= at + 0.280,
        ),
        None => (Curve::InOutCubic.eval((time - 3.630) / 0.650), time >= END),
    };
    Frame {
        icon: Spring::tension(50., 7.).progress((time - 0.250).max(0.)),
        letters: std::array::from_fn(|i| cue(1.150 + i as f64 * 0.055, 0.520)),
        tagline: cue(1.930, 0.600),
        exit,
        opacity: (1. - (exit - 0.6) / 0.4).clamp(0., 1.),
        zoom: 1. + exit * 0.08,
        done,
    }
}
