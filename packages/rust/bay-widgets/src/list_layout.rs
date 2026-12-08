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

    pub fn len(&self) -> usize {
        self.tops.len()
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
