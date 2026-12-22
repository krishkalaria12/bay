//! Footer icon growth and space reordering (SpaceSwitcher.tsx and spaces/reorder.ts).

use std::collections::HashMap;

use crate::sidebar_motion::Slide;

fn timing(value: f64, duration: f64) -> Slide {
    Slide::with_curve(value, duration, [1. / 3., 1., 2. / 3., 1.])
}

/// The + turns 45 degrees in 170 ms, including an interrupted return.
pub fn new_button_turn() -> Slide {
    timing(0., 0.17)
}

#[derive(Default)]
pub struct Switcher {
    grown: HashMap<String, Slide>,
    offsets: HashMap<String, Slide>,
    press: Option<Press>,
    pub suppress_click: bool,
}

struct Press {
    id: String,
    origin: f64,
    from: usize,
    to: usize,
    lifted: bool,
}

impl Switcher {
    pub fn grow(&mut self, id: &str, icon: bool, now: f64, reduced: bool) -> f64 {
        let target = if icon { 1. } else { 0. };
        let run = self
            .grown
            .entry(id.to_owned())
            .or_insert_with(|| timing(target, 0.22));
        run.set_target(target, now, reduced);
        run.value(now)
    }

    pub fn grown_value(&self, id: &str, now: f64) -> f64 {
        self.grown.get(id).map_or(1., |run| run.value(now))
    }

    pub fn tracking(&self) -> bool {
        self.press.is_some()
    }

    pub fn dragging(&self) -> bool {
        self.press.as_ref().is_some_and(|press| press.lifted)
    }

    pub fn offset(&self, id: &str, now: f64) -> f64 {
        self.offsets.get(id).map_or(0., |run| run.value(now))
    }

    pub fn lifted(&self, id: &str) -> bool {
        self.press
            .as_ref()
            .is_some_and(|press| press.lifted && press.id == id)
    }

    pub fn moving(&self, now: f64) -> bool {
        self.grown
            .values()
            .chain(self.offsets.values())
            .any(|run| run.moving(now))
    }

    pub fn press(&mut self, id: &str, x: f64, ids: &[String]) {
        self.suppress_click = false;
        self.press = ids.iter().position(|item| item == id).map(|from| Press {
            id: id.to_owned(),
            origin: x,
            from,
            to: from,
            lifted: false,
        });
    }

    /// The nearest cell wins; neighbours settle into the slot the lifted icon left.
    pub fn drag(
        &mut self,
        x: f64,
        ids: &[String],
        centres: &[f64],
        now: f64,
        reduced: bool,
    ) -> bool {
        let Some(press) = &mut self.press else {
            return false;
        };
        if ids.len() != centres.len() || press.from >= centres.len() || ids[press.from] != press.id
        {
            return false;
        }
        let delta = x - press.origin;
        if !press.lifted && delta.abs() <= 3. {
            return false;
        }
        press.lifted = true;
        self.suppress_click = true;
        let at = centres[press.from];
        let offset = delta.clamp(centres[0] - at - 6., centres[centres.len() - 1] - at + 6.);
        self.offsets.insert(press.id.clone(), timing(offset, 0.16));
        let to = centres.iter().enumerate().fold(0, |best, (i, centre)| {
            if (centre - at - delta).abs() < (centres[best] - at - delta).abs() {
                i
            } else {
                best
            }
        });
        let changed = to != press.to;
        press.to = to;
        for (i, id) in ids.iter().enumerate().filter(|(_, id)| **id != press.id) {
            let shift = if press.from < i && i <= to {
                centres[i - 1] - centres[i]
            } else if to <= i && i < press.from {
                centres[i + 1] - centres[i]
            } else {
                0.
            };
            self.offsets
                .entry(id.clone())
                .or_insert_with(|| timing(0., 0.16))
                .set_target(shift, now, reduced);
        }
        changed
    }

    pub fn release(
        &mut self,
        ids: &[String],
        commit: bool,
        now: f64,
        reduced: bool,
    ) -> Option<Vec<String>> {
        let press = self.press.take()?;
        if commit
            && press.lifted
            && press.from != press.to
            && ids.get(press.from) == Some(&press.id)
        {
            let mut order: Vec<_> = ids.iter().filter(|id| **id != press.id).cloned().collect();
            order.insert(press.to.min(order.len()), press.id);
            self.offsets.clear();
            return Some(order);
        }
        for run in self.offsets.values_mut() {
            run.set_target(0., now, reduced);
        }
        None
    }
}

pub fn opacity(position: f64, slot: usize, rest: f32, selected: f32) -> f32 {
    rest + (selected - rest) * (1. - (position - slot as f64).abs()).clamp(0., 1.) as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ids() -> Vec<String> {
        ["a", "b", "c"].map(str::to_owned).to_vec()
    }

    #[test]
    fn a_diagonal_start_keeps_all_the_horizontal_travel() {
        let mut swipe = Swipe::default();
        swipe.begin(1., 3.);
        assert_eq!(swipe.push(1., 1.), None);
        assert_eq!(swipe.push(7., 0.), Some(9.));
        assert_eq!(swipe.push(5., 20.), Some(14.));
    }

    #[test]
    fn vertical_scrolling_never_switches_spaces_mid_gesture() {
        let mut swipe = Swipe::default();
        swipe.begin(0., 0.);
        assert_eq!(swipe.push(2., -10.), None);
        assert_eq!(swipe.push(30., 0.), None);
        swipe.begin(0., 0.);
        assert_eq!(swipe.push(-8., 0.), Some(-8.));
    }

    #[test]
    fn only_completed_horizontal_swipes_own_their_momentum() {
        let mut swipe = Swipe::default();
        swipe.begin(0., 0.);
        swipe.push(12., 1.);
        assert_eq!(swipe.finish(false), Some(12.));
        assert!(matches!(swipe, Swipe::Coasting));
        assert_eq!(swipe.push(15., 0.), None);
        swipe.begin(0., 0.);
        swipe.push(0., 20.);
        assert_eq!(swipe.finish(false), None);
        assert!(matches!(swipe, Swipe::Idle));
        swipe.begin(0., 0.);
        swipe.push(-20., 0.);
        assert_eq!(swipe.finish(true), Some(-20.));
        assert!(matches!(swipe, Swipe::Idle));
    }

    #[test]
    fn drag_threshold_overshoot_reversal_and_commit_follow_centres() {
        let mut cells = Switcher::default();
        let ids = ids();
        let at = [16., 48., 70.];
        cells.press("a", 100., &ids);
        assert!(!cells.drag(103., &ids, &at, 0., false));
        assert!(!cells.lifted("a"));
        assert!(cells.drag(200., &ids, &at, 0., false));
        assert_eq!(cells.offset("a", 0.), 60.);
        assert_eq!(cells.offset("b", 0.16), -32.);
        assert!(cells.drag(125., &ids, &at, 0.08, false));
        assert_eq!(
            cells.release(&ids, true, 0.09, false),
            Some(vec!["b".into(), "a".into(), "c".into()])
        );
        assert_eq!(cells.offset("a", 0.09), 0.);
    }
}

/// Keep an ambiguous diagonal start undecided. Once a vertical scroll wins,
/// later sideways drift in the same gesture must never turn into a page.
#[derive(Default)]
pub enum Swipe {
    #[default]
    Idle,
    Pending {
        x: f64,
        y: f64,
    },
    Horizontal(f64),
    /// After a horizontal lift, keep momentum out of the vertical tab list.
    Coasting,
}

impl Swipe {
    pub fn begin(&mut self, x: f64, y: f64) {
        *self = Self::Pending { x, y };
    }

    pub fn travel(&self) -> Option<f64> {
        match self {
            Self::Horizontal(x) => Some(*x),
            _ => None,
        }
    }

    pub fn finish(&mut self, cancelled: bool) -> Option<f64> {
        let travel = self.travel();
        *self = if !cancelled && travel.is_some() {
            Self::Coasting
        } else {
            Self::Idle
        };
        travel
    }

    pub fn push(&mut self, dx: f64, dy: f64) -> Option<f64> {
        match self {
            Self::Idle | Self::Coasting => return None,
            Self::Horizontal(x) => *x += dx,
            Self::Pending { x, y } => {
                *x += dx;
                *y += dy;
                if x.abs() >= 4. && x.abs() > y.abs() {
                    *self = Self::Horizontal(*x);
                } else if y.abs() >= 8. && y.abs() > x.abs() {
                    *self = Self::Idle;
                }
            }
        }
        self.travel()
    }
}

/// The unphased mouse-wheel fallback (spaces/pager.ts wheel).
#[derive(Default)]
pub struct Wheel {
    sum: f64,
    last: Option<f64>,
    trigger: Option<f64>,
}

impl Wheel {
    pub fn push(&mut self, distance: f64, now: f64) -> Option<isize> {
        if self.trigger.is_some_and(|at| now - at <= 0.25) {
            return None;
        }
        if self.last.is_none_or(|at| now - at > 0.049) {
            self.sum = 0.;
        }
        self.last = Some(now);
        self.sum += distance;
        if self.sum.abs() <= 1. {
            return None;
        }
        let step = if self.sum < 0. { -1 } else { 1 };
        self.sum = 0.;
        self.trigger = Some(now);
        Some(step)
    }
}
