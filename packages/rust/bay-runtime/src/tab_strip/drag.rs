//! TabStrip.tsx stripDrag and tabStripReorder.ts, sampled by the host's frame clock.

use crate::motion::{Spring, SpringRun, Tween};

const SLIDE: Spring = Spring {
    stiffness: 8100.,
    damping: 180.,
    mass: 1.,
};
const OUT_CUBIC: [f64; 4] = [1. / 3., 1., 2. / 3., 1.];

/// TabStrip.tsx incomingIndex keeps a foreign drop after pinned groups, with24pt slack below the strip.
pub fn incoming_index(slots: &[(f64, f64, bool)], x: f64, y: f64) -> Option<usize> {
    if !(0. ..=66.).contains(&y) {
        return None;
    }
    let mut index = slots
        .iter()
        .filter(|(left, width, _)| left + width / 2. < x)
        .count();
    while index < slots.len() && slots[index].2 {
        index += 1;
    }
    Some(index)
}

#[derive(Clone, Debug)]
pub struct Slot {
    pub key: String,
    pub left: f64,
    pub width: f64,
    pub margin_left: f64,
    pub margin_right: f64,
}

/// Re-lays out the same slots after a move, retaining each slot's own outer margins.
pub fn offsets(slots: &[Slot], from: usize, to: usize) -> Vec<f64> {
    if slots.is_empty() || from >= slots.len() || to >= slots.len() {
        return vec![0.; slots.len()];
    }
    let gap = slots.get(1).map_or(0., |next| {
        next.left - slots[0].left - slots[0].width - slots[0].margin_right - next.margin_left
    });
    let mut order: Vec<usize> = (0..slots.len()).filter(|i| *i != from).collect();
    order.insert(to, from);
    let mut x = slots[0].left - slots[0].margin_left;
    let mut result = vec![0.; slots.len()];
    for index in order {
        let slot = &slots[index];
        x += slot.margin_left;
        result[index] = x - slot.left;
        x += slot.width + slot.margin_right + gap;
    }
    result
}

#[derive(Clone, Copy, Debug)]
struct Slide {
    run: SpringRun,
    at: f64,
}
impl Slide {
    fn still(value: f64) -> Self {
        Self {
            run: SpringRun::new(SLIDE, value, value, 0.),
            at: 0.,
        }
    }
    fn value(&self, now: f64) -> f64 {
        self.run.value(now - self.at)
    }
    fn done(&self, now: f64) -> bool {
        self.run.done(now - self.at)
    }
    fn to(&mut self, value: f64, now: f64, reduced: bool) {
        if reduced {
            *self = Self::still(value);
            return;
        }
        if self.run.to == value {
            return;
        }
        let (from, velocity) = if self.done(now) {
            (self.run.to, 0.)
        } else {
            self.run.at(now - self.at)
        };
        let mut run = SpringRun::new(SLIDE, from, value, velocity);
        run.rest_displacement = 0.25;
        *self = Self { run, at: now };
    }
}

pub struct Reorder {
    pub slots: Vec<Slot>,
    pub from: usize,
    pub to: usize,
    pub settling: bool,
    pub cancelled: bool,
    shifts: Vec<Slide>,
    dx: Slide,
    lift: Tween,
    lifted: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub offset: f64,
    pub lift: f64,
    pub raised: bool,
}

impl Reorder {
    pub fn new(slots: Vec<Slot>, from: usize) -> Self {
        let shifts = vec![Slide::still(0.); slots.len()];
        Self {
            slots,
            from,
            to: from,
            settling: false,
            cancelled: false,
            shifts,
            dx: Slide::still(0.),
            lift: Tween::still(0.),
            lifted: false,
        }
    }
    pub fn travel(&mut self, dx: f64, lifted: bool, now: f64, reduced: bool) {
        self.travel_bounded(dx, lifted, None, now, reduced);
    }
    pub fn travel_bounded(
        &mut self,
        dx: f64,
        lifted: bool,
        range: Option<(f64, f64)>,
        now: f64,
        reduced: bool,
    ) {
        if self.settling || self.from >= self.slots.len() {
            return;
        }
        if lifted != self.lifted {
            self.lifted = lifted;
            if reduced {
                self.lift = Tween::still(if lifted { 1. } else { 0. });
            } else {
                self.lift
                    .to(if lifted { 1. } else { 0. }, 0.15, OUT_CUBIC, now, 0.);
            }
        }
        let first = &self.slots[0];
        let last = &self.slots[self.slots.len() - 1];
        let dragged = &self.slots[self.from];
        if !lifted {
            let (min, max) = range.unwrap_or((
                first.left - dragged.left,
                last.left + last.width - dragged.left - dragged.width,
            ));
            self.dx = Slide::still(dx.clamp(min, max));
        }
        let lefts: Vec<f64> = self.slots.iter().map(|s| s.left).collect();
        let widths: Vec<f64> = self.slots.iter().map(|s| s.width).collect();
        self.to = if lifted {
            self.from
        } else {
            super::drop_index(&lefts, &widths, self.from, dx)
        };
        self.room(self.to, now, reduced);
    }
    fn room(&mut self, to: usize, now: f64, reduced: bool) {
        for (index, offset) in offsets(&self.slots, self.from, to).into_iter().enumerate() {
            if index != self.from {
                self.shifts[index].to(offset, now, reduced);
            }
        }
    }
    pub fn release(&mut self, cancel: bool, now: f64, reduced: bool) {
        if self.settling {
            return;
        }
        self.cancelled = cancel || self.lifted;
        if self.cancelled {
            self.to = self.from;
            self.room(self.from, now, reduced);
        }
        self.lifted = false;
        if reduced {
            self.lift = Tween::still(0.);
        } else {
            self.lift.to(0., 0.15, OUT_CUBIC, now, 0.);
        }
        let target = offsets(&self.slots, self.from, self.to)
            .get(self.from)
            .copied()
            .unwrap_or(0.);
        self.dx.to(target, now, reduced);
        self.settling = true;
    }
    pub fn frame(&self, key: &str, now: f64) -> Frame {
        let index = self.slots.iter().position(|s| s.key == key);
        match index {
            Some(index) if index == self.from => Frame {
                offset: self.dx.value(now),
                lift: self.lift.value(now),
                raised: true,
            },
            Some(index) => Frame {
                offset: self.shifts[index].value(now),
                lift: 0.,
                raised: false,
            },
            None => Frame {
                offset: 0.,
                lift: 0.,
                raised: false,
            },
        }
    }
    pub fn done(&self, now: f64) -> bool {
        self.settling
            && self.dx.done(now)
            && self.lift.done(now)
            && self.shifts.iter().all(|s| s.done(now))
    }
    pub fn moving(&self, now: f64) -> bool {
        !self.dx.done(now) || !self.lift.done(now) || self.shifts.iter().any(|s| !s.done(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn slots() -> Vec<Slot> {
        vec![("a", 0., 100.), ("b", 104., 40.), ("c", 148., 180.)]
            .into_iter()
            .map(|(key, left, width)| Slot {
                key: key.into(),
                left,
                width,
                margin_left: 0.,
                margin_right: 0.,
            })
            .collect()
    }
    #[test]
    fn incoming_pointer_passes_the_centre_then_skips_pinned_groups() {
        let slots = [(100., 100., false), (204., 100., true), (308., 100., false)];
        assert_eq!(incoming_index(&slots, 150., 66.), Some(0));
        assert_eq!(incoming_index(&slots, 150.01, 21.), Some(2));
        assert_eq!(incoming_index(&slots, 400., 21.), Some(3));
        assert_eq!(incoming_index(&slots, 100., 66.01), None);
        assert_eq!(incoming_index(&[], 100., 21.), Some(0));
    }
    #[test]
    fn incoming_gap_reverses_the120ms_cubic_timing_from_its_displayed_width() {
        let mut room = Tween::still(0.);
        room.to(177., 0.12, OUT_CUBIC, 1., 0.);
        let mid = room.value(1.06);
        assert!((mid - 154.875).abs() < 0.01);
        room.to(0., 0.12, OUT_CUBIC, 1.06, 0.);
        assert_eq!(room.value(1.06), mid);
        assert!(room.value(1.09) < mid);
        assert_eq!(room.value(1.18), 0.);
    }

    #[test]
    fn a_tab_can_cross_the_dock_boundary_without_losing_its_row_geometry() {
        let mut drag = Reorder::new(slots(), 0);
        drag.travel_bounded(-36., false, Some((-50., 300.)), 1., false);
        assert_eq!(drag.frame("a", 1.).offset, -36.);
        assert_eq!(drag.to, 0);
        drag.travel_bounded(40., true, Some((-50., 300.)), 1.02, false);
        assert_eq!(drag.frame("a", 1.02).offset, -36.);
        drag.travel_bounded(20., false, Some((-50., 300.)), 1.04, false);
        assert_eq!(drag.frame("a", 1.04).offset, 20.);
    }

    #[test]
    fn a_group_keeps_its_own_outer_margins_when_it_trades_places() {
        let mut geometry = slots();
        geometry[0].left = 3.5;
        geometry[0].margin_left = 3.5;
        geometry[0].margin_right = 4.;
        geometry[1].left = 111.5;
        geometry[2].left = 155.5;
        assert_eq!(offsets(&geometry, 0, 1), vec![44., -111.5, 0.]);
    }

    #[test]
    fn neighbours_slide_then_reverse_and_the_store_waits_for_the_landing() {
        let mut drag = Reorder::new(slots(), 0);
        drag.travel(80., false, 1., false);
        assert_eq!(drag.to, 1);
        let neighbour = drag.frame("b", 1.04).offset;
        assert!(neighbour < -80. && neighbour > -104.);
        drag.travel(-1., false, 1.04, false);
        assert_eq!(drag.frame("b", 1.04).offset, neighbour);
        assert_eq!(drag.to, 0);
        drag.travel(250., false, 1.08, false);
        assert_eq!(drag.to, 2);
        drag.release(false, 1.08, false);
        assert!(!drag.done(1.08));
        assert!(drag.done(1.5));
        assert_eq!(drag.frame("a", 1.5).offset, 228.);
    }
    #[test]
    fn lifted_margin_reverses_over_150ms_and_reduced_motion_settles() {
        let mut drag = Reorder::new(slots(), 0);
        drag.travel(30., true, 1., false);
        assert!((drag.frame("a", 1.075).lift - 0.875).abs() < 1e-8);
        drag.travel(30., false, 1.075, false);
        assert!((drag.frame("a", 1.075).lift - 0.875).abs() < 1e-8);
        drag.travel(80., false, 1.1, true);
        drag.release(false, 1.1, true);
        assert!(drag.done(1.1));
        assert_eq!(drag.frame("a", 1.1).offset, 44.);
    }
}
