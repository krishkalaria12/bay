//! ImportStep's handoff tracks, sampled by the host's frame clock.

use crate::motion::{Curve, Spring, Track};

fn handoff_spring() -> Curve {
    Curve::Spring(Spring::tension(120., 8.))
}

/// Values used together by the icon, halves, dotted path and drop ring.
#[derive(Clone, Copy, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Frame {
    pub split: f64,
    pub x: f64,
    pub y: f64,
    pub lift: f64,
    pub near: f64,
    pub absorb: f64,
    pub gulp: f64,
}

/// Timings and interrupted values from onboarding/importStep.tsx.
#[derive(Debug)]
pub struct HandoffMotion {
    open: Option<bool>,
    split: Track,
    x: Track,
    y: Track,
    lift: Track,
    near: Track,
    absorb: Track,
    gulp: Track,
}

impl Default for HandoffMotion {
    fn default() -> Self {
        Self {
            open: None,
            split: Track::rest(1.),
            x: Track::rest(0.),
            y: Track::rest(0.),
            lift: Track::rest(0.),
            near: Track::rest(0.),
            absorb: Track::rest(0.),
            gulp: Track::rest(0.),
        }
    }
}

impl HandoffMotion {
    pub fn open(&mut self, open: bool, now: f64, reduced: bool) {
        if self.open == Some(open) {
            return;
        }
        self.open = Some(open);
        self.split.to_reduced(
            if open { 0. } else { 1. },
            now,
            if open { 0.620 } else { 0.560 },
            Curve::InOutCubic,
            reduced,
        );
        if open {
            self.x.set(0.);
            self.y.set(0.);
            self.near.set(0.);
            self.lift
                .to_reduced(0., now, 0.160, Curve::InOutQuad, reduced);
            self.absorb
                .to_reduced(0., now, 0.260, Curve::InOutQuad, reduced);
        }
    }

    pub fn grab(&mut self, now: f64, reduced: bool) {
        self.lift.to_reduced(1., now, 1., handoff_spring(), reduced);
    }

    pub fn drag(&mut self, x: f64, y: f64, near: bool, now: f64, reduced: bool) {
        self.x.set(x);
        self.y.set(y);
        let to = if near { 1. } else { 0. };
        if self.near.target() != to {
            self.near
                .to_reduced(to, now, 0.140, Curve::InOutQuad, reduced);
        }
    }

    pub fn settle(&mut self, nudge: bool, now: f64, reduced: bool) {
        let spring = handoff_spring();
        if nudge && !reduced {
            self.x.to(22., now, 0.180, Curve::OutQuad, 0.);
            self.x.then(0., 1., spring);
            self.y.to(6., now, 0.180, Curve::InOutQuad, 0.);
            self.y.then(0., 1., spring);
        } else {
            self.x.to_reduced(0., now, 1., spring, reduced);
            self.y.to_reduced(0., now, 1., spring, reduced);
        }
        self.lift
            .to_reduced(0., now, 0.180, Curve::InOutQuad, reduced);
        self.near
            .to_reduced(0., now, 0.140, Curve::InOutQuad, reduced);
    }

    pub fn drop(&mut self, half: f64, dragged: bool, now: f64, reduced: bool) -> u64 {
        if reduced {
            self.absorb.set(1.);
            return 0;
        }
        let travel = if dragged { 0.220 } else { 0.520 };
        self.x.to(half, now, travel, Curve::InOutCubic, 0.);
        if dragged {
            self.y.to(0., now, travel, Curve::InOutCubic, 0.);
        } else {
            self.y.to(26., now, travel / 2., Curve::OutQuad, 0.);
            self.y.then(0., travel / 2., Curve::InQuad);
        }
        self.lift.to(1., now, travel / 2., Curve::InOutQuad, 0.);
        self.absorb
            .to(1., now, 0.200, Curve::InOutQuad, travel - 0.120);
        self.gulp
            .to(1., now, 0.110, Curve::InOutQuad, travel - 0.040);
        self.gulp.then(0., 1., handoff_spring());
        ((travel + 0.080) * 1000.).round() as u64
    }

    pub fn frame(&self, now: f64) -> Frame {
        Frame {
            split: self.split.value(now),
            x: self.x.value(now),
            y: self.y.value(now),
            lift: self.lift.value(now),
            near: self.near.value(now),
            absorb: self.absorb.value(now),
            gulp: self.gulp.value(now),
        }
    }

    pub fn moving(&self, now: f64) -> bool {
        [
            self.split,
            self.x,
            self.y,
            self.lift,
            self.near,
            self.absorb,
            self.gulp,
        ]
        .iter()
        .any(|t| t.moving(now))
    }
}
