//! Sidebar docking, peeking and resizing (useSidebarDock.ts, usePeek.ts and useResizeDrag.ts).

use crate::motion::ease_out_cubic;

pub const SLIDE_SECONDS: f64 = 0.18;
pub const RESIZE_SECONDS: f64 = 0.26;
const MIN_WIDTH: f64 = 160.;
const MAX_WIDTH: f64 = 400.;
const BAND: f64 = 36.;
const BAND_SCALE: f64 = 90.;

/// A reversible timing run. Retargeting starts at the currently displayed value.
#[derive(Clone, Copy, Debug)]
pub struct Slide {
    from: f64,
    to: f64,
    start: f64,
    duration: f64,
    curve: Option<[f64; 4]>,
}

impl Slide {
    pub fn new(value: f64) -> Self {
        Self {
            from: value,
            to: value,
            start: 0.,
            duration: SLIDE_SECONDS,
            curve: None,
        }
    }

    pub fn with_curve(value: f64, duration: f64, curve: [f64; 4]) -> Self {
        Self {
            duration,
            curve: Some(curve),
            ..Self::new(value)
        }
    }

    pub fn set_target(&mut self, target: f64, now: f64, reduced: bool) {
        if reduced {
            self.from = target;
            self.to = target;
        } else if self.to != target {
            self.from = self.value(now);
            self.to = target;
            self.start = now;
        }
    }

    pub fn value(&self, now: f64) -> f64 {
        let t = ((now - self.start) / self.duration).clamp(0., 1.);
        if t == 0. {
            return self.from;
        }
        if t == 1. {
            return self.to;
        }
        let p = self.curve.map_or_else(
            || ease_out_cubic(t),
            |[x1, y1, x2, y2]| crate::motion::cubic_bezier(x1, y1, x2, y2, t),
        );
        self.from + (self.to - self.from) * p
    }

    pub fn moving(&self, now: f64) -> bool {
        self.from != self.to && now < self.start + self.duration
    }
}

/// The elastic width beyond the saved range.
pub fn rubber_band(width: f64) -> f64 {
    if width > MAX_WIDTH {
        MAX_WIDTH + BAND * (1. - (-(width - MAX_WIDTH) / BAND_SCALE).exp())
    } else if width < MIN_WIDTH {
        MIN_WIDTH - BAND * (1. - (-(MIN_WIDTH - width) / BAND_SCALE).exp())
    } else {
        width
    }
}

/// The pointer width represented by a displayed elastic width, including a grab during settling.
pub fn unstretch(width: f64) -> f64 {
    let undo = |stretch: f64| -BAND_SCALE * (1. - stretch.min(BAND - 0.01) / BAND).ln();
    if width > MAX_WIDTH {
        MAX_WIDTH + undo(width - MAX_WIDTH)
    } else if width < MIN_WIDTH {
        MIN_WIDTH - undo(MIN_WIDTH - width)
    } else {
        width
    }
}

/// An edge dragged outside its range settles with Easing.out(Easing.back(1.2)).
#[derive(Clone, Copy, Debug)]
pub struct Resize {
    from: f64,
    target: f64,
    start: f64,
}

impl Resize {
    pub fn new(width: f64, now: f64) -> Self {
        Self {
            from: width,
            target: width.clamp(MIN_WIDTH, MAX_WIDTH),
            start: now,
        }
    }

    pub fn value(&self, now: f64) -> f64 {
        let t = ((now - self.start) / RESIZE_SECONDS).clamp(0., 1.) - 1.;
        let eased = 1. + t * t * (2.2 * t + 1.2);
        self.from + (self.target - self.from) * eased
    }

    pub fn target(&self) -> f64 {
        self.target
    }

    pub fn moving(&self, now: f64) -> bool {
        self.from != self.target && now < self.start + RESIZE_SECONDS
    }
}
