//! Settings search's native scrollTo animation (RCTUIKit.m setContentOffset:animated:).

use crate::motion::Tween;

pub fn to(current: f64, target: f64, now: f64, reduced: bool) -> Tween {
    let mut motion = Tween::still(current);
    if reduced {
        return Tween::still(target);
    }
    motion.to(target, 0.3, [0.25, 0.1, 0.25, 1.], now, 0.);
    motion
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_scroll_uses_the_native_duration_and_curve() {
        let motion = to(0., -600., 1., false);
        assert_eq!(motion.duration, 0.3);
        assert_eq!(motion.curve, [0.25, 0.1, 0.25, 1.]);
        assert_eq!(motion.value(1.), 0.);
        assert!(motion.value(1.15) < -300.);
        assert_eq!(motion.value(1.31), -600.);
    }

    #[test]
    fn reversing_keeps_the_visible_offset_and_reduce_motion_jumps() {
        let first = to(0., -600., 1., false);
        let visible = first.value(1.1);
        let reverse = to(visible, 0., 1.1, false);
        assert_eq!(reverse.value(1.1), visible);
        assert!(reverse.value(1.2) > visible);
        assert_eq!(to(visible, 0., 1.1, true).value(1.1), 0.);
    }
}
