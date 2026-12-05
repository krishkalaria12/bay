//! ImportStep's handoff tracks, sampled by the host's frame clock.

use crate::motion::{Spring, SpringRun};

#[derive(Clone, Copy, Debug)]
enum Curve {
    Quad,
    QuadIn,
    QuadOut,
    Cubic,
    Spring,
}

impl Curve {
    fn at(self, t: f64) -> f64 {
        match self {
            Self::Quad => {
                if t < 0.5 {
                    2. * t * t
                } else {
                    1. - (-2. * t + 2.).powi(2) / 2.
                }
            }
            Self::QuadIn => t * t,
            Self::QuadOut => 1. - (1. - t).powi(2),
            Self::Cubic => {
                if t < 0.5 {
                    4. * t.powi(3)
                } else {
                    1. - (-2. * t + 2.).powi(3) / 2.
                }
            }
            Self::Spring => Spring::tension(120., 8.).progress(t),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Segment {
    from: f64,
    to: f64,
    at: f64,
    duration: f64,
    curve: Curve,
    velocity: f64,
}

impl Segment {
    fn value(self, now: f64) -> f64 {
        if now <= self.at {
            return self.from;
        }
        if matches!(self.curve, Curve::Spring) {
            let run = SpringRun::new(Spring::tension(120., 8.), self.from, self.to, self.velocity);
            return run.value(now - self.at);
        }
        let p = ((now - self.at) / self.duration.max(f64::EPSILON)).clamp(0., 1.);
        self.from + (self.to - self.from) * self.curve.at(p)
    }

    fn moving(self, now: f64) -> bool {
        if matches!(self.curve, Curve::Spring) {
            !SpringRun::new(Spring::tension(120., 8.), self.from, self.to, self.velocity)
                .done(now - self.at)
        } else {
            now < self.at + self.duration
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Track {
    first: Segment,
    next: Option<Segment>,
}

impl Track {
    fn rest(value: f64) -> Self {
        Self {
            first: Segment {
                from: value,
                to: value,
                at: 0.,
                duration: 0.,
                curve: Curve::Quad,
                velocity: 0.,
            },
            next: None,
        }
    }

    fn segment(self, now: f64) -> Segment {
        self.next.filter(|s| now >= s.at).unwrap_or(self.first)
    }

    fn value(self, now: f64) -> f64 {
        self.segment(now).value(now)
    }

    fn to(&mut self, to: f64, now: f64, duration: f64, curve: Curve, delay: f64) {
        let from = self.value(now);
        let velocity = (self.value(now + 0.0001) - self.value(now - 0.0001)) / 0.0002;
        self.first = Segment {
            from,
            to,
            at: now + delay,
            duration,
            curve,
            velocity,
        };
        self.next = None;
    }

    fn then(&mut self, to: f64, duration: f64, curve: Curve) {
        self.next = Some(Segment {
            from: self.first.to,
            to,
            at: self.first.at + self.first.duration,
            duration,
            curve,
            velocity: 0.,
        });
    }

    fn moving(self, now: f64) -> bool {
        self.next.unwrap_or(self.first).moving(now)
    }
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
    /// A phase change folds the half; returning resets the icon, preserving the current split. Reanimated's default
    /// ReduceMotion.System lands every timing at once, so reduced motion jumps.
    pub fn open(&mut self, open: bool, now: f64, reduced: bool) {
        if self.open == Some(open) {
            return;
        }
        self.open = Some(open);
        let target = if open { 0. } else { 1. };
        if reduced {
            self.split = Track::rest(target);
        } else {
            self.split.to(
                target,
                now,
                if open { 0.620 } else { 0.560 },
                Curve::Cubic,
                0.,
            );
        }
        if open {
            self.x = Track::rest(0.);
            self.y = Track::rest(0.);
            self.near = Track::rest(0.);
            let fade = |d: f64| if reduced { 0. } else { d };
            self.lift.to(0., now, fade(0.160), Curve::Quad, 0.);
            self.absorb.to(0., now, fade(0.260), Curve::Quad, 0.);
        }
    }

    pub fn grab(&mut self, now: f64, reduced: bool) {
        self.lift.to(
            1.,
            now,
            if reduced { 0. } else { 1. },
            if reduced { Curve::Quad } else { Curve::Spring },
            0.,
        );
    }

    pub fn drag(&mut self, x: f64, y: f64, near: bool, now: f64, reduced: bool) {
        self.x = Track::rest(x);
        self.y = Track::rest(y);
        let to = if near { 1. } else { 0. };
        if self.near.first.to != to {
            self.near
                .to(to, now, if reduced { 0. } else { 0.140 }, Curve::Quad, 0.);
        }
    }

    pub fn settle(&mut self, nudge: bool, now: f64, reduced: bool) {
        if nudge && !reduced {
            self.x.to(22., now, 0.180, Curve::QuadOut, 0.);
            self.x.then(0., 1., Curve::Spring);
            self.y.to(6., now, 0.180, Curve::Quad, 0.);
            self.y.then(0., 1., Curve::Spring);
        } else {
            for track in [&mut self.x, &mut self.y] {
                track.to(
                    0.,
                    now,
                    if reduced { 0. } else { 1. },
                    if reduced { Curve::Quad } else { Curve::Spring },
                    0.,
                );
            }
        }
        self.lift
            .to(0., now, if reduced { 0. } else { 0.180 }, Curve::Quad, 0.);
        self.near
            .to(0., now, if reduced { 0. } else { 0.140 }, Curve::Quad, 0.);
    }

    /// Returns the delay before the importer starts. Reduced motion completes without travel.
    pub fn drop(&mut self, half: f64, dragged: bool, now: f64, reduced: bool) -> u64 {
        if reduced {
            self.absorb = Track::rest(1.);
            return 0;
        }
        let travel = if dragged { 0.220 } else { 0.520 };
        self.x.to(half, now, travel, Curve::Cubic, 0.);
        if dragged {
            self.y.to(0., now, travel, Curve::Cubic, 0.);
        } else {
            self.y.to(26., now, travel / 2., Curve::QuadOut, 0.);
            self.y.then(0., travel / 2., Curve::QuadIn);
        }
        self.lift.to(1., now, travel / 2., Curve::Quad, 0.);
        self.absorb.to(1., now, 0.200, Curve::Quad, travel - 0.120);
        self.gulp.to(1., now, 0.110, Curve::Quad, travel - 0.040);
        self.gulp.then(0., 1., Curve::Spring);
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
        .into_iter()
        .any(|t| t.moving(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_drop_dips_then_absorbs_before_the_import_starts() {
        let mut m = HandoffMotion::default();
        m.open(true, 0., false);
        assert_eq!(m.drop(440., false, 1., false), 600);
        let halfway = m.frame(1.260);
        assert!((halfway.y - 26.).abs() < 1e-8);
        assert_eq!(halfway.absorb, 0.);
        let end = m.frame(1.600);
        assert!(
            (end.x - 440.).abs() < 1e-8 && end.y.abs() < 1e-8 && (end.absorb - 1.).abs() < 1e-8
        );
    }

    #[test]
    fn a_cancelled_drag_springs_from_the_pointer_and_can_be_grabbed_again() {
        let mut m = HandoffMotion::default();
        m.grab(0., false);
        m.drag(80., 20., true, 0.1, false);
        m.settle(false, 0.2, false);
        assert_eq!(m.frame(0.2).x, 80.);
        assert!(m.frame(0.25).x < 80.);
        let lift = m.frame(0.25).lift;
        m.grab(0.25, false);
        assert!((m.frame(0.25).lift - lift).abs() < 1e-8);
    }

    #[test]
    fn a_reversed_fold_keeps_its_current_position() {
        let mut m = HandoffMotion::default();
        m.open(true, 0., false);
        let before = m.frame(0.2).split;
        m.open(false, 0.2, false);
        assert_eq!(m.frame(0.2).split, before);
        assert!(m.frame(0.3).split > before);
    }

    #[test]
    fn reduced_motion_does_not_keep_an_invisible_drop_waiting() {
        let mut m = HandoffMotion::default();
        m.open(true, 1., true);
        assert_eq!(m.frame(1.).split, 0.);
        assert_eq!(m.drop(440., false, 1., true), 0);
        assert_eq!(m.frame(1.).absorb, 1.);
        assert_eq!(m.frame(1.).x, 0.);
    }
}
