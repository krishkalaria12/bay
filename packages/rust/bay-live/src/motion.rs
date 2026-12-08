//! A folder's folding and leaving rows (sidebar/Fold.tsx), sampled at the time the host supplies.

use crate::rows::{BlockLayout, BlockRow, PlacedRow};

pub fn row_key(row: &BlockRow) -> String {
    match row {
        BlockRow::Header => "header".into(),
        BlockRow::Section(title) => format!("section:{title}"),
        BlockRow::Item { item, .. } => format!("item:{}", item.id),
        BlockRow::Stack { id, .. } => format!("stack:{id}"),
        BlockRow::More { section, .. } => format!("more:{section}"),
        BlockRow::Note => "note".into(),
        BlockRow::Stray(id) => format!("stray:{id}"),
        BlockRow::Completed { .. } => "completed".into(),
        BlockRow::CompletedItem(item) => format!("done:{}", item.item.id),
    }
}

/// The timing curve used by Fold and the completed items: cubic-bezier(.2,.9,.3,1).
fn easing(progress: f64) -> f64 {
    let t = progress.clamp(0., 1.);
    let cubic = |x: f64, a: f64, b: f64| {
        3. * (1. - x).powi(2) * x * a + 3. * (1. - x) * x * x * b + x.powi(3)
    };
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..20 {
        let x = (lo + hi) / 2.;
        if cubic(x, 0.2, 0.3) < t {
            lo = x;
        } else {
            hi = x;
        }
    }
    cubic((lo + hi) / 2., 0.9, 1.)
}

#[derive(Clone, Debug)]
pub struct LayoutMotion {
    from: BlockLayout,
    to: BlockLayout,
    started: Option<f64>,
    duration: f64,
}

impl LayoutMotion {
    pub fn new(layout: BlockLayout) -> Self {
        Self {
            from: layout.clone(),
            to: layout,
            started: None,
            duration: 0.15,
        }
    }

    pub fn retarget(&mut self, layout: BlockLayout, now: f64, duration: f64) {
        if layout == self.to {
            return;
        }
        self.from = self.sample(now);
        self.to = layout;
        self.started = Some(now);
        self.duration = duration.max(0.);
    }

    pub fn moving(&self, now: f64) -> bool {
        self.started.is_some_and(|at| now - at < self.duration)
    }

    fn progress(&self, now: f64) -> f64 {
        self.started
            .filter(|_| self.moving(now))
            .map_or(1., |at| easing((now - at) / self.duration))
    }

    pub fn opacity(&self, row: &BlockRow, now: f64) -> f32 {
        let key = row_key(row);
        let before = self.from.rows.iter().any(|r| row_key(&r.row) == key);
        let after = self.to.rows.iter().any(|r| row_key(&r.row) == key);
        match (before, after) {
            (false, true) => self.progress(now) as f32,
            (true, false) => (1. - self.progress(now)) as f32,
            _ => 1.,
        }
    }

    pub fn sample(&self, now: f64) -> BlockLayout {
        if !self.moving(now) {
            return self.to.clone();
        }
        let p = self.progress(now);
        let mut rows = Vec::new();
        for next in &self.to.rows {
            let old = self
                .from
                .rows
                .iter()
                .find(|r| row_key(&r.row) == row_key(&next.row));
            rows.push(PlacedRow {
                row: next.row.clone(),
                y: old.map_or_else(
                    || next.y.min(self.from.height) * (1. - p) + next.y * p,
                    |r| r.y + (next.y - r.y) * p,
                ),
                height: old.map_or(0., |r| r.height) * (1. - p) + next.height * p,
            });
        }
        for old in &self.from.rows {
            if !self
                .to
                .rows
                .iter()
                .any(|r| row_key(&r.row) == row_key(&old.row))
            {
                rows.push(PlacedRow {
                    row: old.row.clone(),
                    y: old.y + (old.y.min(self.to.height) - old.y) * p,
                    height: old.height * (1. - p),
                });
            }
        }
        rows.retain(|r| r.height > 0.01);
        rows.sort_by(|a, b| a.y.total_cmp(&b.y));
        BlockLayout {
            rows,
            height: self.from.height + (self.to.height - self.from.height) * p,
        }
    }
}
