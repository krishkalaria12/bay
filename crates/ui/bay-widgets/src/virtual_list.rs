//! `VirtualList`: a scrolling list that draws only the rows its viewport shows (`ListLayout`), each positioned by its
//! key's place. The rows are the caller's; the list owns nothing but the layout.

use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, RenderOnce, ScrollHandle,
    StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::list_layout::{ListItem, ListLayout, OVERSCAN};

/// Until the list has been laid out once, it draws as if this tall.
const UNKNOWN_VIEWPORT: f32 = 1600.0;

type RenderRows = Box<dyn FnOnce(Range<usize>, &mut Window, &mut App) -> Vec<AnyElement>>;

#[derive(IntoElement)]
pub struct VirtualList {
    id: gpui::ElementId,
    layout: Rc<ListLayout>,
    scroll: ScrollHandle,
    rows: RenderRows,
}

/// A list of these items, scrolled by `scroll` (keep it to read or set the position), each visible row drawn by `rows`
/// for its index range, in order.
pub fn virtual_list(
    id: impl Into<gpui::ElementId>,
    items: &[ListItem],
    scroll: &ScrollHandle,
    rows: impl FnOnce(Range<usize>, &mut Window, &mut App) -> Vec<AnyElement> + 'static,
) -> VirtualList {
    // Scroll anchoring uses the original items. Rendering only needs the row bands.
    let layout = ListLayout::from_heights(items.iter().map(|item| item.height));
    virtual_list_laid_out(id, layout, scroll, rows)
}

/// `virtual_list` on a layout already made (to ask `visible_range` first and build only those rows).
pub fn virtual_list_laid_out(
    id: impl Into<gpui::ElementId>,
    layout: ListLayout,
    scroll: &ScrollHandle,
    rows: impl FnOnce(Range<usize>, &mut Window, &mut App) -> Vec<AnyElement> + 'static,
) -> VirtualList {
    virtual_list_shared(id, Rc::new(layout), scroll, rows)
}

/// `virtual_list` sharing a cached `Rc<ListLayout>` with zero cloning per frame.
pub fn virtual_list_shared(
    id: impl Into<gpui::ElementId>,
    layout: Rc<ListLayout>,
    scroll: &ScrollHandle,
    rows: impl FnOnce(Range<usize>, &mut Window, &mut App) -> Vec<AnyElement> + 'static,
) -> VirtualList {
    VirtualList {
        id: id.into(),
        layout,
        scroll: scroll.clone(),
        rows: Box::new(rows),
    }
}

/// The rows a list of `layout` scrolled by `scroll` draws now, overscan included: the range its rows are asked for.
pub fn visible_range(layout: &ListLayout, scroll: &ScrollHandle) -> Range<usize> {
    visible_rows(layout, scroll).0
}

/// The same range and its overscanned band in list coordinates, for items with virtual children.
pub fn visible_rows(layout: &ListLayout, scroll: &ScrollHandle) -> (Range<usize>, Range<f32>) {
    let viewport = scroll.bounds().size.height.as_f32();
    let viewport = if viewport > 0.0 {
        viewport
    } else {
        UNKNOWN_VIEWPORT
    };
    // A wheel moves the offset past the end until the list's prepaint clamps it: read it as clamped already, so a long
    // scroll doesn't draw an empty list.
    let end = (layout.total_height() - viewport).max(0.0);
    let scroll_top = (-scroll.offset().y.as_f32()).clamp(0.0, end);
    let band = (scroll_top - OVERSCAN).max(0.)..scroll_top + viewport + OVERSCAN;
    (layout.in_band(band.clone()), band)
}

impl RenderOnce for VirtualList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let range = visible_range(&self.layout, &self.scroll);
        let tops: Vec<(f32, f32)> = range.clone().filter_map(|i| self.layout.band(i)).collect();
        let rows = (self.rows)(range, window, cx);
        let placed = rows.into_iter().zip(tops).map(|(row, (top, height))| {
            div()
                .absolute()
                .left_0()
                .w_full()
                .top(px(top))
                .h(px(height))
                .child(row)
        });
        div()
            .id(self.id)
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(self.layout.total_height()))
                    .children(placed),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scroll_past_the_end_still_shows_the_last_rows() {
        let layout = ListLayout::from_heights([36.; 500]);
        let scroll = ScrollHandle::new();
        scroll.set_offset(gpui::point(gpui::px(0.0), gpui::px(-100_000.0)));
        let (range, band) = visible_rows(&layout, &scroll);
        assert_eq!(
            band,
            18_000. - UNKNOWN_VIEWPORT - OVERSCAN..18_000. + OVERSCAN
        );
        assert_eq!(range.end, 500);
        assert!(range.start > 0 && range.start < 500);
        scroll.set_offset(gpui::point(gpui::px(0.0), gpui::px(0.0)));
        assert_eq!(visible_range(&layout, &scroll).start, 0);
    }
}
