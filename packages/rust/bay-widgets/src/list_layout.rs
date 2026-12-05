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
        let mut layout = Self::default();
        let mut top = 0.0;
        for (i, item) in items.iter().enumerate() {
            let height = item.height.max(0.0);
            layout.keys.push(item.key.clone());
            layout.tops.push(top);
            layout.bottoms.push(top + height);
            layout.index.insert(item.key.clone(), i);
            top += height;
        }
        layout.total = top;
        layout
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub fn total_height(&self) -> f32 {
        self.total
    }

    pub fn key(&self, index: usize) -> Option<&str> {
        self.keys.get(index).map(String::as_str)
    }

    pub fn index_of(&self, key: &str) -> Option<usize> {
        self.index.get(key).copied()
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

    /// The scroll position that shows the row, from `scroll_top` with a viewport of `height`; None when the key isn't
    /// in the list (or, for `Nearest`, when the row shows whole already).
    pub fn scroll_to(&self, key: &str, scroll_top: f32, height: f32, align: Align) -> Option<f32> {
        let (top, row) = self.band(self.index_of(key)?)?;
        let max = (self.total - height).max(0.0);
        let target = match align {
            Align::Top => top,
            Align::Center => top - (height - row) / 2.0,
            Align::Nearest if top < scroll_top => top,
            Align::Nearest if top + row > scroll_top + height => top + row - height,
            Align::Nearest => return None,
        };
        Some(target.clamp(0.0, max))
    }

    /// The row `delta` rows from `from` (the first or last when there's none), clamped to the list; for the keyboard.
    pub fn step(&self, from: Option<&str>, delta: isize) -> Option<&str> {
        if self.is_empty() {
            return None;
        }
        let last = self.len() as isize - 1;
        let at = match from.and_then(|k| self.index_of(k)) {
            Some(i) => (i as isize + delta).clamp(0, last),
            None if delta >= 0 => 0,
            None => last,
        };
        self.key(at as usize)
    }
}
