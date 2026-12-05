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

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn the_wave_is_flat_at_none_and_full_at_one() {
        let flat = wave_points(10., 100., 56., 0., 9., 22., 3.);
        assert!(flat.iter().all(|(_, y)| close(*y, 28.)));
        assert_eq!(flat.first().unwrap().0, 10.);
        assert_eq!(flat.last().unwrap().0, 100.);
        let full = wave_points(10., 100., 56., 1., 9., 22., 3.);
        let top = full.iter().map(|(_, y)| *y).fold(f64::MAX, f64::min);
        assert!((19.0..19.5).contains(&top));
        // Past one is one.
        assert_eq!(full, wave_points(10., 100., 56., 2., 9., 22., 3.));
    }

    #[test]
    fn the_dial_runs_clockwise_from_the_top() {
        assert_eq!(dial_value(0., -10., 16), 0.);
        assert_eq!(dial_value(10., 0., 16), 0.25);
        assert_eq!(dial_value(0., 10., 16), 0.5);
        assert_eq!(dial_value(-10., 0., 16), 0.75);
        // Nearly a full turn snaps back to none.
        assert_eq!(dial_value(-0.1, -10., 16), 0.);
        let (x, y) = dial_point(0.25, 10.);
        assert!(close(x, 10.) && close(y, 0.));
        assert_eq!(dial_step(0.5, 16), 8);
        assert_eq!(dial_step(1., 16), 0);
        assert!(close(custom_grain(0.5), 0.06));
    }
}
