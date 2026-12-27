//! Sidebar docking, peeking and resizing (useSidebarDock.ts, usePeek.ts and useResizeDrag.ts).

use crate::motion::ease_out_cubic;

pub const SLIDE_SECONDS: f64 = 0.18;
/// The window's edge to the sidebar while it's over the page.
pub const PEEK_INSET: f32 = 6.;
pub const RESIZE_SECONDS: f64 = 0.26;
const MIN_WIDTH: f64 = 160.;
const MAX_WIDTH: f64 = 400.;
const BAND: f64 = 36.;
const BAND_SCALE: f64 = 90.;

/// Geometry shared by the sidebar and the window controls in its header.
/// The inset is measured from the docked edge and goes negative as it slides out.
#[derive(Clone, Copy, Debug)]
pub struct SidebarFrame {
    pub inset: f32,
    pub opacity: f32,
}

impl SidebarFrame {
    pub fn dock(progress: f32, width: f32, gutter: f32) -> Self {
        Self {
            inset: -(1. - progress) * (width - gutter),
            opacity: (progress / 0.6).clamp(0., 1.),
        }
    }

    pub fn peek(progress: f32, width: f32) -> Self {
        Self {
            inset: PEEK_INSET - (1. - progress) * (width + 2. * PEEK_INSET),
            opacity: progress,
        }
    }

    /// The slid-out sidebar on its way into the window's frame: this frame at 0, docked at 1.
    pub fn settling(self, progress: f32) -> Self {
        Self {
            inset: self.inset * (1. - progress),
            opacity: self.opacity + (1. - self.opacity) * progress,
        }
    }

    pub fn left(self, right: bool, viewport: f32, width: f32) -> f32 {
        if right {
            viewport - self.inset - width
        } else {
            self.inset
        }
    }
}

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

/// Docking the sidebar while it's slid out over the page: it goes to its place from where it is, rather than leaving
/// and sliding in again. Holds how far the dock's slide was when it set off.
#[derive(Clone, Copy, Debug, Default)]
pub struct Settling(Option<f32>);

impl Settling {
    /// The dock's slide this frame: its progress, whether it's moving, and whether the sidebar is slid out as it
    /// opens. The answer is how far along the way in the sidebar is, or None when it isn't on it.
    pub fn follow(&mut self, dock: f32, moving: bool, opening_slid_out: bool) -> Option<f32> {
        if !moving {
            self.0 = None;
        } else if opening_slid_out && self.0.is_none() {
            self.0 = Some(dock);
        }
        self.0
            .map(|from| ((dock - from) / (1. - from).max(f32::EPSILON)).clamp(0., 1.))
    }
}

/// A sidebar swipe across the boundary between the Library and the first Space.
/// Keep the Space selected throughout, even when the Library fills the sidebar.
#[derive(Clone, Copy, Debug)]
pub struct LibrarySwipe {
    pub from_library: bool,
    start: f64,
    width: f64,
}

impl LibrarySwipe {
    pub fn new(from_library: bool, start: f64, width: f64) -> Self {
        Self {
            from_library,
            start,
            width: width.max(1.),
        }
    }

    /// A swipe from the first Space can reverse into the next Space before lift.
    pub fn owns(self, travel: f64) -> bool {
        self.from_library || travel >= 0.
    }

    pub fn progress(self, travel: f64) -> f64 {
        (self.start + travel / self.width).clamp(0., 1.)
    }

    /// Require deliberate travel, capped at one history swipe on wider sidebars.
    /// Use the same distance in both directions, even as the Library expands.
    pub fn commits(self, travel: f64, cancelled: bool) -> bool {
        let toward = if self.from_library { -travel } else { travel };
        !cancelled && toward >= (self.width / 3.).min(crate::history::SWIPE_UNIT)
    }

    pub fn short_swipe(self, travel: f64) -> bool {
        travel.abs() < self.width * 0.5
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

#[cfg(test)]
mod frame_tests {
    use super::*;

    #[test]
    fn library_follows_travel_and_only_commits_a_completed_swipe() {
        for (open, direction) in [(false, 1.), (true, -1.)] {
            let start = if open { 1. } else { 0. };
            let drag = LibrarySwipe::new(open, start, 200.);
            assert!(drag.owns(5.));
            assert_eq!(drag.owns(-150.), open);
            assert_eq!(drag.progress(direction * 50.), start + direction * 0.25);
            assert_eq!(drag.progress(direction * 300.), 1. - start);
            assert_eq!(drag.progress(-direction * 50.), start);
            assert!(!drag.commits(direction * 50., false));
            assert!(!drag.commits(-direction * 150., false));
            assert!(!drag.commits(direction * 150., true));
            assert!(drag.commits(direction * 75., false));
        }
    }

    #[test]
    fn library_swipes_cross_in_both_directions_without_dragging_half_the_sidebar() {
        for (open, direction) in [(false, 1.), (true, -1.)] {
            for (width, threshold) in [(180., 60.), (225., 75.), (400., 75.)] {
                let drag = LibrarySwipe::new(open, f64::from(open), width);
                assert!(!drag.commits(direction * (threshold - 1.), false));
                assert!(drag.commits(direction * threshold, false));
                assert!(drag.short_swipe(direction * threshold));
                assert!(!drag.short_swipe(direction * width / 2.));
                assert!(!drag.commits(direction * threshold, true));
                assert!(!drag.commits(-direction * threshold, false));
            }
        }
    }

    #[test]
    fn closing_and_reversing_keep_the_header_on_the_sliding_edge() {
        let mut slide = Slide::new(1.);
        slide.set_target(0., 0., false);
        let halfway = slide.value(0.09);
        slide.set_target(1., 0.09, false);
        assert_eq!(slide.value(0.09), halfway);
        for progress in [1., halfway as f32, 0.] {
            let dock = SidebarFrame::dock(progress, 250., 7.);
            let peek = SidebarFrame::peek(progress, 250.);
            for frame in [dock, peek] {
                assert_eq!(frame.left(false, 1000., 250.), frame.inset);
                assert_eq!(frame.left(true, 1000., 250.), 750. - frame.inset);
                assert_eq!(frame.opacity == 0., progress == 0.);
            }
        }
    }

    #[test]
    fn docking_while_slid_out_starts_there_and_ends_docked() {
        let mut dock = Slide::new(0.);
        let mut settling = Settling::default();
        let out = SidebarFrame::peek(1., 250.);
        dock.set_target(1., 0., false);
        let mut last = out.inset;
        for step in 0..=6 {
            let now = f64::from(step) * SLIDE_SECONDS / 6.;
            let on_way = settling.follow(dock.value(now) as f32, dock.moving(now), step == 0);
            let Some(progress) = on_way else {
                assert_eq!(step, 6);
                break;
            };
            let frame = out.settling(progress);
            assert!(frame.inset <= last && frame.inset >= 0.);
            assert_eq!(frame.opacity, 1.);
            last = frame.inset;
        }
        assert!(last < 1.);
    }

    #[test]
    fn docking_with_nothing_slid_out_slides_in_from_the_edge() {
        assert_eq!(Settling::default().follow(0.3, true, false), None);
    }

    #[test]
    fn docking_again_part_way_goes_on_from_the_slid_out_frame() {
        let mut settling = Settling::default();
        assert_eq!(settling.follow(0.5, true, true), Some(0.));
        assert_eq!(settling.follow(0.75, true, true), Some(0.5));
        assert_eq!(settling.follow(1., false, true), None);
    }

    #[test]
    fn the_last_peek_frame_and_reduced_motion_hide_the_controls_immediately() {
        for reduced in [false, true] {
            let mut slide = Slide::new(1.);
            slide.set_target(0., 0., reduced);
            let end = if reduced { 0. } else { SLIDE_SECONDS };
            let frame = SidebarFrame::peek(slide.value(end) as f32, 250.);
            assert!(!slide.moving(end));
            assert_eq!(frame.opacity, 0.);
            assert!(frame.left(true, 1000., 250.) >= 1000.);
        }
    }
}
