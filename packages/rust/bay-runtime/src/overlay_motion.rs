//! Presence retained through an overlay's exit, reversing from its current opacity when interrupted.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    OutCubic,
    OutQuad,
    InQuad,
    InCubic,
    PageSwitch,
}

#[derive(Clone, Copy, Debug)]
pub struct Presence {
    from: f32,
    to: f32,
    start: f64,
    duration: f64,
    curve: Curve,
}

impl Default for Presence {
    fn default() -> Self {
        Self {
            from: 0.,
            to: 0.,
            start: 0.,
            duration: 0.,
            curve: Curve::OutCubic,
        }
    }
}

impl Presence {
    pub fn at_rest(shown: bool) -> Self {
        let value = if shown { 1. } else { 0. };
        Self {
            from: value,
            to: value,
            ..Self::default()
        }
    }

    pub fn target(&self) -> bool {
        self.to == 1.
    }

    pub fn set(&mut self, shown: bool, duration: f64, curve: Curve, now: f64) {
        let to = if shown { 1. } else { 0. };
        if self.to == to {
            return;
        }
        *self = Self {
            from: self.value(now, false),
            to,
            start: now,
            duration,
            curve,
        };
    }

    pub fn value(&self, now: f64, reduced: bool) -> f32 {
        if reduced || self.duration == 0. {
            return self.to;
        }
        let t = ((now - self.start) / self.duration).clamp(0., 1.) as f32;
        let p = match self.curve {
            Curve::OutCubic => 1. - (1. - t).powi(3),
            Curve::OutQuad => 1. - (1. - t).powi(2),
            Curve::InQuad => t * t,
            Curve::InCubic => t * t * t,
            Curve::PageSwitch => {
                crate::motion::cubic_bezier(0.2, 0.8, 0.2, 1., f64::from(t)) as f32
            }
        };
        self.from + (self.to - self.from) * p
    }

    pub fn moving(&self, now: f64, reduced: bool) -> bool {
        !reduced && self.from != self.to && now - self.start < self.duration
    }

    pub fn visible(&self, now: f64, reduced: bool) -> bool {
        self.target() || self.moving(now, reduced)
    }
}

/// SplitToast's bouncy entrance and retained 220 ms quadratic exit.
#[derive(Clone, Copy, Debug)]
pub struct ToastMotion {
    entered: f64,
    leaving: Option<(f64, f64)>,
}

impl ToastMotion {
    pub fn new(now: f64) -> Self {
        Self {
            entered: now,
            leaving: None,
        }
    }

    pub fn value(&self, now: f64, reduced: bool) -> f64 {
        if let Some((at, from)) = self.leaving {
            if reduced {
                return 0.;
            }
            let t = ((now - at) / 0.220).clamp(0., 1.);
            return from * (1. - t * t);
        }
        if reduced {
            return 1.;
        }
        crate::motion::SpringRun::new(crate::motion::Spring::bouncy(18., 6.), 0., 1., 0.)
            .value(now - self.entered)
    }

    pub fn dismiss(&mut self, now: f64, reduced: bool) {
        if self.leaving.is_none() {
            self.leaving = Some((now, self.value(now, reduced)));
        }
    }

    pub fn gone(&self, now: f64, reduced: bool) -> bool {
        self.leaving
            .is_some_and(|(at, _)| reduced || now - at >= 0.220)
    }

    pub fn moving(&self, now: f64, reduced: bool) -> bool {
        if reduced {
            return false;
        }
        if self.leaving.is_some() {
            return !self.gone(now, false);
        }
        !crate::motion::SpringRun::new(crate::motion::Spring::bouncy(18., 6.), 0., 1., 0.)
            .done(now - self.entered)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_menu_closes_with_cubic_easing_after_119_milliseconds() {
        let mut motion = Presence::at_rest(true);
        motion.set(false, 0.170 * 0.7, Curve::InCubic, 1.);
        assert!((motion.value(1.0595, false) - 0.875).abs() < 1e-5);
        assert!(motion.visible(1.118, false));
        assert!(!motion.visible(1.120, false));
        assert!(!motion.visible(1., true));
    }

    #[test]
    fn toolbar_toggle_starts_at_rest_and_reverses_from_its_displayed_position() {
        let mut motion = Presence::at_rest(true);
        assert_eq!(motion.value(0., false), 1.);
        motion.set(false, 0.150, Curve::OutQuad, 1.);
        assert!((motion.value(1.075, false) - 0.25).abs() < 1e-6);
        let interrupted = motion.value(1.075, false);
        motion.set(true, 0.150, Curve::OutQuad, 1.075);
        assert_eq!(motion.value(1.075, false), interrupted);
        assert_eq!(motion.value(1.2251, false), 1.);
    }

    #[test]
    fn toast_dismissal_continues_from_the_spring_and_retains_the_exit() {
        let mut toast = ToastMotion::new(1.);
        let incoming = toast.value(1.1, false);
        toast.dismiss(1.1, false);
        assert_eq!(toast.value(1.1, false), incoming);
        assert!((toast.value(1.21, false) - incoming * 0.75).abs() < 1e-9);
        assert!(!toast.gone(1.31, false));
        assert!(toast.gone(1.321, false));
        assert!(!toast.moving(1.321, false));
    }

    #[test]
    fn toast_reduce_motion_settles_both_directions_without_waiting() {
        let mut toast = ToastMotion::new(1.);
        assert_eq!(toast.value(1., true), 1.);
        assert!(!toast.moving(1., true));
        toast.dismiss(1., true);
        assert_eq!(toast.value(1., true), 0.);
        assert!(toast.gone(1., true));
    }

    #[test]
    fn dismissal_reverses_at_the_current_value_and_retains_the_exit() {
        let mut p = Presence::default();
        p.set(true, 0.170, Curve::OutCubic, 0.);
        let opening = p.value(0.080, false);
        p.set(false, 0.110, Curve::InQuad, 0.080);
        assert_eq!(p.value(0.080, false), opening);
        assert!(p.visible(0.150, false));
        let closing = p.value(0.150, false);
        p.set(true, 0.170, Curve::OutCubic, 0.150);
        assert_eq!(p.value(0.150, false), closing);
        assert_eq!(p.value(0.320, false), 1.);
    }

    #[test]
    fn reduce_motion_finishes_immediately_and_drops_closed_content() {
        let mut p = Presence::default();
        p.set(true, 0.150, Curve::OutCubic, 0.);
        assert_eq!(p.value(0., true), 1.);
        assert!(!p.moving(0., true));
        p.set(false, 0.120, Curve::PageSwitch, 0.010);
        assert!(!p.visible(0.010, true));
    }
}
