//! Fixed row geometry lets the Library restore a position before asking for any icons or images.

use std::cell::Cell;
use std::rc::Rc;

use bay_runtime::library::lists::{ArchiveEntry, Grid, SpaceColumn};
use bay_theme::design::{TextRole, space};
use bay_widgets::ui::{ButtonSize, ListRow};
use bay_widgets::{ListItem, ListLayout, PanelScroll, virtual_list_shared};
use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, SharedString, Styled, Window,
    div, px,
};

pub(super) const SLICE: f32 = ListRow::TALL + 2. * space::TIGHT;

pub(super) fn archive(
    entries: &[ArchiveEntry],
    compact: bool,
    filter: bool,
    restore: bool,
) -> Vec<ListItem> {
    let height = if compact { ListRow::TALL } else { SLICE };
    let mut items = Vec::with_capacity(entries.len() + 2);
    let mut top = space::TIGHT;
    if filter {
        top += ButtonSize::Regular.height() + space::ROW;
    }
    items.push(ListItem::new("top", top));
    items.extend(entries.iter().map(|e| ListItem::new(e.key(), height)));
    let mut bottom = space::PAGE;
    if restore {
        bottom += ButtonSize::Small.height();
    }
    items.push(ListItem::new("bottom", bottom));
    items
}

pub(super) fn column(column: &SpaceColumn) -> Vec<ListItem> {
    let mut items = Vec::new();
    let row = |id: &String| ListItem::new(id, ListRow::HEIGHT);
    items.extend(column.folders.iter().map(|(id, _)| row(id)));
    items.extend(column.pinned.iter().map(row));
    if !items.is_empty() && !column.open.is_empty() {
        items.push(ListItem::new("separator", 1. + 2. * space::TIGHT));
    }
    items.extend(column.open.iter().map(row));
    items.push(ListItem::new("bottom", space::SMALL));
    items
}

pub(super) fn grid(g: Grid, ids: &[String]) -> Vec<ListItem> {
    let height = g.card_height as f32
        + space::SMALL
        + TextRole::Label.line()
        + TextRole::Support.line()
        + g.cell.1 as f32;
    let mut items = Vec::with_capacity(ids.len() + 2);
    items.push(ListItem::new("top", space::TIGHT));
    // All cells in a row share a top. Keep every id for anchoring when the column count changes.
    for (index, id) in ids.iter().enumerate() {
        let last = (index + 1).is_multiple_of(g.columns) || index + 1 == ids.len();
        items.push(ListItem::new(id, if last { height } else { 0. }));
    }
    items.push(ListItem::new("bottom", g.content.2 as f32));
    items
}

pub(super) fn layout(items: &[ListItem]) -> ListLayout {
    ListLayout::from_heights(items.iter().map(|i| i.height).filter(|h| *h > 0.))
}

pub(super) fn reveal(offset: f32, viewport: f32, top: f32, height: f32) -> f32 {
    if viewport <= 0. {
        return offset;
    }
    offset.clamp((top + height - viewport).min(top).max(0.), top)
}

/// Keep each row's normal Tab stops, including its buttons. When Tab reaches an overscan row,
/// bring it into the viewport so traversal can continue in either direction.
pub(super) fn list(
    id: impl Into<SharedString>,
    position: &PanelScroll,
    items: &[ListItem],
    mut row: impl FnMut(usize, &mut Window, &mut App) -> AnyElement + 'static,
) -> AnyElement {
    let id = id.into();
    let handle = position.list(items);
    let height_key = id.clone();
    let scroll = handle.clone();
    let layout = Rc::new(layout(items));
    let list = virtual_list_shared(
        id.clone(),
        layout.clone(),
        handle,
        move |range, window: &mut Window, cx| {
            range
                .map(|at| {
                    let state = window.use_keyed_state((id.clone(), at), cx, |_, cx| {
                        (cx.focus_handle(), Cell::new(false))
                    });
                    let (focus, held) = state.read(cx);
                    let focused = focus.contains_focused(window, cx);
                    if !held.replace(focused)
                        && focused
                        && window.last_input_was_keyboard()
                        && let Some((top, height)) = layout.band(at)
                    {
                        let mut offset = scroll.offset();
                        let next = reveal(
                            -f32::from(offset.y),
                            f32::from(scroll.bounds().size.height),
                            top,
                            height,
                        );
                        if (next + f32::from(offset.y)).abs() >= 0.5 {
                            offset.y = px(-next);
                            scroll.set_offset(offset);
                            window.request_animation_frame();
                        }
                    }
                    div()
                        .size_full()
                        .track_focus(focus)
                        .child(row(at, window, cx))
                        .into_any_element()
                })
                .collect()
        },
    );
    // VirtualList uses the last frame's viewport (an estimate at first draw).
    // Recompute once after layout if a resize exposes more rows.
    let handle = handle.clone();
    div()
        .flex_1()
        .min_h_0()
        .child(list)
        .on_children_prepainted(move |_, window, cx| {
            let height = handle.bounds().size.height;
            let last = window.use_keyed_state(height_key.clone(), cx, |_, _| Cell::new(px(0.)));
            if (last.read(cx).replace(height) - height).abs() >= px(0.5) {
                window.request_animation_frame();
            }
        })
        .into_any_element()
}
