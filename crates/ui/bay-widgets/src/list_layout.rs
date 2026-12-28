//! Per-row heights determine the visible range, including overscan above and below the viewport.
//! The virtual list keeps the item keys for anchoring across reorders.

use std::ops::Range;

/// Rows drawn beyond the visible ones, in points, above and below.
pub const OVERSCAN: f32 = 240.0;

#[derive(Clone, Debug, PartialEq)]
pub struct ListItem {
    pub key: String,
    pub height: f32,
}

impl ListItem {
    pub fn new(key: impl Into<String>, height: f32) -> Self {
        Self {
            key: key.into(),
            height,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ListLayout {
    tops: Vec<f32>,
    bottoms: Vec<f32>,
    total: f32,
}

impl ListLayout {
    pub fn from_heights(heights: impl IntoIterator<Item = f32>) -> Self {
        let iter = heights.into_iter();
        let (cap, _) = iter.size_hint();
        let mut tops = Vec::with_capacity(cap);
        let mut bottoms = Vec::with_capacity(cap);
        let mut top = 0.0;
        for h in iter {
            let height = h.max(0.0);
            tops.push(top);
            bottoms.push(top + height);
            top += height;
        }
        Self {
            tops,
            bottoms,
            total: top,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.tops.is_empty()
    }

    pub fn total_height(&self) -> f32 {
        self.total
    }

    /// A row's top and height.
    pub fn band(&self, index: usize) -> Option<(f32, f32)> {
        let top = *self.tops.get(index)?;
        Some((top, self.bottoms[index] - top))
    }

    /// The rows a viewport of `height` at `scroll_top` shows, with `overscan` points more above and below.
    pub fn visible(&self, scroll_top: f32, height: f32, overscan: f32) -> Range<usize> {
        if self.is_empty() {
            return 0..0;
        }
        let top = (scroll_top - overscan).max(0.0);
        let bottom = scroll_top + height + overscan;
        // The first row whose bottom is below `top`, and the first whose top is at or past `bottom`.
        let start = self.bottoms.partition_point(|b| *b <= top);
        let end = self.tops.partition_point(|t| *t < bottom);
        start..end.max(start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn larger_interface_keeps_the_first_visible_row_and_draws_fewer_rows() {
        let layout = ListLayout::from_heights([36.; 100]);
        let top = 22. * 36. + 6.;
        let standard = layout.visible(top, 360., 0.);
        let enlarged = layout.visible(top, 360. / 1.25, 0.);
        assert_eq!(standard, 22..33);
        assert_eq!(enlarged, 22..31);
        assert_eq!(layout.band(enlarged.start), Some((top - 6., 36.)));
    }

    #[test]
    fn seeded_layout_matches_linear_visibility() {
        const SEED: u64 = 0x1157_2026;
        let mut state = SEED;
        for case in 0..128 {
            let mut next = || {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                (state >> 32) as usize
            };
            let heights: Vec<_> = (0..next() % 65)
                .map(|_| (next() % 80) as f32 - 8.0)
                .collect();
            let layout = ListLayout::from_heights(heights.iter().copied());
            let scroll = (next() % 3000) as f32;
            let viewport = (next() % 600 + 1) as f32;
            let overscan = (next() % 100) as f32;
            let mut top = 0.0;
            let mut first = heights.len();
            let mut end = 0;
            for (index, height) in heights.iter().enumerate() {
                let height = height.max(0.0);
                assert_eq!(
                    layout.band(index),
                    Some((top, height)),
                    "seed={SEED:#x} case={case} row={index}"
                );
                if top + height > (scroll - overscan).max(0.0) && first == heights.len() {
                    first = index;
                }
                if top < scroll + viewport + overscan {
                    end = index + 1;
                }
                top += height;
            }
            assert_eq!(layout.total_height(), top, "seed={SEED:#x} case={case}");
            assert_eq!(
                layout.visible(scroll, viewport, overscan),
                first..end.max(first),
                "seed={SEED:#x} case={case} heights={heights:?}"
            );
        }
    }
}
