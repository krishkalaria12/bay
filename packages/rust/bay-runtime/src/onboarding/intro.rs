//! Intro.tsx's cues and interrupted Skip exit, in seconds supplied by the host.

use crate::motion::Spring;

pub const END: f64 = 4.280;

fn cue(time: f64, at: f64, duration: f64) -> f64 {
    1. - (1. - ((time - at) / duration).clamp(0., 1.)).powi(3)
}

/// Reanimated's shared values and the styles derived from them.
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
    let (exit, done) = if let Some((at, from)) = skip {
        let t = ((time - at) / 0.280).clamp(0., 1.);
        (
            from + (1. - from) * (1. - (1. - t).powi(2)),
            time >= at + 0.280,
        )
    } else {
        let t = ((time - 3.630) / 0.650).clamp(0., 1.);
        (
            if t < 0.5 {
                4. * t.powi(3)
            } else {
                1. - (-2. * t + 2.).powi(3) / 2.
            },
            time >= END,
        )
    };
    Frame {
        icon: Spring::tension(50., 7.).progress((time - 0.250).max(0.)),
        letters: std::array::from_fn(|i| cue(time, 1.150 + i as f64 * 0.055, 0.520)),
        tagline: cue(time, 1.930, 0.600),
        exit,
        opacity: (1. - (exit - 0.6) / 0.4).clamp(0., 1.),
        zoom: 1. + exit * 0.08,
        done,
    }
}
