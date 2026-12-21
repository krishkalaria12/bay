//! Presence retained through an overlay's exit, reversing from its current opacity when interrupted.

use crate::motion::{self, EnterExit, Spring, Track};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    OutCubic,
    OutQuad,
    InQuad,
    InCubic,
    PageSwitch,
}

impl From<Curve> for motion::Curve {
    fn from(c: Curve) -> Self {
        match c {
            Curve::OutCubic => Self::OutCubic,
            Curve::OutQuad => Self::OutQuad,
            Curve::InQuad => Self::InQuad,
            Curve::InCubic => Self::InCubic,
            Curve::PageSwitch => Self::Bezier([0.2, 0.8, 0.2, 1.]),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Presence(Track);

impl Default for Presence {
    fn default() -> Self {
        Self(Track::rest(0.))
    }
}

impl Presence {
    pub fn at_rest(shown: bool) -> Self {
        Self(Track::rest(if shown { 1. } else { 0. }))
    }

    pub fn target(&self) -> bool {
        self.0.target() == 1.
    }

    pub fn set(&mut self, shown: bool, duration: f64, curve: Curve, now: f64) {
        let to = if shown { 1. } else { 0. };
        if self.0.target() != to {
            self.0.to(to, now, duration, curve.into(), 0.);
        }
    }

    pub fn value(&self, now: f64, reduced: bool) -> f32 {
        (if reduced {
            self.0.target()
        } else {
            self.0.value(now)
        }) as f32
    }

    pub fn moving(&self, now: f64, reduced: bool) -> bool {
        !reduced && self.0.moving(now)
    }

    pub fn visible(&self, now: f64, reduced: bool) -> bool {
        self.target() || self.moving(now, reduced)
    }
}

/// SplitToast's bouncy entrance and retained 220 ms quadratic exit.
#[derive(Clone, Copy, Debug)]
pub struct ToastMotion(EnterExit);

impl ToastMotion {
    pub fn new(now: f64) -> Self {
        Self(EnterExit::new(
            now,
            Spring::bouncy(18., 6.),
            None,
            0.220,
            motion::Curve::InQuad,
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
