//! PeekLayer.tsx's duration spring, link arc and reversible dismissal.

use crate::motion::{Spring, cubic_bezier};

#[derive(Clone, Copy, Debug)]
pub struct PeekMotion {
    entered: f64,
    leaving: Option<(f64, f64)>,
}

impl PeekMotion {
    /// How long one takes to go, in seconds.
    pub const LEAVE: f64 = 0.300;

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
                from * (1. - cubic_bezier(0.4, 0., 0.2, 1., (now - at) / Self::LEAVE))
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
            .is_some_and(|(at, _)| reduced || now - at >= Self::LEAVE)
    }

    pub fn moving(&self, now: f64, reduced: bool) -> bool {
        !reduced
            && self
                .leaving
                .map_or(now - self.entered < 0.420, |(at, _)| now - at < Self::LEAVE)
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
