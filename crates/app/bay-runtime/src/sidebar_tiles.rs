//! The pinned tiles: the return-to-pin badge (PinnedGrid.tsx PINNED_BADGE_SPRING), and the way the arrow keys go over
//! their grid and the rows under it, and over a grid of icons.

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

/// An arrow key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Left,
    Right,
    Up,
    Down,
}

/// The tiles among the keyboard's stops: the first one, how many, and how many across.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileGrid {
    pub first: usize,
    pub count: usize,
    pub columns: usize,
}

impl TileGrid {
    fn end(self) -> usize {
        self.first + self.count
    }

    /// Which line of tiles the `tile`th is on.
    fn line(self, tile: usize) -> usize {
        tile / self.columns.max(1)
    }
}

/// The stop an arrow key goes to from stop `at` of `stops`. All four move over the tiles; under them ↑ and ↓ do.
pub fn step(grid: Option<TileGrid>, at: usize, way: Way, stops: usize) -> usize {
    let last = stops.saturating_sub(1);
    let grid = grid.filter(|g| g.count > 0);
    if let Some(g) = grid
        && (g.first..g.end()).contains(&at)
    {
        let (tile, foot) = (at - g.first, g.line(g.count - 1));
        return match way {
            Way::Left => at.saturating_sub(1).max(g.first),
            Way::Right => (at + 1).min(g.end() - 1),
            Way::Up if g.line(tile) > 0 => at - g.columns,
            Way::Up => g.first.checked_sub(1).unwrap_or(at),
            // A short last line has nothing under some tiles: its last one is the nearest.
            Way::Down if g.line(tile) < foot => (at + g.columns).min(g.end() - 1),
            Way::Down if g.end() <= last => g.end(),
            Way::Down => at,
        };
    }
    match way {
        Way::Left | Way::Right => at,
        Way::Up => match grid {
            Some(g) if at == g.end() => g.first + g.line(g.count - 1) * g.columns,
            _ => at.saturating_sub(1),
        },
        Way::Down => (at + 1).min(last),
    }
}

/// Where an arrow key goes over lines of `lines[n]` icons each, from an icon's line and place on it. Lines with none are
/// headings and are passed over.
pub fn line_step(lines: &[usize], (line, place): (usize, usize), way: Way) -> (usize, usize) {
    let filled = |n: &usize| lines[*n] > 0;
    let above = (0..line.min(lines.len())).rev().find(filled);
    let below = (line + 1..lines.len()).find(filled);
    let near = |to: Option<usize>| to.map(|n| (n, place.min(lines[n] - 1)));
    let count = lines.get(line).copied().unwrap_or(0);
    match way {
        Way::Left if place > 0 => Some((line, place - 1)),
        Way::Left => above.map(|n| (n, lines[n] - 1)),
        Way::Right if place + 1 < count => Some((line, place + 1)),
        Way::Right => below.map(|n| (n, 0)),
        Way::Up => near(above),
        Way::Down => near(below),
    }
    .unwrap_or((line, place))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_pass_over_headings_and_run_on_to_the_next_line() {
        let go = |at, way| line_step(&[0, 3, 2, 0, 1], at, way);
        assert_eq!(go((1, 2), Way::Right), (2, 0));
        assert_eq!(go((2, 0), Way::Left), (1, 2));
        assert_eq!(go((1, 2), Way::Down), (2, 1));
        assert_eq!(go((2, 1), Way::Down), (4, 0));
        assert_eq!(go((4, 0), Way::Up), (2, 0));
        assert_eq!(go((1, 0), Way::Up), (1, 0));
        assert_eq!(go((1, 0), Way::Left), (1, 0));
        assert_eq!(go((4, 0), Way::Right), (4, 0));
        assert_eq!(line_step(&[], (0, 0), Way::Down), (0, 0));
    }

    const GRID: Option<TileGrid> = Some(TileGrid {
        first: 0,
        count: 5,
        columns: 3,
    });

    #[test]
    fn arrows_reach_every_tile_and_leave_the_grid_at_its_foot() {
        let go = |at, way| step(GRID, at, way, 8);
        assert_eq!(go(0, Way::Right), 1);
        assert_eq!(go(0, Way::Left), 0);
        assert_eq!(go(4, Way::Right), 4);
        assert_eq!(go(1, Way::Down), 4);
        // Nothing is under the third tile.
        assert_eq!(go(2, Way::Down), 4);
        assert_eq!(go(3, Way::Down), 5);
        assert_eq!(go(3, Way::Up), 0);
        assert_eq!(go(1, Way::Up), 1);
        assert_eq!(go(5, Way::Up), 3);
    }

    #[test]
    fn up_and_down_move_over_the_rows() {
        assert_eq!(step(GRID, 6, Way::Up, 8), 5);
        assert_eq!(step(GRID, 7, Way::Down, 8), 7);
        assert_eq!(step(None, 0, Way::Up, 3), 0);
        assert_eq!(step(None, 0, Way::Down, 3), 1);
        assert_eq!(step(None, 1, Way::Left, 3), 1);
        assert_eq!(step(None, 0, Way::Down, 0), 0);
        // Tiles alone.
        assert_eq!(step(GRID, 4, Way::Down, 5), 4);
    }
}
