//! dnd.tsx source collapse and insertion gaps, on the same critically damped spring as strip reordering.

use crate::{
    motion::{Spring, SpringRun},
    sidebar::{RowKind, TILE_GAP},
    sidebar_rows::Frame,
};
use std::collections::{HashMap, HashSet};

const SPRING: Spring = Spring {
    stiffness: 8100.,
    damping: 180.,
    mass: 1.,
};
#[derive(Clone, Copy)]
struct Value {
    run: SpringRun,
    at: f64,
}
impl Value {
    fn still(x: f64) -> Self {
        Self {
            run: SpringRun::new(SPRING, x, x, 0.),
            at: 0.,
        }
    }
    fn sample(&self, now: f64) -> f64 {
        self.run.value(now - self.at)
    }
    fn moving(&self, now: f64) -> bool {
        !self.run.done(now - self.at)
    }
    fn to(&mut self, to: f64, now: f64, reduced: bool) {
        if reduced {
            *self = Self::still(to);
            return;
        }
        if self.run.to == to {
            return;
        }
        let (from, velocity) = if self.moving(now) {
            self.run.at(now - self.at)
        } else {
            (self.run.to, 0.)
        };
        let mut run = SpringRun::new(SPRING, from, to, velocity);
        run.rest_displacement = 0.25;
        *self = Self { run, at: now };
    }
}

/// The retained ghost uses the same rest thresholds as each collapsing source.
pub struct Landing {
    x: Value,
    y: Value,
}
impl Landing {
    pub fn new(from: (f64, f64), to: (f64, f64), now: f64, reduced: bool) -> Self {
        let (mut x, mut y) = (Value::still(from.0), Value::still(from.1));
        x.to(to.0, now, reduced);
        y.to(to.1, now, reduced);
        Self { x, y }
    }
    pub fn value(&self, now: f64) -> (f64, f64) {
        (self.x.sample(now), self.y.sample(now))
    }
    pub fn moving(&self, now: f64) -> bool {
        self.x.moving(now) || self.y.moving(now)
    }
}

/// dnd.tsx autoScroll advances every16ms within28pt of the list edges.
pub fn scroll_speed(y: f64, top: f64, bottom: f64) -> f64 {
    if y < top + 28. {
        -((top + 28. - y) / 4.).ceil()
    } else if y > bottom - 28. {
        ((y - bottom + 28.) / 4.).ceil()
    } else {
        0.
    }
}

#[derive(Clone, Default)]
pub struct Motion {
    sizes: HashMap<String, Value>,
    gaps: HashMap<String, Value>,
    tiles: HashSet<String>,
    pub landing: Option<String>,
}
#[derive(Clone, Copy, Debug)]
pub struct Cell {
    pub width: f64,
    pub lead: f64,
    pub source: bool,
}
impl Motion {
    pub fn begin(
        &mut self,
        items: impl IntoIterator<Item = (String, f64, bool)>,
        now: f64,
        reduced: bool,
    ) {
        *self = Self::default();
        for (key, size, tile) in items {
            let mut value = Value::still(size);
            value.to(0., now, reduced);
            if tile {
                self.tiles.insert(key.clone());
            }
            self.sizes.insert(key, value);
        }
    }
    pub fn active(&self) -> bool {
        !self.sizes.is_empty()
    }
    /// `before`/`after` address a row; `tile` addresses one tile's leading horizontal margin.
    pub fn target(&mut self, target: Option<(&str, &str)>, pitch: f64, now: f64, reduced: bool) {
        let key = target.map(|(kind, key)| format!("{kind}|{key}"));
        if let Some(key) = &key {
            self.gaps
                .entry(key.clone())
                .or_insert_with(|| Value::still(0.));
        }
        for (id, gap) in &mut self.gaps {
            gap.to(
                if key.as_ref() == Some(id) { pitch } else { 0. },
                now,
                reduced,
            );
        }
    }
    pub fn gap(&self, kind: &str, key: &str, now: f64) -> f64 {
        if self.gaps.is_empty() {
            return 0.;
        }
        self.gaps
            .get(&format!("{kind}|{key}"))
            .map_or(0., |v| v.sample(now))
            .max(0.)
    }
    pub fn size(&self, key: &str, now: f64) -> f64 {
        if self.sizes.is_empty() {
            return 0.;
        }
        self.sizes.get(key).map_or(0., |v| v.sample(now))
    }
    pub fn cell(&self, key: &str, natural: f64, now: f64) -> Cell {
        if self.sizes.is_empty() && self.gaps.is_empty() && self.tiles.is_empty() {
            return Cell {
                width: natural.max(0.),
                lead: 0.,
                source: false,
            };
        }
        Cell {
            width: self
                .sizes
                .get(key)
                .filter(|_| self.tiles.contains(key))
                .map_or(natural, |v| v.sample(now))
                .max(0.),
            lead: self.gap("tile", key, now),
            source: self.tiles.contains(key),
        }
    }
    pub fn finish(&mut self, landing: Option<String>) {
        *self = Self {
            landing,
            ..Self::default()
        };
    }
    pub fn moving(&self, now: f64) -> bool {
        self.sizes
            .values()
            .chain(self.gaps.values())
            .any(|v| v.moving(now))
    }
    pub fn is_idle(&self) -> bool {
        self.sizes.is_empty() && self.gaps.is_empty() && self.landing.is_none()
    }
    pub fn apply(&self, frames: &mut [Frame], now: f64) {
        if self.sizes.is_empty() && self.gaps.is_empty() && self.landing.is_none() {
            return;
        }
        for frame in frames {
            let before = frame.children.iter().map(|c| c.height + c.gap).sum::<f64>();
            let ratio = if before > 0. {
                ((frame.body - frame.pad) / before).clamp(0., 1.)
            } else {
                0.
            };
            self.apply(&mut frame.children, now);
            let after = frame
                .children
                .iter()
                .map(|c| c.height + c.gap + c.lead)
                .sum::<f64>();
            frame.body += (after - before) * ratio;
            frame.height += (after - before) * ratio;
            frame.lead = self.gap("before", &frame.key, now);
            frame.gap += self.gap("after", &frame.key, now);
            if let Some(row) = &frame.row
                && let RowKind::Tiles {
                    ids,
                    columns,
                    tile_width,
                } = &row.kind
            {
                let lines = ids.len().div_ceil(*columns).max(1);
                let height = (frame.height - (lines - 1) as f64 * TILE_GAP) / lines as f64;
                let width =
                    *tile_width * *columns as f64 + columns.saturating_sub(1) as f64 * TILE_GAP;
                let cells = ids
                    .iter()
                    .map(|id| self.cell(&format!("t:{id}"), *tile_width, now));
                frame.height = grid_height(cells, width, height);
            }
            if let Some(size) = self
                .sizes
                .get(&frame.key)
                .filter(|_| !self.tiles.contains(&frame.key))
            {
                frame.height = size.sample(now).max(0.);
                frame.gap = 0.;
                frame.opacity = 0.;
                frame.clip = true;
                frame.interactive = false;
            }
            if self.landing.as_deref() == Some(&frame.key) {
                frame.opacity = 0.;
                frame.interactive = false;
            }
        }
    }
    pub fn describe(&self, now: f64) -> serde_json::Value {
        serde_json::json!({"sizes":self.sizes.iter().map(|(key,v)|serde_json::json!({"key":key,"value":v.sample(now)})).collect::<Vec<_>>(),"gaps":self.gaps.iter().map(|(key,v)|serde_json::json!({"key":key,"value":v.sample(now)})).collect::<Vec<_>>(),"landing":self.landing})
    }
}

pub fn grid_height(cells: impl IntoIterator<Item = Cell>, width: f64, height: f64) -> f64 {
    let (mut x, mut rows, mut first) = (0., 1usize, true);
    for cell in cells {
        if !first {
            x += TILE_GAP;
        }
        if x + cell.lead + cell.width > width + 0.01 && x > 0. {
            rows += 1;
            x = 0.;
        }
        x += cell.lead + cell.width - if cell.source { TILE_GAP } else { 0. };
        first = false;
    }
    rows as f64 * height + rows.saturating_sub(1) as f64 * TILE_GAP
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edge_scroll_and_landing_follow_the_source_endpoints() {
        assert_eq!(scroll_speed(100., 100., 700.), -7.);
        assert_eq!(scroll_speed(300., 100., 700.), 0.);
        assert_eq!(scroll_speed(700., 100., 700.), 7.);
        let landing = Landing::new((50., 100.), (0., 0.), 1., false);
        assert!(landing.value(1.03).1 > 0. && landing.value(1.03).1 < 100.);
        assert!(!landing.moving(1.3));
        assert_eq!(landing.value(1.3), (0., 0.));
        assert_eq!(
            Landing::new((50., 100.), (0., 0.), 1., true).value(1.),
            (0., 0.)
        );
    }
    #[test]
    fn source_collapses_and_gaps_reverse_from_the_displayed_value() {
        let mut motion = Motion::default();
        motion.begin([("t:a".into(), 36., false)], 1., false);
        assert!(motion.sizes["t:a"].sample(1.04) < 7.);
        motion.target(Some(("before", "t:b")), 38., 1., false);
        let displayed = motion.gap("before", "t:b", 1.04);
        assert!(displayed > 30. && displayed < 38.);
        motion.target(Some(("before", "t:c")), 38., 1.04, false);
        assert_eq!(motion.gap("before", "t:b", 1.04), displayed);
        assert!(motion.gap("before", "t:b", 1.08) < displayed);
        motion.finish(Some("t:a".into()));
        assert!(!motion.active());
        assert!(!motion.moving(1.1));
    }
    #[test]
    fn a_collapsed_tile_reflows_into_the_previous_line_and_reduced_motion_is_immediate() {
        let mut motion = Motion::default();
        motion.begin([("t:a".into(), 105., true)], 1., true);
        motion.target(Some(("tile", "t:b")), 111., 1., true);
        assert_eq!(motion.cell("t:a", 105., 1.).width, 0.);
        assert_eq!(motion.cell("t:b", 105., 1.).lead, 111.);
        motion.target(None, 0., 1., true);
        let cells = ["t:a", "t:b", "t:c"].map(|key| motion.cell(key, 105., 1.));
        assert_eq!(grid_height(cells, 216., 41.), 41.);
    }
}
