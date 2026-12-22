//! The sidebar's Clear: each cleared row breaks into its own pixels (its icon's colours, its title's), which drift left
//! as a clump, then scatter and fade, the row going from its left edge to its right.

use crate::motion::{cubic_bezier, interpolate};

/// The rows that break up (a screenful): any more go without.
pub const MAX_ROWS: usize = 18;
/// Specks a row may become, and in all.
const PER_ROW: usize = 700;
const TOTAL: usize = 4_000;
const SPECK: f64 = 0.8;
const DURATION: f64 = 0.85;
/// How long the sweep takes from a row's left edge to its right.
const SWEEP: f64 = 0.22;
/// Where in its life a speck stops drifting and scatters.
const SCATTER: f64 = 0.4;
/// How far a pixel's channels, summed, are from the row's background before it counts as ink.
const INK: f32 = 0.28;

/// A window's picture: premultiplied RGBA rows from its top-left, `scale` pixels to a point.
pub struct Picture<'a> {
    pub rgba: &'a [u8],
    pub width: usize,
    pub height: usize,
    pub scale: f64,
}

/// A row in the window, in points from its top-left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Debug)]
struct Speck {
    start: (f64, f64),
    drift: (f64, f64),
    end: (f64, f64),
    color: [f32; 4],
    size: f64,
    delay: f64,
    life: f64,
}

/// A speck as it's drawn: its centre, side and straight RGBA, faded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dot {
    pub x: f64,
    pub y: f64,
    pub size: f64,
    pub color: [f32; 4],
}

/// The cleared rows' specks, from when they set off.
#[derive(Clone, Debug)]
pub struct Burst {
    specks: Vec<Speck>,
    at: f64,
    seconds: f64,
}

/// SplitMix64: the same seed scatters the same way.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn between(&mut self, low: f64, high: f64) -> f64 {
        low + (self.next() >> 11) as f64 / (1_u64 << 53) as f64 * (high - low)
    }

    /// Moves `count` of `items`, picked at random, to the front and drops the rest.
    fn keep<T>(&mut self, items: &mut Vec<T>, count: usize) {
        if items.len() <= count {
            return;
        }
        for i in 0..count {
            let left = (items.len() - i) as u64;
            items.swap(i, i + (self.next() % left) as usize);
        }
        items.truncate(count);
    }
}

impl Picture<'_> {
    /// The pixel's straight RGBA, 0–1.
    fn pixel(&self, x: usize, y: usize) -> Option<[f32; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let at = (y * self.width + x) * 4;
        let &[r, g, b, a] = self.rgba.get(at..at + 4)? else {
            return None;
        };
        let straight = |c: u8| {
            if a == 0 {
                0.
            } else {
                (f32::from(c) / f32::from(a)).min(1.)
            }
        };
        Some([straight(r), straight(g), straight(b), f32::from(a) / 255.])
    }

    /// The row's pixels that aren't its background, a point apart, with where each is in the window.
    fn ink(&self, row: &RowRect) -> Vec<((f64, f64), [f32; 4])> {
        let px = |points: f64| (points * self.scale).round().max(0.) as usize;
        let (left, top) = (px(row.x), px(row.y));
        let right = px(row.x + row.width).min(self.width);
        let bottom = px(row.y + row.height).min(self.height);
        if right <= left + 2 || bottom <= top + 2 {
            return Vec::new();
        }
        // The background is what the row's ends show: its ink is in between.
        let middle = usize::midpoint(top, bottom);
        let background = [
            self.pixel(left + 1, middle),
            self.pixel(right - 2, middle),
            self.pixel(usize::midpoint(left, right), top + 1),
        ];
        let is_ink = |c: &[f32; 4]| {
            c[3] > 0.15
                && background
                    .iter()
                    .flatten()
                    .all(|b| c.iter().zip(b).map(|(c, b)| (c - b).abs()).sum::<f32>() > INK)
        };
        let step = px(1.).max(1);
        let mut out = Vec::new();
        for y in (top..bottom).step_by(step) {
            for x in (left..right).step_by(step) {
                if let Some(color) = self.pixel(x, y).filter(is_ink) {
                    out.push(((x as f64 / self.scale, y as f64 / self.scale), color));
                }
            }
        }
        out
    }
}

impl Speck {
    fn new(start: (f64, f64), color: [f32; 4], row: &RowRect, random: &mut Random) -> Self {
        // Off to the left first, as a clump, then out every way.
        let drift = (
            start.0 - random.between(14., 34.),
            start.1 + random.between(-4., 6.),
        );
        Self {
            start,
            drift,
            end: (
                drift.0 + random.between(-46., 30.),
                drift.1 + random.between(-42., 42.),
            ),
            color,
            size: SPECK * random.between(0.75, 1.4),
            delay: SWEEP * (start.0 - row.x) / row.width.max(1.) + random.between(0., 0.06),
            life: DURATION * random.between(0.75, 1.1),
        }
    }

    /// The speck `seconds` in: it waits where it started until its turn. None once it's gone.
    fn dot(&self, seconds: f64) -> Option<Dot> {
        let t = ((seconds - self.delay) / self.life).max(0.);
        if t >= 1. {
            return None;
        }
        let (from, to, k) = if t < SCATTER {
            let k = cubic_bezier(0.42, 0., 1., 1., t / SCATTER);
            (self.start, self.drift, k)
        } else {
            let k = cubic_bezier(0., 0., 0.58, 1., (t - SCATTER) / (1. - SCATTER));
            (self.drift, self.end, k)
        };
        let mut color = self.color;
        color[3] *= interpolate(t, &[0., 0.35, 0.7, 1.], &[1., 1., 0.75, 0.]) as f32;
        Some(Dot {
            x: from.0 + (to.0 - from.0) * k,
            y: from.1 + (to.1 - from.1) * k,
            size: self.size,
            color,
        })
    }
}

impl Burst {
    /// The rows' specks, read from the window's picture while it still shows them. None when they have no ink.
    pub fn new(picture: &Picture<'_>, rows: &[RowRect], seed: u64) -> Option<Self> {
        let rows = &rows[..rows.len().min(MAX_ROWS)];
        let each = (TOTAL / rows.len().max(1)).min(PER_ROW);
        let mut random = Random(seed);
        let mut specks = Vec::new();
        for row in rows {
            let mut ink = picture.ink(row);
            random.keep(&mut ink, each);
            specks.extend(
                ink.into_iter()
                    .map(|(start, color)| Speck::new(start, color, row, &mut random)),
            );
        }
        let seconds = specks.iter().map(|s| s.delay + s.life).fold(0., f64::max);
        (!specks.is_empty()).then_some(Self {
            specks,
            at: 0.,
            seconds,
        })
    }

    pub fn start(&mut self, now: f64) {
        self.at = now;
    }

    pub fn moving(&self, now: f64) -> bool {
        now - self.at < self.seconds
    }

    pub fn dots(&self, now: f64) -> impl Iterator<Item = Dot> + '_ {
        let seconds = now - self.at;
        self.specks.iter().filter_map(move |s| s.dot(seconds))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCALE: usize = 2;
    const ROW: RowRect = RowRect {
        x: 10.,
        y: 4.,
        width: 100.,
        height: 20.,
    };

    /// A see-through window 120 × 30 points with a block of half-transparent red ink at x 30–50, y 10–16.
    fn picture(ink: bool) -> (Vec<u8>, usize, usize) {
        let (width, height) = (120 * SCALE, 30 * SCALE);
        let mut rgba = vec![0; width * height * 4];
        if ink {
            for y in 10 * SCALE..16 * SCALE {
                for x in 30 * SCALE..50 * SCALE {
                    let at = (y * width + x) * 4;
                    rgba[at..at + 4].copy_from_slice(&[128, 0, 0, 128]);
                }
            }
        }
        (rgba, width, height)
    }

    fn burst(ink: bool, rows: &[RowRect]) -> Option<Burst> {
        let (rgba, width, height) = picture(ink);
        let picture = Picture {
            rgba: &rgba,
            width,
            height,
            scale: SCALE as f64,
        };
        Burst::new(&picture, rows, 7)
    }

    #[test]
    fn a_row_becomes_its_own_ink_where_it_was() {
        let burst = burst(true, &[ROW]).unwrap();
        let dots = burst.dots(0.).collect::<Vec<_>>();
        // A point apart: 20 × 6 of them.
        assert_eq!(dots.len(), 120);
        for dot in dots {
            assert!((30. ..50.).contains(&dot.x) && (10. ..16.).contains(&dot.y));
            assert_eq!(dot.color[..3], [1., 0., 0.]);
            assert!((dot.color[3] - 0.5).abs() < 0.01);
        }
    }

    #[test]
    fn an_empty_row_or_one_outside_the_picture_has_no_specks() {
        assert!(burst(false, &[ROW]).is_none());
        assert!(burst(true, &[]).is_none());
        assert!(burst(true, &[RowRect { y: 400., ..ROW }]).is_none());
    }

    #[test]
    fn specks_drift_left_then_fade_away() {
        let mut burst = burst(true, &[ROW]).unwrap();
        burst.start(100.);
        let mean = |now: f64| {
            let dots = burst.dots(now).collect::<Vec<_>>();
            dots.iter().map(|d| d.x).sum::<f64>() / dots.len() as f64
        };
        assert!(mean(100.35) < mean(100.) - 5.);
        assert!(burst.moving(100.5));
        assert!(burst.dots(100.9).all(|d| d.color[3] < 0.5));
        assert!(!burst.moving(101.3));
        assert_eq!(burst.dots(101.3).count(), 0);
    }

    #[test]
    fn many_rows_share_the_specks() {
        let burst = burst(true, &[ROW; 40]).unwrap();
        assert_eq!(burst.specks.len(), 120 * MAX_ROWS);
        let mut random = Random(1);
        let mut items = (0..5_000).collect::<Vec<_>>();
        random.keep(&mut items, TOTAL / MAX_ROWS);
        items.sort_unstable();
        items.dedup();
        assert_eq!(items.len(), TOTAL / MAX_ROWS);
    }
}
