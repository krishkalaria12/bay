//! Presence retained through an overlay's exit, reversing from its current opacity when interrupted.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    OutCubic,
    OutQuad,
    InQuad,
    InCubic,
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
    pub fn at_rest(shown: bool) -> Self {
        let value = if shown { 1. } else { 0. };
        Self {
            from: value,
            to: value,
            ..Self::default()
        }
    }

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
            Curve::OutQuad => 1. - (1. - t).powi(2),
            Curve::InQuad => t * t,
            Curve::InCubic => t * t * t,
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

/// SplitToast's bouncy entrance and retained 220 ms quadratic exit.
#[derive(Clone, Copy, Debug)]
pub struct ToastMotion {
    entered: f64,
    leaving: Option<(f64, f64)>,
}

impl ToastMotion {
    /// How long one takes to go, in seconds.
    pub const LEAVE: f64 = 0.220;

    pub fn new(now: f64) -> Self {
        Self {
            entered: now,
            leaving: None,
        }
    }

    pub fn value(&self, now: f64, reduced: bool) -> f64 {
        if let Some((at, from)) = self.leaving {
            if reduced {
                return 0.;
            }
            let t = ((now - at) / Self::LEAVE).clamp(0., 1.);
            return from * (1. - t * t);
        }
        if reduced {
            return 1.;
        }
        crate::motion::SpringRun::new(crate::motion::Spring::bouncy(18., 6.), 0., 1., 0.)
            .value(now - self.entered)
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
        if reduced {
            return false;
        }
        if self.leaving.is_some() {
            return !self.gone(now, false);
        }
        !crate::motion::SpringRun::new(crate::motion::Spring::bouncy(18., 6.), 0., 1., 0.)
            .done(now - self.entered)
    }
}
