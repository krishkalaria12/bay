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
