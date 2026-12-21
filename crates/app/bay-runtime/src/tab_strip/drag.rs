//! TabStrip.tsx stripDrag and tabStripReorder.ts, sampled by the host's frame clock.

use crate::motion::{Curve, Spring, Track};

const SLIDE: Spring = Spring {
    stiffness: 8100.,
    damping: 180.,
    mass: 1.,
};
const OUT_CUBIC: Curve = Curve::Bezier([1. / 3., 1., 2. / 3., 1.]);

/// Keeps a foreign drop after pinned groups, with 24pt slack below the strip.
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

pub struct Reorder {
    pub slots: Vec<Slot>,
    pub from: usize,
    pub to: usize,
    pub settling: bool,
    pub cancelled: bool,
    shifts: Vec<Track>,
    dx: Track,
    lift: Track,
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
        let shifts = vec![Track::rest(0.); slots.len()];
        Self {
            slots,
            from,
            to: from,
            settling: false,
            cancelled: false,
            shifts,
            dx: Track::rest(0.),
            lift: Track::rest(0.),
            lifted: false,
        }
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
            self.lift
                .to_reduced(if lifted { 1. } else { 0. }, now, 0.15, OUT_CUBIC, reduced);
        }
        let (first, last, dragged) = (
            &self.slots[0],
            &self.slots[self.slots.len() - 1],
            &self.slots[self.from],
        );
        if !lifted {
            let (min, max) = range.unwrap_or((
                first.left - dragged.left,
                last.left + last.width - dragged.left - dragged.width,
            ));
            self.dx.set(dx.clamp(min, max));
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
        for (i, offset) in offsets(&self.slots, self.from, to).into_iter().enumerate() {
            if i != self.from {
                self.shifts[i].spring_to(offset, SLIDE, 0.25, now, reduced);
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
        self.lift.to_reduced(0., now, 0.15, OUT_CUBIC, reduced);
        let target = offsets(&self.slots, self.from, self.to)
            .get(self.from)
            .copied()
            .unwrap_or(0.);
        self.dx.spring_to(target, SLIDE, 0.25, now, reduced);
        self.settling = true;
    }

    pub fn frame(&self, key: &str, now: f64) -> Frame {
        match self.slots.iter().position(|s| s.key == key) {
            Some(i) if i == self.from => Frame {
                offset: self.dx.value(now),
                lift: self.lift.value(now),
                raised: true,
            },
            Some(i) => Frame {
                offset: self.shifts[i].value(now),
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
        self.settling && !self.moving(now)
    }

    pub fn moving(&self, now: f64) -> bool {
        self.dx.moving(now) || self.lift.moving(now) || self.shifts.iter().any(|s| s.moving(now))
    }
}
