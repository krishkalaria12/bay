//! Settings search's native scrollTo animation (RCTUIKit.m setContentOffset:animated:).

use crate::motion::Tween;

pub fn to(current: f64, target: f64, now: f64) -> Tween {
    let mut motion = Tween::still(current);
    motion.to(target, 0.3, [0.25, 0.1, 0.25, 1.], now, 0.);
    motion
}
