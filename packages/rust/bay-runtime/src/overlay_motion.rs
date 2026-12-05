//! Presence retained through an overlay's exit, reversing from its current opacity when interrupted.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    OutCubic,
    InQuad,
    PageSwitch,
}

#[derive(Clone, Copy, Debug)]
pub struct Presence {
    from: f32,
    to: f32,
    start: f64,
    duration: f64,
    curve: Curve,
}

impl Default for Presence {
    fn default() -> Self {
        Self {
            from: 0.,
            to: 0.,
            start: 0.,
            duration: 0.,
            curve: Curve::OutCubic,
        }
    }
}

impl Presence {
    pub fn target(&self) -> bool {
        self.to == 1.
    }

    pub fn set(&mut self, shown: bool, duration: f64, curve: Curve, now: f64) {
        let to = if shown { 1. } else { 0. };
        if self.to == to {
            return;
        }
        *self = Self {
            from: self.value(now, false),
            to,
            start: now,
            duration,
            curve,
        };
    }

    pub fn value(&self, now: f64, reduced: bool) -> f32 {
        if reduced || self.duration == 0. {
            return self.to;
        }
        let t = ((now - self.start) / self.duration).clamp(0., 1.) as f32;
        let p = match self.curve {
            Curve::OutCubic => 1. - (1. - t).powi(3),
            Curve::InQuad => t * t,
            Curve::PageSwitch => {
                crate::motion::cubic_bezier(0.2, 0.8, 0.2, 1., f64::from(t)) as f32
            }
        };
        self.from + (self.to - self.from) * p
    }

    pub fn moving(&self, now: f64, reduced: bool) -> bool {
        !reduced && self.from != self.to && now - self.start < self.duration
    }

    pub fn visible(&self, now: f64, reduced: bool) -> bool {
        self.target() || self.moving(now, reduced)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dismissal_reverses_at_the_current_value_and_retains_the_exit() {
        let mut p = Presence::default();
        p.set(true, 0.170, Curve::OutCubic, 0.);
        let opening = p.value(0.080, false);
        p.set(false, 0.110, Curve::InQuad, 0.080);
        assert_eq!(p.value(0.080, false), opening);
        assert!(p.visible(0.150, false));
        let closing = p.value(0.150, false);
        p.set(true, 0.170, Curve::OutCubic, 0.150);
        assert_eq!(p.value(0.150, false), closing);
        assert_eq!(p.value(0.320, false), 1.);
    }

    #[test]
    fn reduce_motion_finishes_immediately_and_drops_closed_content() {
        let mut p = Presence::default();
        p.set(true, 0.150, Curve::OutCubic, 0.);
        assert_eq!(p.value(0., true), 1.);
        assert!(!p.moving(0., true));
        p.set(false, 0.120, Curve::PageSwitch, 0.010);
        assert!(!p.visible(0.010, true));
    }
}
