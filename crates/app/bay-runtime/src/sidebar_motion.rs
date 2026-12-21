//! Sidebar docking, peeking and resizing.

use crate::motion::{Curve, ElasticRange, Track};

pub const SLIDE_SECONDS: f64 = 0.18;
pub const RESIZE_SECONDS: f64 = 0.26;
const RANGE: ElasticRange = ElasticRange::new(160., 400., 36., 90.);

/// A reversible timing run. Retargeting starts at the currently displayed value.
#[derive(Clone, Copy, Debug)]
pub struct Slide {
    track: Track,
    duration: f64,
    curve: Curve,
}

impl Slide {
    pub fn new(value: f64) -> Self {
        Self {
            track: Track::rest(value),
            duration: SLIDE_SECONDS,
            curve: Curve::OutCubic,
        }
    }

    pub fn with_curve(value: f64, duration: f64, curve: [f64; 4]) -> Self {
        Self {
            track: Track::rest(value),
            duration,
            curve: Curve::Bezier(curve),
        }
    }

    pub fn set_target(&mut self, target: f64, now: f64, reduced: bool) {
        if reduced {
            self.track.set(target);
        } else if self.track.target() != target {
            self.track.to(target, now, self.duration, self.curve, 0.);
        }
    }

    pub fn value(&self, now: f64) -> f64 {
        self.track.value(now)
    }
    pub fn moving(&self, now: f64) -> bool {
        self.track.moving(now)
    }
}

pub fn rubber_band(width: f64) -> f64 {
    RANGE.stretch(width)
}

pub fn unstretch(width: f64) -> f64 {
    RANGE.unstretch(width)
}

/// An edge dragged outside its range settles with `Easing.out(Easing.back(1.2))`.
#[derive(Clone, Copy, Debug)]
pub struct Resize(Track);

impl Resize {
    pub fn new(width: f64, now: f64) -> Self {
        let mut track = Track::rest(width);
        track.to(
            RANGE.clamp(width),
            now,
            RESIZE_SECONDS,
            Curve::OutBack(1.2),
            0.,
        );
        Self(track)
    }

    pub fn value(&self, now: f64) -> f64 {
        self.0.value(now)
    }
    pub fn target(&self) -> f64 {
        self.0.target()
    }
    pub fn moving(&self, now: f64) -> bool {
        self.0.moving(now)
    }
}
