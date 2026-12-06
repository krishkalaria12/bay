//! PeekLayer.tsx's duration spring, link arc and reversible dismissal.

use crate::motion::{Spring, cubic_bezier};

#[derive(Clone, Copy, Debug)]
pub struct PeekMotion {
    entered: f64,
    leaving: Option<(f64, f64)>,
}

impl PeekMotion {
    pub fn new(now: f64) -> Self {
        Self {
            entered: now,
            leaving: None,
        }
    }

    pub fn value(&self, now: f64, reduced: bool) -> f64 {
        if let Some((at, from)) = self.leaving {
            return if reduced {
                0.
            } else {
                from * (1. - cubic_bezier(0.4, 0., 0.2, 1., (now - at) / 0.300))
            };
        }
        if reduced || now - self.entered >= 0.420 {
            return 1.;
        }
        // Reanimated 3 springUtils.calculateNewMassToMatchDuration, with initial velocity0 and displacement1.
        let ratio = 0.72;
        let amplitude = 1. / f64::exp(1. - 0.5 * ratio);
        let omega = -f64::ln(0.02 / amplitude) / (0.420 * ratio);
        let spring = Spring {
            stiffness: omega * omega,
            damping: 2. * ratio * omega,
            mass: 1.,
        };
        1. + spring.displacement(-1., 0., (now - self.entered).max(0.))
    }

    pub fn dismiss(&mut self, now: f64, reduced: bool) {
        if self.leaving.is_none() {
            self.leaving = Some((now, self.value(now, reduced)));
        }
    }

    pub fn gone(&self, now: f64, reduced: bool) -> bool {
        self.leaving
            .is_some_and(|(at, _)| reduced || now - at >= 0.300)
    }

    pub fn moving(&self, now: f64, reduced: bool) -> bool {
        !reduced
            && self
                .leaving
                .map_or(now - self.entered < 0.420, |(at, _)| now - at < 0.300)
    }
}

/// Card transform and opacity at progress, with the click in pane coordinates.
pub fn frame(progress: f64, width: f64, height: f64, at: Option<(f64, f64)>) -> [f64; 6] {
    let (mid_x, mid_y) = (width / 2., height / 2.);
    let (x, y) = at.map_or((mid_x, mid_y), |(x, y)| {
        (x.clamp(0., width), y.clamp(0., height))
    });
    let (dx, dy) = (x - mid_x, y - mid_y);
    let bow = (dx.hypot(dy) * 0.4).min(30.) * if y < mid_y { 1. } else { -1. };
    [
        dx * (1. - progress),
        dy * (1. - progress) + bow * (1. - (2. * progress - 1.).powi(2)),
        0.12 + 0.88 * progress,
        (progress / 0.3).clamp(0., 1.),
        (progress / 0.5).clamp(0., 1.),
        ((progress - 0.6) / 0.4).clamp(0., 1.),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dismissing_during_entry_starts_at_the_displayed_spring_value() {
        let mut motion = PeekMotion::new(1.);
        let incoming = motion.value(1.150, false);
        assert!(incoming > 0. && incoming < 1.);
        motion.dismiss(1.150, false);
        assert_eq!(motion.value(1.150, false), incoming);
        assert!(!motion.gone(1.449, false));
        assert!(motion.gone(1.451, false));
        assert_eq!(motion.value(1.451, false), 0.);
    }

    #[test]
    fn entry_lands_in420ms_and_reduce_motion_skips_both_directions() {
        let mut motion = PeekMotion::new(0.);
        assert_eq!(motion.value(0., false), 0.);
        assert_eq!(motion.value(0.420, false), 1.);
        assert_eq!(motion.value(0., true), 1.);
        motion.dismiss(0.1, true);
        assert!(motion.gone(0.1, true));
        assert_eq!(motion.value(0.1, true), 0.);
    }

    #[test]
    fn arc_starts_at_the_link_and_bows_toward_the_roomier_side() {
        let start = frame(0., 800., 600., Some((100., 100.)));
        assert_eq!(start, [-300., -200., 0.12, 0., 0., 0.]);
        let middle = frame(0.5, 800., 600., Some((100., 100.)));
        assert_eq!(middle[1], -70.);
        assert_eq!(
            frame(1., 800., 600., Some((100., 100.))),
            [0., 0., 1., 1., 1., 1.]
        );
    }
}
