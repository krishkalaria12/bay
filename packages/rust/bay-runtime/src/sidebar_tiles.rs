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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn badge_reversal_carries_the_displayed_spring_and_reduce_motion_settles() {
        let mut badges = Badges::default();
        badges.follow(std::iter::once(("a", false)), 0., false);
        badges.follow(std::iter::once(("a", true)), 1., false);
        let displayed = badges.value("a", 1.08);
        assert!(displayed > 0. && displayed < 1.);
        badges.follow(std::iter::once(("a", false)), 1.08, false);
        assert_eq!(badges.value("a", 1.08), displayed);
        assert!(badges.moving(1.08));
        badges.follow(std::iter::once(("a", true)), 1.09, true);
        assert_eq!(badges.value("a", 1.09), 1.);
        assert!(!badges.moving(1.09));
        badges.follow(std::iter::empty(), 1.1, false);
        assert_eq!(badges.value("a", 1.1), 0.);
    }
}
