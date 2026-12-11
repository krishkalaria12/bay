//! The favorite's return-to-pin badge (PinnedGrid.tsx PINNED_BADGE_SPRING).

use std::collections::HashMap;

use crate::motion::{Animated, Spring};

#[derive(Clone, Default)]
pub struct Badges(HashMap<String, Animated>);

impl Badges {
    pub fn follow<'a>(
        &mut self,
        tiles: impl Iterator<Item = (&'a str, bool)>,
        now: f64,
        reduced: bool,
    ) {
        let mut seen = Vec::new();
        for (id, away) in tiles {
            seen.push(id);
            let target = if away { 1. } else { 0. };
            let run = self
                .0
                .entry(id.to_owned())
                .or_insert_with(|| Animated::at_rest(target));
            if reduced {
                run.set(target);
            } else {
                run.spring_to(target, Spring::bouncy(18., 8.), now);
            }
        }
        self.0.retain(|id, _| seen.contains(&id.as_str()));
    }

    pub fn value(&self, tab: &str, now: f64) -> f64 {
        self.0.get(tab).map_or(0., |run| run.value(now))
    }

    pub fn moving(&self, now: f64) -> bool {
        self.0.values().any(|run| run.moving(now))
    }
}
