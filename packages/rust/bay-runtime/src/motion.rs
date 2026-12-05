//! Motion: the React Native app's springs and curves (Reanimated's withSpring and withTiming, swipeMotion.ts,
//! springPresets.ts) and the space pager's physics (SwipeModule.swift's NNPager), as plain functions of time. The app
//! asks for a value at each frame it draws; nothing here keeps a clock.

use std::f64::consts::PI;

/// A spring's constants, as Reanimated takes them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub stiffness: f64,
    pub damping: f64,
    pub mass: f64,
}

impl Spring {
    /// React Native's speed and bounciness (lib/springPresets.ts bouncySpring).
    pub fn bouncy(speed: f64, bounciness: f64) -> Self {
        let b = bounciness / 1.7 / 20. * 0.8;
        let tension = 0.5 + speed / 1.7 / 20. * 199.5;
        let no_bounce = if tension <= 18. {
            0.0007 * tension.powi(3) - 0.031 * tension.powi(2) + 0.64 * tension + 1.28
        } else if tension <= 44. {
            0.000044 * tension.powi(3) - 0.006 * tension.powi(2) + 0.36 * tension + 2.
        } else {
            0.00000045 * tension.powi(3) - 0.000332 * tension.powi(2) + 0.1078 * tension + 5.84
        };
        let blend = 2. * b - b * b;
        let friction = blend * 0.01 + (1. - blend) * no_bounce;
        Self {
            stiffness: (tension - 30.) * 3.62 + 194.,
            damping: (friction - 8.) * 3. + 25.,
            mass: 1.,
        }
    }

    /// SwiftUI's response and damping ratio as stiffness and damping (swipeMotion.ts springParams).
    pub fn response(response: f64, damping_ratio: f64) -> Self {
        Self {
            stiffness: (2. * PI / response).powi(2),
            damping: 4. * PI * damping_ratio / response,
            mass: 1.,
        }
    }

    /// Animated's tension and friction (lib/springPresets.ts tensionSpring).
    pub fn tension(tension: f64, friction: f64) -> Self {
        Self {
            stiffness: (tension - 30.) * 3.62 + 194.,
            damping: (friction - 8.) * 3. + 25.,
            mass: 1.,
        }
    }

    /// How far from 0 toward 1 the spring has come `t` seconds after it's let go at rest: an easing curve that may
    /// overshoot 1.
    pub fn progress(self, t: f64) -> f64 {
        SpringRun::new(self, 0., 1., 0.).value(t)
    }

    fn omega(&self) -> f64 {
        (self.stiffness / self.mass).sqrt()
    }

    fn ratio(&self) -> f64 {
        self.damping / (2. * (self.stiffness * self.mass).sqrt())
    }

    /// How far from its target a spring let go `x0` away at `v0` (units a second) is after `t` seconds.
    pub fn displacement(&self, x0: f64, v0: f64, t: f64) -> f64 {
        let (w, z) = (self.omega(), self.ratio());
        if (z - 1.).abs() < 1e-6 {
            return (x0 + (v0 + w * x0) * t) * (-w * t).exp();
        }
        if z < 1. {
            let wd = w * (1. - z * z).sqrt();
            let decay = (-z * w * t).exp();
            return decay * (x0 * (wd * t).cos() + (v0 + z * w * x0) / wd * (wd * t).sin());
        }
        let root = (z * z - 1.).sqrt();
        let (r1, r2) = (-w * (z - root), -w * (z + root));
        let c2 = (v0 - r1 * x0) / (r2 - r1);
        (x0 - c2) * (r1 * t).exp() + c2 * (r2 * t).exp()
    }
}

/// One spring's run toward `to`, from `from` moving at `velocity` (units a second) when it starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringRun {
    pub spring: Spring,
    pub from: f64,
    pub to: f64,
    pub velocity: f64,
    /// At rest within these (Reanimated's restDisplacementThreshold and restSpeedThreshold).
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

    /// The value `t` seconds in, and its speed.
    pub fn at(&self, t: f64) -> (f64, f64) {
        let x0 = self.from - self.to;
        let x = |t: f64| self.spring.displacement(x0, self.velocity, t.max(0.));
        const H: f64 = 1e-4;
        let v = (x(t + H) - x((t - H).max(0.))) / (t + H - (t - H).max(0.));
        (self.to + x(t), v)
    }

    /// The value `t` seconds in, the target once it has come to rest.
    pub fn value(&self, t: f64) -> f64 {
        if self.done(t) { self.to } else { self.at(t).0 }
    }

    pub fn done(&self, t: f64) -> bool {
        let (x, v) = self.at(t);
        (x - self.to).abs() < self.rest_displacement && v.abs() < self.rest_speed
    }
}

/// A value springing toward its latest target, each new target taken from where it is and how fast it moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Animated {
    run: SpringRun,
    start: f64,
}

impl Animated {
    /// Still at `value`.
    pub fn at_rest(value: f64) -> Self {
        Self {
            run: SpringRun::new(Spring::response(1., 1.), value, value, 0.),
            start: 0.,
        }
    }

    /// Springs to `to` from now (`now` in seconds); the same target again changes nothing.
    pub fn spring_to(&mut self, to: f64, spring: Spring, now: f64) {
        if to == self.run.to && spring == self.run.spring {
            return;
        }
        let (from, velocity) = self.sample(now);
        self.run = SpringRun::new(spring, from, to, velocity);
        self.start = now;
    }

    /// Jumps to `value`, still.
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

/// CSS's cubic-bezier(x1, y1, x2, y2) at `t` in 0…1 (Reanimated's Easing.bezier).
pub fn cubic_bezier(x1: f64, y1: f64, x2: f64, y2: f64, t: f64) -> f64 {
    let t = t.clamp(0., 1.);
    let curve = |a: f64, b: f64, s: f64| {
        let u = 1. - s;
        3. * u * u * s * a + 3. * u * s * s * b + s * s * s
    };
    // The curve's parameter for x = t, by bisection (monotonic in x for 0 ≤ x1, x2 ≤ 1).
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..40 {
        let mid = (lo + hi) / 2.;
        if curve(x1, x2, mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    curve(y1, y2, (lo + hi) / 2.)
}

/// Easing.out(Easing.cubic), as the drag preview's grow uses (Windows.swift DragPreview.animate).
pub fn ease_out_cubic(t: f64) -> f64 {
    1. - (1. - t.clamp(0., 1.)).powi(3)
}

/// Easing.in(Easing.ease): Reanimated's ease is bezier(0.42, 0, 1, 1).
pub fn ease_in(t: f64) -> f64 {
    cubic_bezier(0.42, 0., 1., 1., t)
}

/// Reanimated's interpolate with clamping: `x` along `input`'s stops to `output`'s.
pub fn interpolate(x: f64, input: &[f64], output: &[f64]) -> f64 {
    let n = input.len().min(output.len());
    if n == 0 {
        return 0.;
    }
    if x <= input[0] {
        return output[0];
    }
    if x >= input[n - 1] {
        return output[n - 1];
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

/// Past `limit`, a value gives less and less (swipeMotion.ts rubberBand).
pub fn rubber_band(value: f64, limit: f64, dimension: f64, coefficient: f64) -> f64 {
    if value <= limit {
        return value;
    }
    limit + (1. - 1. / ((value - limit) * coefficient / dimension + 1.)) * dimension
}

/// Where the swipe capsule's edge sits, `progress` steps in, for a capsule `width` wide (swipeMotion.ts
/// capsuleOffset).
pub fn capsule_offset(progress: f64, width: f64) -> f64 {
    const INSET: f64 = 14.;
    let limit = width + INSET;
    rubber_band(progress * limit, limit, limit, 0.15) - width
}

/// The swipe list's nudge past its first or last row (swipeMotion.ts listSelection's nudge).
pub fn list_nudge(dy: f64, count: usize) -> f64 {
    const UNIT: f64 = 75.;
    const ROW: f64 = 38.;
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
        0.
    };
    if past == 0. {
        return 0.;
    }
    let overshoot = past.abs() * UNIT;
    past.signum() * ROW * (1. - 1. / (0.1 * overshoot + 1.)) * 0.5
}

/// A download's icon on its way to the downloads button (DownloadRow.tsx DownloadMagnet): where its centre is, how
/// big, and how opaque, `p` (0…1, already eased) along the arc from `start` to `target`.
pub fn download_flight(p: f64, start: (f64, f64), target: (f64, f64)) -> FlightFrame {
    const STEPS: [f64; 5] = [0., 0.25, 0.5, 0.75, 1.];
    let xs = STEPS.map(|s| start.0 + (target.0 - start.0) * s);
    let ys = STEPS.map(|s| start.1 + (target.1 - start.1) * s - (PI * s).sin() * 90.);
    FlightFrame {
        x: interpolate(p, &STEPS, &xs),
        y: interpolate(p, &STEPS, &ys),
        scale: interpolate(p, &[0., 0.15, 1.], &[0.6, 1.1, 0.3]),
        opacity: interpolate(p, &[0., 0.1, 0.8, 1.], &[0., 1., 1., 0.]),
    }
}

/// The flight's curve and length (DownloadMagnet's withTiming).
pub fn download_flight_progress(elapsed: f64) -> f64 {
    cubic_bezier(0.45, 0., 0.2, 1., elapsed / DOWNLOAD_FLIGHT_SECONDS)
}

pub const DOWNLOAD_FLIGHT_SECONDS: f64 = 0.7;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlightFrame {
    pub x: f64,
    pub y: f64,
    pub scale: f64,
    pub opacity: f64,
}

/// A frame between `from` and `to` (x, y, width, height), `t` along an ease-out (the torn-off tab growing into its
/// window, Windows.swift DragPreview: 0.2 s).
pub fn grow_frame(from: [f64; 4], to: [f64; 4], t: f64) -> [f64; 4] {
    let e = ease_out_cubic(t);
    std::array::from_fn(|i| from[i] + (to[i] - from[i]) * e)
}

pub const GROW_SECONDS: f64 = 0.2;
/// The card a dragged tab shows as (Dia's, Windows.swift DragPreview.card).
pub const DRAG_CARD: (f64, f64) = (209., 110.);

/// A value eased from `from` to `to` over `duration` seconds after `delay` (Reanimated's withTiming, withDelay).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tween {
    pub from: f64,
    pub to: f64,
    pub start: f64,
    pub duration: f64,
    /// The curve's cubic-bezier points.
    pub curve: [f64; 4],
}

/// SwipeOverlay.tsx's EASE.
pub const SWIPE_EASE: [f64; 4] = [0.25, 0.46, 0.45, 0.94];
/// Easing.in(Easing.ease).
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

    /// Eases to `to` from wherever it is at `now`, starting `delay` seconds later.
    pub fn to(&mut self, to: f64, duration: f64, curve: [f64; 4], now: f64, delay: f64) {
        let from = self.value(now);
        *self = Self {
            from,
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
        let [a, b, c, d] = self.curve;
        self.from + (self.to - self.from) * cubic_bezier(a, b, c, d, t / self.duration)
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

/// The capsule a swipe across the page pulls in (SwipeOverlay.tsx's capsule values): its frame springs as it is
/// confirmed and as its history list opens, the list's pill springs to the row picked, and letting go fades and
/// shrinks it. `top` is from the page's middle.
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

/// One frame of the capsule.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CapsuleFrame {
    pub x: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
    pub radius: f64,
    /// The arrow's scale, its opacity, and the light wash a confirmed capsule takes.
    pub icon_scale: f64,
    pub icon_opacity: f64,
    pub confirm: f64,
    /// The list's appearance (0…1) and its pill's place from the first row.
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
        self.w.spring_to(w, spring, now);
        self.h.spring_to(h, spring, now);
        self.top.spring_to(top, spring, now);
        self.radius.spring_to(radius, spring, now);
    }

    /// The fingers `progress` steps in: the capsule's edge follows, and it confirms at one step. True when it just
    /// confirmed (a level-change tap).
    pub fn follow(&mut self, progress: f64, now: f64) -> bool {
        let tapped = !self.listed && self.set_confirmed(progress >= 1., now);
        self.x = capsule_offset(progress, self.width);
        tapped
    }

    /// True when it became confirmed.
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

    /// The history list opens in the capsule's place, `rows` long.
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

    /// The list's row picked, and its nudge past an end; true when the pick moved (an alignment tap).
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

    /// A quick flick: in at once, confirmed, and gone a moment later.
    pub fn flick(&mut self, now: f64) {
        self.x = CAPSULE_INSET;
        self.set_confirmed(true, now);
        self.dismiss(now, 0.12);
    }

    /// Let go: it fades and shrinks away after `delay` seconds.
    pub fn dismiss(&mut self, now: f64, delay: f64) {
        self.dismissed = true;
        self.fade.to(0., 0.2, EASE_IN, now, delay);
        self.scale.to(0.01, 0.2, EASE_IN, now, delay);
    }

    pub fn dismissed(&self) -> bool {
        self.dismissed
    }

    /// Gone: dismissed and faded out.
    pub fn gone(&self, now: f64) -> bool {
        self.dismissed && self.fade.done(now)
    }

    /// Anything still moving at `now`.
    pub fn moving(&self, now: f64) -> bool {
        [self.w, self.h, self.top, self.radius, self.icon, self.pill]
            .iter()
            .any(|a| a.moving(now))
            || [self.confirm, self.list, self.fade, self.scale]
                .iter()
                .any(|t| !t.done(now))
    }

    pub fn frame(&self, now: f64) -> CapsuleFrame {
        let confirm = self.confirm.value(now);
        let list = self.list.value(now);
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

/// Dia's pager (SwipeModule.swift): fingers move the spaces at half speed, a 255-point rubber band at the ends, a
/// flick of 5 points a second, and a quarter-second critically damped settle.
const TRACKING_SCALE: f64 = 0.5;
const RUBBER_DIMENSION: f64 = 255.;
const RUBBER_COEFFICIENT: f64 = 0.15;
const FLICK_VELOCITY: f64 = 5.;
const SETTLE_RESPONSE: f64 = 0.25;
const HISTORY_WINDOW: f64 = 0.1;

fn pager_band(value: f64) -> f64 {
    (1. - 1. / (value * RUBBER_COEFFICIENT / RUBBER_DIMENSION + 1.)) * RUBBER_DIMENSION
}

#[derive(Clone, Debug, PartialEq)]
struct Drag {
    start: f64,
    lo: usize,
    hi: usize,
    home: usize,
    detent: usize,
    width: f64,
}

/// The spaces a window pages between (NNPager), in absolute space indexes: `position` follows two fingers and then
/// settles on `selected`.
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

    /// The store's space, chosen elsewhere (a click, a key): the pager jumps there once it isn't moving.
    pub fn sync(&mut self, selected: usize, count: usize) {
        let count = count.max(1);
        if count != self.count {
            self.count = count;
            self.drag = None;
            self.settle = None;
            self.jump(selected.min(count - 1));
        } else if self.drag.is_none() && self.settle.is_none() && selected != self.selected {
            self.jump(selected);
        }
    }

    fn jump(&mut self, index: usize) {
        self.selected = index;
        self.position = index as f64;
    }

    pub fn tracking(&self) -> bool {
        self.drag.is_some()
    }

    /// Following fingers or settling.
    pub fn moving(&self) -> bool {
        self.drag.is_some() || self.settle.is_some()
    }

    /// Fingers down to drag across `width` points: a settle is caught where it is.
    pub fn begin(&mut self, width: f64) {
        self.settle = None;
        let home = self.selected;
        let x = self.position;
        let last = self.count - 1;
        let lo = home.saturating_sub(1).min(x.floor().max(0.) as usize);
        let hi = (home + 1).max(x.ceil().max(0.) as usize).min(last);
        let detent = (x.round().max(0.) as usize).clamp(lo, hi);
        self.drag = Some(Drag {
            start: x,
            lo,
            hi,
            home,
            detent,
            width: width.max(1.),
        });
        self.history.clear();
    }

    /// The fingers `travel` points from where they began (positive toward the space before) at `now` seconds; true
    /// when the nearest space changed (a haptic tick).
    pub fn track(&mut self, travel: f64, now: f64) -> bool {
        let Some(drag) = self.drag.as_mut() else {
            return false;
        };
        let width = drag.width;
        let raw = drag.start - travel * TRACKING_SCALE / width;
        let (lo, hi) = (drag.lo as f64, drag.hi as f64);
        let x = if raw > hi {
            hi + pager_band((raw - hi) * width) / width
        } else if raw < lo {
            lo - pager_band((lo - raw) * width) / width
        } else {
            raw
        };
        self.position = x;
        let time = self.history.last().map_or(now, |(t, _)| now.max(*t));
        self.history.push((time, x));
        self.history.retain(|(t, _)| time - t <= HISTORY_WINDOW);
        let nearest = (x.round().max(0.) as usize).clamp(drag.lo, drag.hi);
        if nearest != drag.detent {
            drag.detent = nearest;
            return true;
        }
        false
    }

    /// Spaces a second over the last tenth of a second.
    fn release_velocity(&self, now: f64) -> f64 {
        let recent: Vec<_> = self
            .history
            .iter()
            .filter(|(t, _)| now - t <= HISTORY_WINDOW)
            .collect();
        match (recent.first(), recent.last()) {
            (Some(a), Some(b)) if recent.len() >= 2 && b.0 > a.0 => (b.1 - a.1) / (b.0 - a.0),
            _ => 0.,
        }
    }

    /// The fingers lift at `now`: a flick goes on to the next space its way, else the nearest one; the space it
    /// settles on is `selected` at once.
    pub fn release(&mut self, now: f64, cancelled: bool) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        let v = self.release_velocity(now);
        let mut target = drag.home as f64;
        if !cancelled {
            let flick = (v * drag.width).abs() >= FLICK_VELOCITY;
            target = if !flick {
                self.position.round()
            } else if v > 0. {
                self.position.floor() + 1.
            } else {
                self.position.ceil() - 1.
            };
            let lo = drag.home.saturating_sub(1) as f64;
            let hi = ((drag.home + 1).min(self.count - 1)) as f64;
            target = target.clamp(lo, hi).max(0.);
        }
        self.settle_to(target as usize, v, now);
    }

    /// Settles on `index` from wherever it is (a wheel's step, a switch).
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
            v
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

    /// The settle's frame at `now`; false once it has landed.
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

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn tension_springs_match_animateds_conversion() {
        let s = Spring::tension(120., 5.);
        assert!(close(s.stiffness, 519.8));
        assert!(close(s.damping, 16.));
        assert_eq!(s.progress(0.), 0.);
        assert!(
            (0..60).any(|i| s.progress(f64::from(i) / 60.) > 1.),
            "it overshoots"
        );
        assert_eq!(s.progress(2.), 1.);
    }

    #[test]
    fn spring_params_match_swipe_motion() {
        let s = Spring::response(0.18, 0.7);
        assert!(close(s.stiffness, (2. * PI / 0.18).powi(2)));
        assert!(close(s.damping, 4. * PI * 0.7 / 0.18));
        assert!(close(s.ratio(), 0.7));
    }

    #[test]
    fn a_spring_starts_where_it_was_and_lands_on_its_target() {
        for ratio in [0.5, 0.7, 1., 1.4] {
            let run = SpringRun::new(Spring::response(0.25, ratio), 72., 82., 0.);
            assert!(close(run.at(0.).0, 72.));
            assert!(!run.done(0.01));
            assert!(run.done(2.), "ratio {ratio}");
            assert_eq!(run.value(2.), 82.);
        }
    }

    #[test]
    fn an_underdamped_spring_overshoots_and_a_critical_one_does_not() {
        let under = SpringRun::new(Spring::response(0.3, 0.5), 0., 1., 0.);
        let peak = (0..300)
            .map(|i| under.at(i as f64 / 300.).0)
            .fold(f64::MIN, f64::max);
        assert!(peak > 1.05);
        let critical = SpringRun::new(Spring::response(0.3, 1.), 0., 1., 0.);
        let peak = (0..300)
            .map(|i| critical.at(i as f64 / 300.).0)
            .fold(f64::MIN, f64::max);
        assert!(peak <= 1. + 1e-9);
    }

    #[test]
    fn the_pager_settle_matches_nnpager() {
        // NNPager.step: x = (x0 + (v + ωx0)t)e^(-ωt), ω = 2π/0.25.
        let w = 2. * PI / 0.25;
        let run = SpringRun::new(Spring::response(0.25, 1.), 0.6, 1., 2.);
        let x0 = -0.4;
        let t = 0.05;
        let want = 1. + (x0 + (2. + w * x0) * t) * (-w * t).exp();
        assert!(close(run.at(t).0, want));
    }

    #[test]
    fn a_retarget_keeps_the_value_and_speed() {
        let mut a = Animated::at_rest(0.);
        a.spring_to(100., Spring::response(0.2, 0.8), 0.);
        let mid = a.value(0.05);
        assert!(mid > 0. && mid < 100.);
        a.spring_to(50., Spring::response(0.2, 0.8), 0.05);
        assert!(close(a.value(0.05), mid));
        assert!(a.moving(0.06));
        assert_eq!(a.value(3.), 50.);
        assert!(!a.moving(3.));
    }

    #[test]
    fn bezier_curves_end_at_their_ends() {
        assert!(close(cubic_bezier(0.2, 0.8, 0.2, 1., 0.), 0.));
        assert!(close(cubic_bezier(0.2, 0.8, 0.2, 1., 1.), 1.));
        // A linear curve is the identity.
        assert!(close(cubic_bezier(0., 0., 1., 1., 0.3), 0.3));
        // Leaves fast: past halfway at a quarter of the time.
        assert!(cubic_bezier(0.2, 0.8, 0.2, 1., 0.25) > 0.5);
        assert!(ease_in(0.25) < 0.25);
    }

    #[test]
    fn interpolate_clamps_and_follows_stops() {
        assert_eq!(interpolate(-1., &[0., 1.], &[10., 20.]), 10.);
        assert_eq!(interpolate(2., &[0., 1.], &[10., 20.]), 20.);
        assert!(close(
            interpolate(0.5, &[0., 0.1, 0.8, 1.], &[0., 1., 1., 0.]),
            1.
        ));
        assert!(close(
            interpolate(0.9, &[0., 0.1, 0.8, 1.], &[0., 1., 1., 0.]),
            0.5
        ));
    }

    #[test]
    fn the_capsule_comes_in_from_its_edge_and_rubber_bands() {
        assert!(close(capsule_offset(0., 72.), -72.));
        assert!(close(capsule_offset(1., 72.), 14.));
        let far = capsule_offset(3., 72.);
        assert!(far > 14. && far < 14. + 86.);
    }

    #[test]
    fn the_list_nudges_only_past_its_ends() {
        assert_eq!(list_nudge(75., 3), 0.);
        assert!(list_nudge(-30., 3) < 0.);
        assert!(list_nudge(300., 3) > 0.);
        assert!(list_nudge(1e6, 3) < 19.);
    }

    #[test]
    fn the_download_flies_in_an_arc_and_fades() {
        let start = (500., 400.);
        let target = (20., 700.);
        let first = download_flight(0., start, target);
        assert_eq!((first.x, first.y, first.opacity), (500., 400., 0.));
        let mid = download_flight(0.5, start, target);
        assert!(close(mid.x, 260.));
        assert!(close(mid.y, 550. - 90.));
        assert_eq!(mid.opacity, 1.);
        let end = download_flight(1., start, target);
        assert_eq!((end.x, end.y, end.opacity, end.scale), (20., 700., 0., 0.3));
        assert!(close(download_flight_progress(0.7), 1.));
    }

    #[test]
    fn a_torn_off_tab_grows_into_its_window() {
        let from = [100., 100., 209., 110.];
        let to = [0., 0., 1200., 800.];
        assert_eq!(grow_frame(from, to, 0.), from);
        assert_eq!(grow_frame(from, to, 1.), to);
        assert!(grow_frame(from, to, 0.5)[2] > (209. + 1200.) / 2.);
    }

    #[test]
    fn a_short_slow_drag_settles_back_home() {
        let mut p = Pager::new(1, 3);
        p.begin(250.);
        assert!(!p.track(-20., 0.));
        // Held still a while before lifting: no flick.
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
        let mut ticks = 0;
        for i in 1..=10 {
            ticks += p.track(-30. * i as f64, i as f64 * 0.01) as usize;
        }
        assert!(p.position > 1.5);
        assert_eq!(ticks, 1);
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
    fn the_ends_rubber_band_and_never_page_past() {
        let mut p = Pager::new(0, 2);
        p.begin(250.);
        p.track(1000., 0.);
        assert!(p.position < 0. && p.position > -1.1);
        p.release(0.01, false);
        assert_eq!(p.selected, 0);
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
        // Moving: a selection made elsewhere waits.
        assert_eq!(p.selected, 0);
        while p.frame(1.) {}
        p.sync(2, 3);
        assert_eq!((p.selected, p.position), (2, 2.));
    }
    #[test]
    fn the_capsule_springs_bigger_when_confirmed_and_fades_when_let_go() {
        let mut c = Capsule::new();
        assert!(!c.follow(0.5, 0.));
        assert_eq!(c.frame(0.).width, CAPSULE_SIZE);
        assert!(c.follow(1.2, 0.1));
        // Springs, not jumps.
        let early = c.frame(0.12).width;
        assert!(early > CAPSULE_SIZE && early < CAPSULE_SIZE_CONFIRMED + 3.);
        assert!(c.moving(0.12));
        assert!((c.frame(2.).width - CAPSULE_SIZE_CONFIRMED).abs() < 0.01);
        assert!((c.frame(2.).icon_scale - 34. / 28.).abs() < 0.01);
        assert!(!c.follow(1.5, 2.));
        c.dismiss(2., 0.);
        assert!(!c.gone(2.1));
        assert!(c.gone(2.21));
        assert!(c.frame(2.21).opacity < 0.01);
    }

    #[test]
    fn the_list_grows_from_the_capsule_and_its_pill_follows_the_pick() {
        let mut c = Capsule::new();
        c.follow(1.1, 0.);
        c.show_list(4, 0.5);
        assert!(c.frame(0.5).width < SWIPE_LIST_WIDTH);
        let open = c.frame(2.);
        assert!((open.width - SWIPE_LIST_WIDTH).abs() < 0.01);
        assert!((open.height - (4. * SWIPE_LIST_ROW + 16.)).abs() < 0.01);
        assert_eq!(open.list, 1.);
        assert_eq!(open.icon_opacity, 0.);
        assert!(!c.select(0, 0., 2.));
        assert!(c.select(2, 0., 2.));
        assert!(c.frame(2.05).pill < 2. * SWIPE_LIST_ROW);
        assert!((c.frame(4.).pill - 2. * SWIPE_LIST_ROW).abs() < 0.01);
    }

    #[test]
    fn a_flick_shows_confirmed_then_leaves_after_a_moment() {
        let mut c = Capsule::new();
        c.flick(0.);
        assert_eq!(c.frame(0.).x, CAPSULE_INSET);
        assert_eq!(c.frame(0.1).opacity, 1.);
        assert!(c.frame(0.25).opacity < 1.);
        assert!(c.gone(0.33));
    }
}
