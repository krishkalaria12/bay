//! PeekLayer.tsx's duration spring, link arc and reversible dismissal.

use crate::motion::{Curve, EnterExit, Spring};

#[derive(Clone, Copy, Debug)]
pub struct PeekMotion(EnterExit);

impl PeekMotion {
    pub fn new(now: f64) -> Self {
        Self(EnterExit::new(
            now,
            Spring::duration(0.420, 0.72),
            Some(0.420),
            0.300,
            Curve::Bezier([0.4, 0., 0.2, 1.]),
        ))
    }

    pub fn value(&self, now: f64, reduced: bool) -> f64 {
        self.0.value(now, reduced)
    }
    pub fn dismiss(&mut self, now: f64, reduced: bool) {
        self.0.dismiss(now, reduced);
    }
    pub fn gone(&self, now: f64, reduced: bool) -> bool {
        self.0.gone(now, reduced)
    }
    pub fn moving(&self, now: f64, reduced: bool) -> bool {
        self.0.moving(now, reduced)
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
