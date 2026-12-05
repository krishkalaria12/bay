//! Settings' vertical space reorder (spaces/reorder.ts): pointer tracking and retained 160 ms settles.

use crate::motion::Tween;
use std::collections::HashMap;

const ROW: f64 = 46.;
const CURVE: [f64; 4] = [1. / 3., 1., 2. / 3., 1.];

#[derive(Clone, Debug)]
struct Press {
    id: String,
    from: usize,
    to: usize,
    pointer: f64,
    lifted: bool,
}

#[derive(Default)]
pub struct Reorder {
    ids: Vec<String>,
    press: Option<Press>,
    offsets: HashMap<String, Tween>,
    pub suppress_click: bool,
}

impl Reorder {
    pub fn follow(&mut self, ids: &[String]) {
        if self.ids != ids {
            self.ids = ids.to_vec();
            self.offsets.clear();
            self.press = None;
        }
    }

    pub fn press(&mut self, id: &str, pointer: f64) {
        self.suppress_click = false;
        if let Some(from) = self.ids.iter().position(|value| value == id) {
            self.press = Some(Press {
                id: id.to_owned(),
                from,
                to: from,
                pointer,
                lifted: false,
            });
        }
    }

    /// True on crossing a neighbor, when the source plays its haptic tick.
    pub fn move_to(&mut self, pointer: f64, now: f64, reduced: bool) -> bool {
        let Some(press) = self.press.as_mut() else {
            return false;
        };
        let delta = pointer - press.pointer;
        if !press.lifted && delta.abs() <= 3. {
            return false;
        }
        press.lifted = true;
        self.suppress_click = true;
        let last = self.ids.len().saturating_sub(1);
        let delta = delta.clamp(
            -(press.from as f64) * ROW - 6.,
            (last - press.from) as f64 * ROW + 6.,
        );
        self.offsets.insert(press.id.clone(), Tween::still(delta));
        let to = ((press.from as f64 + (pointer - press.pointer) / ROW - 0.5)
            .ceil()
            .max(0.) as usize)
            .min(last);
        if press.to == to {
            return false;
        }
        press.to = to;
        for (index, id) in self.ids.iter().enumerate() {
            if id == &press.id {
                continue;
            }
            let shift = if press.from < index && index <= to {
                -ROW
            } else if to <= index && index < press.from {
                ROW
            } else {
                0.
            };
            let offset = self
                .offsets
                .entry(id.clone())
                .or_insert_with(|| Tween::still(0.));
            if reduced {
                *offset = Tween::still(shift);
            } else {
                offset.to(shift, 0.16, CURVE, now, 0.);
            }
        }
        true
    }

    pub fn end(&mut self, commit: bool, now: f64, reduced: bool) -> Option<Vec<String>> {
        let press = self.press.take()?;
        if !press.lifted {
            return None;
        }
        if commit && press.from != press.to {
            let mut ids = self.ids.clone();
            ids.remove(press.from);
            ids.insert(press.to, press.id);
            self.follow(&ids);
            return Some(ids);
        }
        for offset in self.offsets.values_mut() {
            if reduced {
                *offset = Tween::still(0.);
            } else {
                offset.to(0., 0.16, CURVE, now, 0.);
            }
        }
        None
    }

    pub fn offset(&self, id: &str, now: f64) -> f64 {
        self.offsets.get(id).map_or(0., |offset| offset.value(now))
    }

    pub fn lifted(&self, id: &str) -> bool {
        self.press
            .as_ref()
            .is_some_and(|press| press.lifted && press.id == id)
    }

    pub fn moving(&self, now: f64) -> bool {
        self.offsets.values().any(|offset| !offset.done(now))
    }

    pub fn cancel_on_exit(&mut self, now: f64) {
        self.end(false, now, true);
        self.suppress_click = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Reorder {
        let mut reorder = Reorder::default();
        reorder.follow(&["a".into(), "b".into(), "c".into()]);
        reorder
    }

    #[test]
    fn vertical_threshold_and_overshoot_match_the_source() {
        let mut reorder = list();
        reorder.press("b", 100.);
        assert!(!reorder.move_to(103., 0., false));
        assert!(!reorder.lifted("b"));
        reorder.move_to(1000., 0., false);
        assert_eq!(reorder.offset("b", 0.), 52.);
        assert_eq!(
            reorder.end(true, 0., false),
            Some(vec!["a".into(), "c".into(), "b".into()])
        );
    }

    #[test]
    fn neighbors_retarget_from_the_current_offset_and_cancel_settles_home() {
        let mut reorder = list();
        reorder.press("a", 0.);
        assert!(reorder.move_to(30., 1., false));
        let halfway = reorder.offset("b", 1.08);
        assert!((halfway + 40.25).abs() < 1e-6);
        assert!(reorder.move_to(0., 1.08, false));
        assert!((reorder.offset("b", 1.08) - halfway).abs() < 1e-6);
        assert!(reorder.end(false, 1.09, false).is_none());
        assert_eq!(reorder.offset("b", 2.), 0.);
    }

    #[test]
    fn reduced_motion_places_neighbors_at_their_target() {
        let mut reorder = list();
        reorder.press("a", 0.);
        reorder.move_to(60., 1., true);
        assert_eq!(reorder.offset("b", 1.), -46.);
        assert!(!reorder.moving(1.));
    }
}
