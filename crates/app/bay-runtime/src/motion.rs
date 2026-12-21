//! Motion: springs, curves, tracks, enter/exit lifecycles, elastic ranges, and pager physics as plain functions of
//! time. Nothing here keeps a clock.

use std::f64::consts::PI;

/// A spring's constants, as Reanimated takes them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub stiffness: f64,
    pub damping: f64,
    pub mass: f64,
}

impl Spring {
    /// A spring from a speed and a bounciness, as Reanimated's bouncy spring takes them.
    pub fn bouncy(speed: f64, bounciness: f64) -> Self {
        let b = bounciness / 1.7 / 20. * 0.8;
        let t = 0.5 + speed / 1.7 / 20. * 199.5;
        let no_bounce = if t <= 18. {
            0.0007 * t.powi(3) - 0.031 * t.powi(2) + 0.64 * t + 1.28
        } else if t <= 44. {
            0.000044 * t.powi(3) - 0.006 * t.powi(2) + 0.36 * t + 2.
        } else {
            0.00000045 * t.powi(3) - 0.000332 * t.powi(2) + 0.1078 * t + 5.84
        };
        let blend = 2. * b - b * b;
        Self::tension(t, blend * 0.01 + (1. - blend) * no_bounce)
    }

    /// SwiftUI's response and damping ratio as stiffness and damping.
    pub fn response(response: f64, damping_ratio: f64) -> Self {
        Self {
            stiffness: (2. * PI / response).powi(2),
            damping: 4. * PI * damping_ratio / response,
            mass: 1.,
        }
    }

    /// Animated's tension and friction.
    pub fn tension(tension: f64, friction: f64) -> Self {
        Self {
            stiffness: (tension - 30.) * 3.62 + 194.,
            damping: (friction - 8.) * 3. + 25.,
            mass: 1.,
        }
    }

    /// Reanimated 3's duration-based spring (`calculateNewMassToMatchDuration`, v0 = 0, x0 = 1).
    pub fn duration(duration: f64, damping_ratio: f64) -> Self {
        let amplitude = 1. / (1. - 0.5 * damping_ratio).exp();
        let omega = -(0.02 / amplitude).ln() / (duration * damping_ratio);
        Self {
            stiffness: omega * omega,
            damping: 2. * damping_ratio * omega,
            mass: 1.,
        }
    }

    /// Progress from 0 toward 1 `t` seconds after release at rest (may overshoot 1).
    pub fn progress(self, t: f64) -> f64 {
        SpringRun::new(self, 0., 1., 0.).value(t)
    }

    /// Displacement from target after `t` seconds given initial displacement `x0` and velocity `v0`.
    pub fn displacement(&self, x0: f64, v0: f64, t: f64) -> f64 {
        let w = (self.stiffness / self.mass).sqrt();
        let z = self.damping / (2. * (self.stiffness * self.mass).sqrt());
        if (z - 1.).abs() < 1e-6 {
            return (x0 + (v0 + w * x0) * t) * (-w * t).exp();
        }
        if z < 1. {
            let wd = w * (1. - z * z).sqrt();
            return (-z * w * t).exp()
                * (x0 * (wd * t).cos() + (v0 + z * w * x0) / wd * (wd * t).sin());
        }
        let root = (z * z - 1.).sqrt();
        let (r1, r2) = (-w * (z - root), -w * (z + root));
        let c2 = (v0 - r1 * x0) / (r2 - r1);
        (x0 - c2) * (r1 * t).exp() + c2 * (r2 * t).exp()
    }
}

/// One spring's run toward `to`, from `from` moving at `velocity` (units/sec).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringRun {
    pub spring: Spring,
    pub from: f64,
    pub to: f64,
    pub velocity: f64,
    pub rest_displacement: f64,
    pub rest_speed: f64,
}

impl SpringRun {
    pub fn new(spring: Spring, from: f64, to: f64, velocity: f64) -> Self {
        Self {
            spring,
            from,
            to,
            velocity,
            rest_displacement: 0.01,
            rest_speed: 2.,
        }
    }

    pub fn at(&self, t: f64) -> (f64, f64) {
        let x0 = self.from - self.to;
        let x = |s: f64| self.spring.displacement(x0, self.velocity, s.max(0.));
        const H: f64 = 1e-4;
        let lo = (t - H).max(0.);
        (self.to + x(t), (x(t + H) - x(lo)) / (t + H - lo))
    }

    pub fn value(&self, t: f64) -> f64 {
        if self.done(t) { self.to } else { self.at(t).0 }
    }

    pub fn done(&self, t: f64) -> bool {
        let (x, v) = self.at(t);
        (x - self.to).abs() < self.rest_displacement && v.abs() < self.rest_speed
    }
}

/// A value springing toward its latest target, preserving position and velocity on retarget.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Animated {
    run: SpringRun,
    start: f64,
}

impl Animated {
    pub fn at_rest(value: f64) -> Self {
        Self {
            run: SpringRun::new(Spring::response(1., 1.), value, value, 0.),
            start: 0.,
        }
    }

    pub fn spring_to(&mut self, to: f64, spring: Spring, now: f64) {
        if to == self.run.to && spring == self.run.spring {
            return;
        }
        let (from, velocity) = self.sample(now);
        self.run = SpringRun::new(spring, from, to, velocity);
        self.start = now;
    }

    pub fn set(&mut self, value: f64) {
        *self = Self::at_rest(value);
    }

    fn sample(&self, now: f64) -> (f64, f64) {
        let t = now - self.start;
        if self.run.done(t) {
            (self.run.to, 0.)
        } else {
            self.run.at(t)
        }
    }

    pub fn value(&self, now: f64) -> f64 {
        self.sample(now).0
    }
    pub fn target(&self) -> f64 {
        self.run.to
    }
    pub fn moving(&self, now: f64) -> bool {
        !self.run.done(now - self.start)
    }
}

/// Unified easing/spring curve for all motion tracks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    InQuad,
    OutQuad,
    InOutQuad,
    InCubic,
    OutCubic,
    InOutCubic,
    OutBack(f64),
    Bezier([f64; 4]),
    Spring(Spring),
}

impl Curve {
    pub fn eval(self, t: f64) -> f64 {
        let t = t.clamp(0., 1.);
        match self {
            Self::InQuad => t * t,
            Self::OutQuad => 1. - (1. - t).powi(2),
            Self::InOutQuad => {
                if t < 0.5 {
                    2. * t * t
                } else {
                    1. - (-2. * t + 2.).powi(2) / 2.
                }
            }
            Self::InCubic => t.powi(3),
            Self::OutCubic => 1. - (1. - t).powi(3),
            Self::InOutCubic => {
                if t < 0.5 {
                    4. * t.powi(3)
                } else {
                    1. - (-2. * t + 2.).powi(3) / 2.
                }
            }
            Self::OutBack(s) => {
                let u = t - 1.;
                1. + u * u * ((s + 1.) * u + s)
            }
            Self::Bezier([a, b, c, d]) => cubic_bezier(a, b, c, d, t),
            Self::Spring(s) => s.progress(t),
        }
    }
}

/// One segment of a [`Track`]: either a timed curve or a physics spring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    pub from: f64,
    pub to: f64,
    pub at: f64,
    pub duration: f64,
    pub curve: Curve,
    pub velocity: f64,
    pub rest_displacement: f64,
}

impl Segment {
    fn spring_run(self, spring: Spring) -> SpringRun {
        let mut run = SpringRun::new(spring, self.from, self.to, self.velocity);
        run.rest_displacement = self.rest_displacement;
        run
    }

    pub fn value(self, now: f64) -> f64 {
        if now <= self.at {
            return self.from;
        }
        if let Curve::Spring(spring) = self.curve {
            return self.spring_run(spring).value(now - self.at);
        }
        if self.duration <= 0. || now >= self.at + self.duration {
            return self.to;
        }
        self.from + (self.to - self.from) * self.curve.eval((now - self.at) / self.duration)
    }

    pub fn moving(self, now: f64) -> bool {
        if self.from == self.to && self.velocity == 0. {
            return false;
        }
        if let Curve::Spring(spring) = self.curve {
            !self.spring_run(spring).done(now - self.at)
        } else {
            now < self.at + self.duration
        }
    }
}

/// A reversible, optionally chained (`then`) animated value supporting both curves and springs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Track {
    first: Segment,
    next: Option<Segment>,
}

impl Track {
    pub fn rest(value: f64) -> Self {
        Self {
            first: Segment {
                from: value,
                to: value,
                at: 0.,
                duration: 0.,
                curve: Curve::OutCubic,
                velocity: 0.,
                rest_displacement: 0.01,
            },
            next: None,
        }
    }

    pub fn target(&self) -> f64 {
        self.next.unwrap_or(self.first).to
    }

    pub fn set(&mut self, value: f64) {
        *self = Self::rest(value);
    }

    pub fn value(&self, now: f64) -> f64 {
        self.next
            .filter(|s| now >= s.at)
            .unwrap_or(self.first)
            .value(now)
    }

    pub fn moving(&self, now: f64) -> bool {
        self.next.unwrap_or(self.first).moving(now)
    }

    pub fn done(&self, now: f64) -> bool {
        !self.moving(now)
    }

    pub fn to(&mut self, to: f64, now: f64, duration: f64, curve: Curve, delay: f64) {
        self.to_with_rest(to, now, duration, curve, delay, 0.01);
    }

    pub fn to_with_rest(
        &mut self,
        to: f64,
        now: f64,
        duration: f64,
        curve: Curve,
        delay: f64,
        rest_displacement: f64,
    ) {
        let from = self.value(now);
        let velocity = if matches!(curve, Curve::Spring(_)) {
            (self.value(now + 1e-4) - self.value(now - 1e-4)) / 2e-4
        } else {
            0.
        };
        self.first = Segment {
            from,
            to,
            at: now + delay,
            duration,
            curve,
            velocity,
            rest_displacement,
        };
        self.next = None;
    }

    pub fn to_reduced(&mut self, to: f64, now: f64, duration: f64, curve: Curve, reduced: bool) {
        if reduced {
            self.set(to);
        } else {
            self.to(to, now, duration, curve, 0.);
        }
    }

    pub fn spring_to(
        &mut self,
        to: f64,
        spring: Spring,
        rest_displacement: f64,
        now: f64,
        reduced: bool,
    ) {
        if reduced {
            self.set(to);
        } else if self.target() != to {
            self.to_with_rest(to, now, 1., Curve::Spring(spring), 0., rest_displacement);
        }
    }

    pub fn then(&mut self, to: f64, duration: f64, curve: Curve) {
        self.next = Some(Segment {
            from: self.first.to,
            to,
            at: self.first.at + self.first.duration,
            duration,
            curve,
            velocity: 0.,
            rest_displacement: self.first.rest_displacement,
        });
    }
}

/// Spring entrance + retained eased exit (toasts, peek cards, overlays).
#[derive(Clone, Copy, Debug)]
pub struct EnterExit {
    entered: f64,
    leaving: Option<(f64, f64)>,
    enter: Spring,
    enter_duration: Option<f64>,
    exit_duration: f64,
    exit_curve: Curve,
}

impl EnterExit {
    pub fn new(
        now: f64,
        enter: Spring,
        enter_duration: Option<f64>,
        exit_duration: f64,
        exit_curve: Curve,
    ) -> Self {
        Self {
            entered: now,
            leaving: None,
            enter,
            enter_duration,
            exit_duration,
            exit_curve,
        }
    }

    pub fn value(&self, now: f64, reduced: bool) -> f64 {
        if let Some((at, from)) = self.leaving {
            if reduced {
                return 0.;
            }
            return from * (1. - self.exit_curve.eval((now - at) / self.exit_duration));
        }
        if reduced {
            return 1.;
        }
        let elapsed = (now - self.entered).max(0.);
        if let Some(dur) = self.enter_duration {
            if elapsed >= dur {
                return 1.;
            }
            return 1. + self.enter.displacement(-1., 0., elapsed);
        }
        SpringRun::new(self.enter, 0., 1., 0.).value(elapsed)
    }

    pub fn dismiss(&mut self, now: f64, reduced: bool) {
        if self.leaving.is_none() {
            self.leaving = Some((now, self.value(now, reduced)));
        }
    }

    pub fn gone(&self, now: f64, reduced: bool) -> bool {
        self.leaving
            .is_some_and(|(at, _)| reduced || now - at >= self.exit_duration)
    }

    pub fn moving(&self, now: f64, reduced: bool) -> bool {
        if reduced {
            return false;
        }
        if self.leaving.is_some() {
            return !self.gone(now, false);
        }
        let elapsed = now - self.entered;
        self.enter_duration.map_or_else(
            || !SpringRun::new(self.enter, 0., 1., 0.).done(elapsed),
            |dur| elapsed < dur,
        )
    }
}

/// Elastic drag range with exponential rubber-banding, inverse unstretch, and back-out settle.
#[derive(Clone, Copy, Debug)]
pub struct ElasticRange {
    pub min: f64,
    pub max: f64,
    pub band: f64,
    pub scale: f64,
}

impl ElasticRange {
    pub const fn new(min: f64, max: f64, band: f64, scale: f64) -> Self {
        Self {
            min,
            max,
            band,
            scale,
        }
    }

    pub fn clamp(self, value: f64) -> f64 {
        value.clamp(self.min, self.max)
    }

    pub fn stretch(self, value: f64) -> f64 {
        let band = |over: f64| self.band * (1. - (-over / self.scale).exp());
        if value > self.max {
            self.max + band(value - self.max)
        } else if value < self.min {
            self.min - band(self.min - value)
        } else {
            value
        }
    }

    pub fn unstretch(self, value: f64) -> f64 {
        let undo = |s: f64| -self.scale * (1. - s.min(self.band - 0.01) / self.band).ln();
        if value > self.max {
            self.max + undo(value - self.max)
        } else if value < self.min {
            self.min - undo(self.min - value)
        } else {
            value
        }
    }

    pub fn settle(from: f64, to: f64, elapsed: f64, duration: f64) -> f64 {
        from + (to - from) * Curve::OutBack(1.2).eval(elapsed / duration)
    }
}

/// CSS's cubic-bezier(x1, y1, x2, y2) at `t` in 0…1.
pub fn cubic_bezier(x1: f64, y1: f64, x2: f64, y2: f64, t: f64) -> f64 {
    let t = t.clamp(0., 1.);
    let bez = |a: f64, b: f64, s: f64| {
        let u = 1. - s;
        3. * u * u * s * a + 3. * u * s * s * b + s * s * s
    };
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..40 {
        let mid = (lo + hi) / 2.;
        if bez(x1, x2, mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    bez(y1, y2, (lo + hi) / 2.)
}

pub fn ease_out_cubic(t: f64) -> f64 {
    Curve::OutCubic.eval(t)
}

/// Reanimated's clamped piecewise-linear interpolate.
pub fn interpolate(x: f64, input: &[f64], output: &[f64]) -> f64 {
    let n = input.len().min(output.len());
    if n == 0 {
        return 0.;
    }
    if x <= input[0] {
        return output[0];
    }
    for i in 1..n {
        if x <= input[i] {
            let span = input[i] - input[i - 1];
            let f = if span == 0. {
                1.
            } else {
                (x - input[i - 1]) / span
            };
            return output[i - 1] + (output[i] - output[i - 1]) * f;
        }
    }
    output[n - 1]
}

/// Past `limit`, a value gives less and less.
pub fn rubber_band(value: f64, limit: f64, dimension: f64, coefficient: f64) -> f64 {
    if value <= limit {
        return value;
    }
    limit + (1. - 1. / ((value - limit) * coefficient / dimension + 1.)) * dimension
}

/// Where the swipe capsule's edge sits, `progress` steps in, for a capsule `width` wide.
pub fn capsule_offset(progress: f64, width: f64) -> f64 {
    let limit = width + CAPSULE_INSET;
    rubber_band(progress * limit, limit, limit, 0.15) - width
}

/// The swipe list's nudge past its first or last row.
pub fn list_nudge(dy: f64, count: usize) -> f64 {
    const UNIT: f64 = 75.;
    if count == 0 {
        return 0.;
    }
    let rows = dy / UNIT;
    let last = (count - 1) as f64;
    let past = if rows < 0. {
        rows
    } else if rows > last {
        rows - last
    } else {
        return 0.;
    };
    past.signum() * SWIPE_LIST_ROW * (1. - 1. / (0.1 * past.abs() * UNIT + 1.)) * 0.5
}

// MARK: Download flight

pub const DOWNLOAD_POP_SECONDS: f64 = 0.22;
pub const DOWNLOAD_HANG_SECONDS: f64 = 0.1;
pub const DOWNLOAD_SWOOP_SECONDS: f64 = 0.46;
pub const DOWNLOAD_LAND_SECONDS: f64 = 0.6;
pub const DOWNLOAD_ARRIVAL_SECONDS: f64 =
    DOWNLOAD_POP_SECONDS + DOWNLOAD_HANG_SECONDS + DOWNLOAD_SWOOP_SECONDS;
pub const DOWNLOAD_FLIGHT_SECONDS: f64 = DOWNLOAD_ARRIVAL_SECONDS + DOWNLOAD_LAND_SECONDS;

pub fn download_flight(
    elapsed: f64,
    start: (f64, f64),
    target: (f64, f64),
    end_scale: f64,
) -> Option<FlightFrame> {
    if !(0. ..DOWNLOAD_ARRIVAL_SECONDS).contains(&elapsed) {
        return None;
    }
    let pop = Spring::response(0.32, 0.55);
    let popped = |t: f64| 0.35 + 0.65 * pop.progress(t);
    let lifted = (start.0, start.1 - 14.);
    let swoop_at = DOWNLOAD_POP_SECONDS + DOWNLOAD_HANG_SECONDS;
    if elapsed < swoop_at {
        return Some(FlightFrame {
            x: start.0,
            y: start.1 - 14. * ease_out_cubic(elapsed / DOWNLOAD_POP_SECONDS),
            scale: popped(elapsed),
            opacity: (elapsed / 0.08).min(1.),
        });
    }
    let u = cubic_bezier(
        0.5,
        0.,
        0.9,
        0.45,
        (elapsed - swoop_at) / DOWNLOAD_SWOOP_SECONDS,
    );
    let control = (
        lifted.0 + (target.0 - lifted.0) * 0.25,
        lifted.1.min(target.1) - 120.,
    );
    let quad = |a: f64, c: f64, b: f64| (1. - u).powi(2) * a + 2. * (1. - u) * u * c + u * u * b;
    let from_scale = popped(swoop_at);
    Some(FlightFrame {
        x: quad(lifted.0, control.0, target.0),
        y: quad(lifted.1, control.1, target.1),
        scale: from_scale + (end_scale - from_scale) * u,
        opacity: interpolate(u, &[0., 0.82, 1.], &[1., 1., 0.]),
    })
}

pub fn download_landing(since: f64) -> Option<Landing> {
    if !(0. ..DOWNLOAD_LAND_SECONDS).contains(&since) {
        return None;
    }
    const SQUASH: f64 = 0.07;
    const SQUASHED: f64 = 0.78;
    let glyph_scale = if since < SQUASH {
        1. - (1. - SQUASHED) * ease_out_cubic(since / SQUASH)
    } else {
        SpringRun::new(Spring::response(0.36, 0.38), SQUASHED, 1., 0.).value(since - SQUASH)
    };
    Some(Landing {
        glyph_scale,
        sparks: (since < 0.42).then(|| ease_out_cubic(since / 0.42)),
        glow: (1. - since / 0.4).max(0.).powi(2),
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlightFrame {
    pub x: f64,
    pub y: f64,
    pub scale: f64,
    pub opacity: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Landing {
    pub glyph_scale: f64,
    pub sparks: Option<f64>,
    pub glow: f64,
}

pub const DRAG_CARD: (f64, f64) = (209., 110.);

/// A value eased from `from` to `to` over `duration` seconds after `delay`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tween {
    pub from: f64,
    pub to: f64,
    pub start: f64,
    pub duration: f64,
    pub curve: [f64; 4],
}

pub const SWIPE_EASE: [f64; 4] = [0.25, 0.46, 0.45, 0.94];
pub const EASE_IN: [f64; 4] = [0.42, 0., 1., 1.];

impl Tween {
    pub fn still(value: f64) -> Self {
        Self {
            from: value,
            to: value,
            start: 0.,
            duration: 0.,
            curve: SWIPE_EASE,
        }
    }

    pub fn to(&mut self, to: f64, duration: f64, curve: [f64; 4], now: f64, delay: f64) {
        *self = Self {
            from: self.value(now),
            to,
            start: now + delay,
            duration,
            curve,
        };
    }

    pub fn value(&self, now: f64) -> f64 {
        let t = now - self.start;
        if t <= 0. {
            return self.from;
        }
        if t >= self.duration {
            return self.to;
        }
        self.from + (self.to - self.from) * Curve::Bezier(self.curve).eval(t / self.duration)
    }

    pub fn done(&self, now: f64) -> bool {
        now - self.start >= self.duration
    }
}

// MARK: The swipe capsule

pub const CAPSULE_SIZE: f64 = 72.;
pub const CAPSULE_SIZE_CONFIRMED: f64 = 82.;
pub const CAPSULE_INSET: f64 = 14.;
pub const CAPSULE_ICON: f64 = 28.;
pub const CAPSULE_ICON_CONFIRMED: f64 = 34.;
pub const SWIPE_LIST_ROW: f64 = 38.;
pub const SWIPE_LIST_WIDTH: f64 = 200.;
pub const SWIPE_LIST_PAD: f64 = 8.;
pub const SWIPE_LIST_RADIUS: f64 = 18.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Capsule {
    pub x: f64,
    pub nudge: f64,
    w: Animated,
    h: Animated,
    top: Animated,
    radius: Animated,
    icon: Animated,
    pill: Animated,
    confirm: Tween,
    list: Tween,
    fade: Tween,
    scale: Tween,
    width: f64,
    confirmed: bool,
    listed: bool,
    selected: usize,
    dismissed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CapsuleFrame {
    pub x: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
    pub radius: f64,
    pub icon_scale: f64,
    pub icon_opacity: f64,
    pub confirm: f64,
    pub list: f64,
    pub pill: f64,
    pub opacity: f64,
    pub scale: f64,
}

impl Default for Capsule {
    fn default() -> Self {
        Self::new()
    }
}

impl Capsule {
    pub fn new() -> Self {
        Self {
            x: -CAPSULE_SIZE,
            nudge: 0.,
            w: Animated::at_rest(CAPSULE_SIZE),
            h: Animated::at_rest(CAPSULE_SIZE),
            top: Animated::at_rest(-CAPSULE_SIZE / 2.),
            radius: Animated::at_rest(CAPSULE_SIZE / 2.),
            icon: Animated::at_rest(1.),
            pill: Animated::at_rest(0.),
            confirm: Tween::still(0.),
            list: Tween::still(0.),
            fade: Tween::still(1.),
            scale: Tween::still(1.),
            width: CAPSULE_SIZE,
            confirmed: false,
            listed: false,
            selected: 0,
            dismissed: false,
        }
    }

    fn layout_to(&mut self, w: f64, h: f64, top: f64, radius: f64, spring: Spring, now: f64) {
        self.width = w;
        for (a, to) in [
            (&mut self.w, w),
            (&mut self.h, h),
            (&mut self.top, top),
            (&mut self.radius, radius),
        ] {
            a.spring_to(to, spring, now);
        }
    }

    pub fn follow(&mut self, progress: f64, now: f64) -> bool {
        let tapped = !self.listed && self.set_confirmed(progress >= 1., now);
        self.x = capsule_offset(progress, self.width);
        tapped
    }

    pub fn set_confirmed(&mut self, confirmed: bool, now: f64) -> bool {
        if self.confirmed == confirmed {
            return false;
        }
        self.confirmed = confirmed;
        if !self.listed {
            let s = if confirmed {
                CAPSULE_SIZE_CONFIRMED
            } else {
                CAPSULE_SIZE
            };
            let spring = Spring::response(0.18, 0.7);
            self.layout_to(s, s, -s / 2., s / 2., spring, now);
            let icon = if confirmed {
                CAPSULE_ICON_CONFIRMED / CAPSULE_ICON
            } else {
                1.
            };
            self.icon.spring_to(icon, spring, now);
        }
        self.confirm
            .to(if confirmed { 1. } else { 0. }, 0.18, SWIPE_EASE, now, 0.);
        confirmed
    }

    pub fn show_list(&mut self, rows: usize, now: f64) {
        self.listed = true;
        self.selected = 0;
        self.layout_to(
            SWIPE_LIST_WIDTH,
            rows as f64 * SWIPE_LIST_ROW + SWIPE_LIST_PAD * 2.,
            -SWIPE_LIST_PAD - SWIPE_LIST_ROW / 2.,
            SWIPE_LIST_RADIUS,
            Spring::response(0.22, 0.77),
            now,
        );
        self.list.to(1., 0.22, SWIPE_EASE, now, 0.);
    }

    pub fn select(&mut self, index: usize, nudge: f64, now: f64) -> bool {
        self.nudge = nudge;
        if index == self.selected {
            return false;
        }
        self.selected = index;
        self.pill.spring_to(
            index as f64 * SWIPE_LIST_ROW,
            Spring::response(0.27, 0.9),
            now,
        );
        true
    }

    pub fn flick(&mut self, now: f64) {
        self.x = CAPSULE_INSET;
        self.set_confirmed(true, now);
        self.dismiss(now, 0.12);
    }

    pub fn dismiss(&mut self, now: f64, delay: f64) {
        self.dismissed = true;
        self.fade.to(0., 0.2, EASE_IN, now, delay);
        self.scale.to(0.01, 0.2, EASE_IN, now, delay);
    }

    pub fn dismissed(&self) -> bool {
        self.dismissed
    }
    pub fn gone(&self, now: f64) -> bool {
        self.dismissed && self.fade.done(now)
    }

    pub fn moving(&self, now: f64) -> bool {
        [self.w, self.h, self.top, self.radius, self.icon, self.pill]
            .iter()
            .any(|a| a.moving(now))
            || [self.confirm, self.list, self.fade, self.scale]
                .iter()
                .any(|t| !t.done(now))
    }

    pub fn frame(&self, now: f64) -> CapsuleFrame {
        let (confirm, list) = (self.confirm.value(now), self.list.value(now));
        CapsuleFrame {
            x: self.x,
            top: self.top.value(now) + self.nudge,
            width: self.w.value(now),
            height: self.h.value(now),
            radius: self.radius.value(now).max(0.),
            icon_scale: self.icon.value(now),
            icon_opacity: (0.5 + 0.5 * confirm) * (1. - list),
            confirm,
            list,
            pill: self.pill.value(now),
            opacity: self.fade.value(now).clamp(0., 1.),
            scale: self.scale.value(now).max(0.01),
        }
    }
}

// MARK: The space pager

// Match the trackpad's travel between spaces. Only pulling past an outer edge resists.
const RUBBER_DIMENSION: f64 = 255.;
const RUBBER_COEFFICIENT: f64 = 0.15;
const FLICK_VELOCITY: f64 = 5.;
const SETTLE_RESPONSE: f64 = 0.16;
const HISTORY_WINDOW: f64 = 0.1;

#[derive(Clone, Debug, PartialEq)]
struct Drag {
    start: f64,
    travel: f64,
    lo: usize,
    hi: usize,
    home: usize,
    detent: usize,
    width: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pager {
    pub position: f64,
    pub selected: usize,
    count: usize,
    drag: Option<Drag>,
    history: Vec<(f64, f64)>,
    settle: Option<(SpringRun, f64)>,
}

impl Pager {
    pub fn new(selected: usize, count: usize) -> Self {
        Self {
            position: selected as f64,
            selected,
            count: count.max(1),
            drag: None,
            history: Vec::new(),
            settle: None,
        }
    }

    pub fn sync(&mut self, selected: usize, count: usize) {
        let count = count.max(1);
        if count != self.count {
            self.count = count;
            self.drag = None;
            self.settle = None;
            self.jump(selected.min(count - 1));
        } else if !self.moving() && selected != self.selected {
            self.jump(selected);
        }
    }

    pub fn follow(&mut self, selected: usize, count: usize, now: f64) {
        if count.max(1) != self.count || self.moving() {
            return self.sync(selected, count);
        }
        if selected != self.selected {
            self.step_to(selected, now);
        }
    }

    fn jump(&mut self, index: usize) {
        self.selected = index;
        self.position = index as f64;
    }

    pub fn tracking(&self) -> bool {
        self.drag.is_some()
    }
    pub fn moving(&self) -> bool {
        self.drag.is_some() || self.settle.is_some()
    }

    pub fn begin(&mut self, width: f64) {
        self.settle = None;
        let (home, x, last) = (self.selected, self.position, self.count - 1);
        let lo = home.saturating_sub(1).min(x.floor().max(0.) as usize);
        let hi = (home + 1).max(x.ceil().max(0.) as usize).min(last);
        self.drag = Some(Drag {
            start: x,
            travel: 0.,
            lo,
            hi,
            home,
            detent: (x.round() as usize).clamp(lo, hi),
            width: width.max(1.),
        });
        self.history.clear();
    }

    /// Continue after a missing-lift timeout. Catch the spring where it is,
    /// but keep the whole gesture within one page of where it started.
    pub fn resume(&mut self, width: f64, origin: usize) {
        self.begin(width);
        if let Some(drag) = &mut self.drag {
            drag.lo = drag.lo.max(origin.saturating_sub(1).min(drag.home));
            drag.hi = drag.hi.min((origin + 1).max(drag.home));
        }
    }

    pub fn track(&mut self, travel: f64, now: f64) -> bool {
        let Some(drag) = self.drag.as_mut() else {
            return false;
        };
        let width = drag.width;
        drag.travel = travel;
        let raw = drag.start - travel / width;
        let (lo, hi) = (drag.lo as f64, drag.hi as f64);
        let band =
            |over: f64| rubber_band(over * width, 0., RUBBER_DIMENSION, RUBBER_COEFFICIENT) / width;
        let x = if raw > hi && drag.home < drag.hi {
            hi
        } else if raw < lo && drag.home > drag.lo {
            lo
        } else if raw > hi {
            hi + band(raw - hi)
        } else if raw < lo {
            lo - band(lo - raw)
        } else {
            raw
        };
        self.position = x;
        let time = self.history.last().map_or(now, |(t, _)| now.max(*t));
        self.history.push((time, x));
        self.history.retain(|(t, _)| time - t <= HISTORY_WINDOW);
        let nearest = (x.round() as usize).clamp(drag.lo, drag.hi);
        let ticked = nearest != drag.detent;
        drag.detent = nearest;
        ticked
    }

    fn release_velocity(&self, now: f64) -> f64 {
        let mut recent = self
            .history
            .iter()
            .filter(|(t, _)| now - t <= HISTORY_WINDOW);
        match (recent.next(), recent.next_back()) {
            (Some(a), Some(b)) if b.0 > a.0 => (b.1 - a.1) / (b.0 - a.0),
            _ => 0.,
        }
    }

    pub fn release(&mut self, now: f64, cancelled: bool) {
        self.release_at(now, now, cancelled)
    }

    /// Use the device clock for velocity, even when several queued events arrive
    /// together. The settle runs on the animation clock starting at dispatch.
    pub fn release_at(&mut self, sample: f64, now: f64, cancelled: bool) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        let v = self.release_velocity(sample);
        let mut target = drag.home as f64;
        if !cancelled {
            target = if (v * drag.width).abs() < FLICK_VELOCITY {
                // A new gesture can catch a spring between pages. Measure from
                // the selected space, independent of any unfinished animation.
                drag.home as f64 - (drag.travel / drag.width).round()
            } else if (self.position - drag.start) * v > 0. {
                // A second flick can start before the first spring reaches home.
                drag.home as f64 + v.signum()
            } else if v > 0. {
                self.position.floor() + 1.
            } else {
                self.position.ceil() - 1.
            }
            .clamp(
                drag.home.saturating_sub(1).max(drag.lo) as f64,
                (drag.home + 1).min(drag.hi) as f64,
            );
        }
        self.settle_to(target as usize, v, now);
    }

    pub fn step_to(&mut self, index: usize, now: f64) {
        self.drag = None;
        let v = self
            .settle
            .as_ref()
            .map_or(0., |(run, start)| run.at(now - start).1);
        self.settle_to(index.min(self.count - 1), v, now);
    }

    fn settle_to(&mut self, target: usize, v: f64, now: f64) {
        self.selected = target;
        let d = target as f64 - self.position;
        let toward = if d != 0. && v != 0. && (d > 0.) == (v > 0.) {
            // A critically damped spring overshoots when v exceeds ω times the distance.
            v.signum() * v.abs().min(2. * PI / SETTLE_RESPONSE * d.abs())
        } else {
            0.
        };
        let mut run = SpringRun::new(
            Spring::response(SETTLE_RESPONSE, 1.),
            self.position,
            target as f64,
            toward,
        );
        run.rest_displacement = 0.003;
        run.rest_speed = 0.1;
        self.settle = Some((run, now));
    }

    pub fn frame(&mut self, now: f64) -> bool {
        let Some((run, start)) = self.settle else {
            return self.drag.is_some();
        };
        let t = now - start;
        if run.done(t) {
            self.settle = None;
            self.position = run.to;
            return false;
        }
        self.position = run.at(t).0;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_resumed_swipe_can_reverse_but_cannot_skip_a_second_space() {
        for direction in [-1., 1.] {
            let mut p = Pager::new(1, 4);
            p.begin(220.);
            p.track(-60., 0.);
            p.track(-85., 0.02);
            p.release_at(0.02, 0.37, false);
            assert!(!p.frame(0.9));
            assert_eq!(p.selected, 2);

            p.resume(220., 1);
            p.track(10. * direction, 0.91);
            p.track(140. * direction, 0.97);
            assert!((p.position - 2.) * direction < 0.);
            p.release(0.98, false);
            assert_eq!(p.selected, if direction > 0. { 1 } else { 2 });
        }
    }

    #[test]
    fn a_short_slow_drag_settles_back_home() {
        let mut p = Pager::new(1, 3);
        p.begin(250.);
        assert!(!p.track(-20., 0.));
        p.release(1., false);
        assert_eq!(p.selected, 1);
        assert!(p.moving());
        while p.frame(1.5) {}
        assert_eq!(p.position, 1.);
        assert!(!p.moving());
    }

    #[test]
    fn a_flick_goes_on_to_the_next_space_with_one_tick() {
        let mut p = Pager::new(1, 3);
        p.begin(250.);
        let ticks: usize = (1..=10)
            .map(|i| p.track(-30. * i as f64, i as f64 * 0.01) as usize)
            .sum();
        assert!(p.position > 1.5 && ticks == 1);
        p.release(0.1, false);
        assert_eq!(p.selected, 2);
        let mut t = 0.1;
        while p.frame(t) {
            t += 1. / 60.;
            assert!(p.position <= 2.0001);
        }
        assert_eq!(p.position, 2.);
    }

    #[test]
    fn one_trackpad_sample_moves_the_full_distance_and_settles_promptly() {
        for (start, direction, end) in [(0, -1., 1), (1, 1., 0)] {
            let mut p = Pager::new(start, 2);
            p.begin(228.);
            p.track(120. * direction, 0.);
            assert!(((p.position - start as f64) * 228. + 120. * direction).abs() < 0.001);
            p.release(0.016, false);
            assert_eq!(p.selected, end);
            assert!(!p.frame(0.23));
            assert_eq!(p.position, end as f64);
        }
    }

    #[test]
    fn consecutive_single_sample_swipes_do_not_inherit_the_previous_spring() {
        for (start, direction, end) in [(0, -1., 2), (2, 1., 0)] {
            let mut p = Pager::new(start, 3);
            p.begin(228.);
            p.track(direction * 120., 0.);
            p.release(0.016, false);
            assert_eq!(p.selected, 1);
            assert!(p.frame(0.08));
            p.begin(228.);
            p.track(direction * 120., 0.08);
            p.release(0.096, false);
            assert_eq!(p.selected, end);
            assert!(!p.frame(0.4));
            assert_eq!(p.position, end as f64);
        }
    }

    #[test]
    fn repeated_flicks_advance_even_before_the_previous_spring_lands() {
        for (start, direction, end) in [(0, -1., 2), (2, 1., 0)] {
            let mut p = Pager::new(start, 3);
            p.step_to(1, 0.);
            p.frame(0.05);
            p.begin(250.);
            p.track(10. * direction, 100.);
            p.track(35. * direction, 100.01);
            p.release_at(100.02, 0.08, false);
            assert_eq!(p.selected, end);
            assert!(p.frame(0.09));
            assert!(!p.frame(1.));
            assert_eq!(p.position, end as f64);
        }
    }

    #[test]
    fn a_burst_of_events_cannot_throw_the_page_past_its_target() {
        let mut p = Pager::new(0, 3);
        p.begin(250.);
        p.track(-100., 1.);
        p.track(-480., 1.001);
        p.release(1.002, false);
        p.frame(1.04);
        assert!((0.96..=1.).contains(&p.position));
    }

    #[test]
    fn the_ends_rubber_band_and_never_page_past() {
        let mut p = Pager::new(0, 2);
        p.begin(250.);
        p.track(1000., 0.);
        assert!(p.position < 0. && p.position > -1.1);
        p.release(0.01, false);
        assert_eq!(p.selected, 0);
    }

    #[test]
    fn swiping_before_the_first_space_never_ticks_or_selects_another_page() {
        let mut p = Pager::new(0, 3);
        p.begin(250.);
        for i in 1..=40 {
            assert!(!p.track(10. * i as f64, i as f64 * 0.01));
        }
        p.release(0.41, false);
        assert_eq!(p.selected, 0);
        assert!(!p.frame(2.));
        assert_eq!(p.position, 0.);
        p.begin(250.);
        p.track(-300., 3.);
        p.release(3.1, false);
        assert_eq!(p.selected, 1);
    }

    #[test]
    fn a_download_pops_swoops_and_lands() {
        let (start, target) = ((600., 400.), (20., 780.));
        let pop = download_flight(DOWNLOAD_POP_SECONDS, start, target, 0.36).unwrap();
        assert!(pop.x == 600. && pop.y < 400. && pop.scale > 0.9 && pop.opacity == 1.);
        let mid = download_flight(DOWNLOAD_ARRIVAL_SECONDS - 0.2, start, target, 0.36).unwrap();
        assert!(mid.x < 600. && mid.x > 20.);
        let end = download_flight(DOWNLOAD_ARRIVAL_SECONDS - 1e-4, start, target, 0.36).unwrap();
        assert!((end.x - 20.).abs() < 3. && (end.y - 780.).abs() < 3.);
        assert!((end.scale - 0.36).abs() < 0.01 && end.opacity < 0.01);
        assert!(download_flight(DOWNLOAD_ARRIVAL_SECONDS, start, target, 0.36).is_none());
        let squash = download_landing(0.07).unwrap();
        assert!(squash.glyph_scale < 0.8 && squash.sparks.is_some());
        let bounce = (1..60)
            .filter_map(|i| download_landing(i as f64 / 100.))
            .map(|l| l.glyph_scale)
            .fold(0., f64::max);
        assert!(bounce > 1.02, "springs past its size: {bounce}");
        assert!(download_landing(DOWNLOAD_LAND_SECONDS).is_none());
    }

    #[test]
    fn a_cancelled_drag_goes_home_and_a_step_settles_there() {
        let mut p = Pager::new(1, 3);
        p.begin(250.);
        for i in 1..=10 {
            p.track(-40. * i as f64, i as f64 * 0.01);
        }
        p.release(0.1, true);
        assert_eq!(p.selected, 1);
        p.step_to(0, 0.2);
        assert_eq!(p.selected, 0);
        assert!(p.frame(0.21));
        p.sync(2, 3);
        assert_eq!(p.selected, 0);
        while p.frame(1.) {}
        p.sync(2, 3);
        assert_eq!((p.selected, p.position), (2, 2.));
    }

    #[test]
    fn following_a_switch_slides_through_the_spaces_between() {
        let mut p = Pager::new(0, 3);
        p.follow(2, 3, 0.);
        assert_eq!((p.selected, p.position), (2, 0.));
        assert!(p.moving());
        let mut t = 0.;
        while p.frame(t) {
            t += 1. / 60.;
            assert!((0. ..=2.0001).contains(&p.position));
        }
        assert_eq!(p.position, 2.);
        p.follow(0, 4, t);
        assert_eq!((p.selected, p.position), (0, 0.));
        assert!(!p.moving());
    }
}
