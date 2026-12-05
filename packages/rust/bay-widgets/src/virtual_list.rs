//! `VirtualList`: a scrolling list that draws only the rows its viewport shows (`ListLayout`), each positioned by its
//! key's place. The rows are the caller's; the list owns nothing but the layout.

use std::ops::Range;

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
    layout: ListLayout,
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
    VirtualList {
        id: id.into(),
        layout: ListLayout::new(items),
        scroll: scroll.clone(),
        rows: Box::new(rows),
    }
}

impl VirtualList {
    pub fn layout(&self) -> &ListLayout {
        &self.layout
    }
}

impl RenderOnce for VirtualList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let viewport = self.scroll.bounds().size.height.as_f32();
        let viewport = if viewport > 0.0 {
            viewport
        } else {
            UNKNOWN_VIEWPORT
        };
        let scroll_top = -self.scroll.offset().y.as_f32();
        let range = self.layout.visible(scroll_top, viewport, OVERSCAN);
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
