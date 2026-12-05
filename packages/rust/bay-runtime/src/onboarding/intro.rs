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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cues_preserve_the_delays_and_wordmark_stagger() {
        let f = frame(1.2, None);
        assert!(f.icon > 0.99 && f.letters[0] > 0. && f.letters[1] == 0. && f.tagline == 0.);
    }

    #[test]
    fn automatic_exit_holds_opaque_for_the_first_sixty_percent() {
        let f = frame(3.630 + 0.650 / 2., None);
        assert!((f.exit - 0.5).abs() < 1e-8 && f.opacity == 1. && !f.done);
        assert!(frame(END, None).done);
    }

    #[test]
    fn skip_can_interrupt_the_exit_without_jumping_or_using_the_old_deadline() {
        let at = 4.1;
        let before = frame(at, None);
        let start = frame(at, Some((at, before.exit)));
        assert_eq!(before.exit, start.exit);
        assert!(!frame(END, Some((at, before.exit))).done);
        assert!(frame(at + 0.280, Some((at, before.exit))).done);
    }
}
