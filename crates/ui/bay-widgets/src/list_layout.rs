//! A list's layout by its items' keys and heights: where each row sits, which rows a scroll position shows (with some
//! overscan, so fast scrolling doesn't show gaps), and moving through or scrolling to rows by key. The sidebar's rows
//! change height (groups, folders, headers), so heights are per row; keys keep a row's place across reorders.

use std::collections::HashMap;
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

/// Where a row lands when scrolled to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    /// Only as far as it takes to show it whole.
    Nearest,
    Top,
    Center,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ListLayout {
    keys: Vec<String>,
    tops: Vec<f32>,
    bottoms: Vec<f32>,
    index: HashMap<String, usize>,
    total: f32,
}

impl ListLayout {
    pub fn new(items: &[ListItem]) -> Self {
        let n = items.len();
        let mut keys = Vec::with_capacity(n);
        let mut tops = Vec::with_capacity(n);
        let mut bottoms = Vec::with_capacity(n);
        let mut index = HashMap::with_capacity(n);
        let mut top = 0.0;
        for (i, item) in items.iter().enumerate() {
            let height = item.height.max(0.0);
            keys.push(item.key.clone());
            tops.push(top);
            bottoms.push(top + height);
            index.insert(item.key.clone(), i);
            top += height;
        }
        Self {
            keys,
            tops,
            bottoms,
            index,
            total: top,
        }
    }

    /// Height-only layout without per-row key cloning or HashMap indexing (for `VirtualList` viewport culling).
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
            keys: Vec::new(),
            tops,
            bottoms,
            index: HashMap::new(),
            total: top,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.tops.is_empty()
    }

    pub fn total_height(&self) -> f32 {
        self.total
    }

    pub fn key(&self, index: usize) -> Option<&str> {
        self.keys.get(index).map(String::as_str)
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

    fn rows(heights: &[f32]) -> ListLayout {
        let items: Vec<ListItem> = heights
            .iter()
            .enumerate()
            .map(|(i, h)| ListItem::new(format!("r{i}"), *h))
            .collect();
        ListLayout::new(&items)
    }

    #[test]
    fn larger_interface_keeps_the_first_visible_row_and_draws_fewer_rows() {
        let layout = rows(&[36.; 100]);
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
            let layout = rows(&heights);
            let rendered = ListLayout::from_heights(heights.iter().copied());
            assert_eq!(rendered.tops, layout.tops);
            assert_eq!(rendered.bottoms, layout.bottoms);
            assert_eq!(rendered.total_height(), layout.total_height());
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
