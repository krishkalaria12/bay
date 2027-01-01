//! Session-only scroll positions. Keep row identities, not search text or URLs.
use std::cell::RefCell;
use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use gpui::{
    Div, InteractiveElement, ScrollHandle, Stateful, StatefulInteractiveElement, div, point, px,
};

use crate::{ListItem, ListLayout};

fn digest(key: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    hasher.finish()
}

type Rows = Rc<[(u64, f32)]>;

/// A virtual list's rows, laid out once. A long list keeps this between frames and makes it again when its rows change.
pub struct ListRows {
    pub layout: Rc<ListLayout>,
    places: Rows,
}

impl ListRows {
    pub fn new(items: &[ListItem]) -> Self {
        Self {
            layout: Rc::new(ListLayout::from_heights(items.iter().map(|i| i.height))),
            places: places(items),
        }
    }
}

fn places(items: &[ListItem]) -> Rows {
    let mut top = 0.;
    items
        .iter()
        .map(|item| {
            let row = (digest(&item.key), top);
            top += item.height;
            row
        })
        .collect()
}

#[derive(Clone, Default)]
pub struct PanelScroll {
    handle: ScrollHandle,
    rows: Rc<RefCell<Rows>>,
}

#[derive(Default)]
pub struct PanelPositions(VecDeque<(u64, u64, PanelScroll)>);

// An internal page view is discarded on navigation. The bounded session cache lets Back
// restore it, while the tab in the panel key keeps simultaneously open pages independent.
impl gpui::Global for PanelPositions {}

impl PanelPositions {
    pub fn get(&mut self, panel: impl Hash, filter: impl Hash) -> PanelScroll {
        let (id, query) = (digest(panel), digest(filter));
        let saved = self
            .0
            .iter()
            .position(|(p, q, _)| (*p, *q) == (id, query))
            .and_then(|i| self.0.remove(i))
            .map(|(_, _, value)| value)
            .unwrap_or_default();
        self.0.push_front((id, query, saved.clone()));
        self.0.truncate(32);
        saved
    }

    pub fn clear(&mut self, panel: impl Hash) {
        let id = digest(panel);
        self.0.retain(|(p, _, _)| *p != id);
    }
}

/// Prefer the next row in a tie. At the very top, keep revealing new content.
fn restore(previous: &[(u64, f32)], current: &[(u64, f32)], top: f32) -> f32 {
    if top <= 0. || previous.is_empty() || previous == current {
        return top;
    }
    let at = previous
        .partition_point(|(_, y)| *y <= top)
        .saturating_sub(1);
    let offset = top - previous[at].1;
    let index = previous
        .iter()
        .enumerate()
        .map(|(i, (key, _))| (*key, i))
        .collect::<std::collections::HashMap<_, _>>();
    current
        .iter()
        .filter_map(|(key, y)| Some((*index.get(key)?, y)))
        .min_by_key(|(i, _)| (i.abs_diff(at), *i < at))
        .map_or(0., |(_, y)| (y + offset).max(0.))
}

impl PanelScroll {
    pub fn handle(&self) -> &ScrollHandle {
        &self.handle
    }

    pub fn clear(&self) {
        *self.rows.borrow_mut() = Rows::default();
        self.handle.set_offset(point(px(0.), px(0.)));
    }

    fn update(&self, rows: Rows) -> bool {
        // The very rows it showed last.
        if Rc::ptr_eq(&self.rows.borrow(), &rows) {
            return false;
        }
        let top = -f32::from(self.handle.offset().y);
        let target = restore(&self.rows.borrow(), &rows, top);
        *self.rows.borrow_mut() = rows;
        if (target - top).abs() < 0.5 {
            return false;
        }
        self.handle.set_offset(point(px(0.), px(-target)));
        true
    }

    /// Virtual lists already know each row's height before layout.
    pub fn list(&self, items: &[ListItem]) -> &ScrollHandle {
        self.update(places(items));
        &self.handle
    }

    /// `list` for rows kept between frames: nothing to do while they're the same ones.
    pub fn rows(&self, rows: &ListRows) -> &ScrollHandle {
        self.update(rows.places.clone());
        &self.handle
    }

    /// For grids several items can share a child. Headers may be skipped.
    pub fn children(
        &self,
        id: impl Into<gpui::ElementId>,
        keys: impl IntoIterator<Item = (usize, impl Hash)>,
    ) -> Stateful<Div> {
        let keys: Vec<_> = keys.into_iter().map(|(i, key)| (i, digest(key))).collect();
        self.measured(id, move |handle| {
            keys.iter()
                .filter_map(|(i, key)| {
                    let bounds = handle.bounds_for_item(*i)?;
                    Some((*key, f32::from(bounds.top() - handle.bounds().top())))
                })
                .collect()
        })
    }

    /// Nested controls provide their own content-relative coordinates after layout.
    pub fn measured<K: Hash>(
        &self,
        id: impl Into<gpui::ElementId>,
        measure: impl Fn(&ScrollHandle) -> Vec<(K, f32)> + 'static,
    ) -> Stateful<Div> {
        let saved = self.clone();
        div()
            .on_children_prepainted(move |_, window, _| {
                let rows = measure(&saved.handle)
                    .into_iter()
                    .map(|(key, top)| (digest(key), top))
                    .collect();
                if saved.update(rows) {
                    window.request_animation_frame();
                }
            })
            .id(id)
            .track_scroll(&self.handle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_insertions_and_removals_with_a_local_offset() {
        let rows = [(1, 0.), (2, 40.), (3, 80.), (4, 120.)];
        assert_eq!(restore(&rows, &[(1, 0.), (2, 90.)], 49.), 99.);
        assert_eq!(restore(&rows, &[(1, 0.), (3, 50.)], 49.), 59.);
        assert_eq!(restore(&rows, &[(1, 0.)], 89.), 9.);
        assert_eq!(restore(&rows, &[(5, 0.)], 89.), 0.);
        assert_eq!(restore(&rows, &[(1, 50.)], 0.), 0.);
    }

    #[test]
    fn rows_kept_between_frames_scroll_as_rows_made_again() {
        let items = |ids: std::ops::Range<u32>| -> Vec<ListItem> {
            ids.map(|i| ListItem::new(i.to_string(), 30. + (i % 3) as f32))
                .collect()
        };
        let (kept, made) = (PanelScroll::default(), PanelScroll::default());
        let offset = |scroll: &PanelScroll| f32::from(scroll.handle().offset().y);
        for (ids, top) in [
            (0..500, -7_000.),
            // Scrolled to the end, then its last rows go.
            (0..500, -15_000.),
            (0..400, -12_000.),
            // New rows above.
            (100..400, -900.),
            (90..400, 0.),
        ] {
            let list = items(ids);
            let rows = ListRows::new(&list);
            for _ in 0..3 {
                assert_eq!(kept.rows(&rows).offset(), made.list(&list).offset());
            }
            assert_eq!(rows.layout.total_height(), {
                list.iter().map(|i| i.height).sum::<f32>()
            });
            for scroll in [&kept, &made] {
                scroll.handle().set_offset(point(px(0.), px(top)));
            }
            kept.rows(&rows);
            assert_eq!(offset(&kept), top, "the same rows never move it");
        }
    }

    #[test]
    fn new_filters_start_at_top_and_clearing_forgets_all_queries() {
        let mut positions = PanelPositions::default();
        let saved = positions.get("history", "a");
        saved.handle().set_offset(point(px(0.), px(-23.)));
        assert_eq!(positions.get("history", "b").handle().offset().y, px(0.));
        assert_eq!(positions.get("history", "a").handle().offset().y, px(-23.));
        positions.clear("history");
        assert_eq!(positions.get("history", "a").handle().offset().y, px(0.));
    }
}
