//! The space look's wave and dial as numbers (spaces/themeControls.ts): where the intensity wave runs and where the
//! grain dial points.

use std::f64::consts::TAU;

/// The wave's band height, its full amplitude and its period (spaces/constants.ts).
pub const WAVE_HEIGHT: f64 = 56.;
pub const WAVE_AMPLITUDE: f64 = 9.;
pub const WAVE_PERIOD: f64 = 22.;
/// The dial's size and its steps.
pub const DIAL: f64 = 64.;
pub const DIAL_STEPS: usize = 16;

/// The wave's line from `from` to `to` across a band `height` tall: flat at 0, a full wave at 1 (Zen draws its
/// intensity this way), sampled every `step`.
pub fn wave_points(
    from: f64,
    to: f64,
    height: f64,
    value: f64,
    amplitude: f64,
    period: f64,
    step: f64,
) -> Vec<(f64, f64)> {
    let mid = height / 2.;
    let a = value.clamp(0., 1.) * amplitude;
    let y = |x: f64| mid - ((x - from) / period * TAU).sin() * a;
    let mut points = Vec::new();
    let mut x = from;
    while x < to {
        points.push((x, y(x)));
        x += step;
    }
    points.push((to, y(to)));
    points
}

/// The dial's value for a pointer `dx`, `dy` from its centre: clockwise from the top, snapped to `steps`; a turn is 0.
pub fn dial_value(dx: f64, dy: f64, steps: usize) -> f64 {
    let turn = (dx.atan2(-dy) / TAU + 1.) % 1.;
    let step = (turn * steps as f64).round() as usize % steps;
    step as f64 / steps as f64
}

/// Where on a dial of `radius` a value points, from its centre: clockwise from the top.
pub fn dial_point(value: f64, radius: f64) -> (f64, f64) {
    let angle = value * TAU;
    (angle.sin() * radius, -angle.cos() * radius)
}

/// The dial's step for a value.
pub fn dial_step(value: f64, steps: usize) -> usize {
    (value * steps as f64).round() as usize % steps
}

/// The grain a dial value gives the window (theme.ts customGrain).
pub fn custom_grain(dial: f64) -> f64 {
    dial * 0.12
}
