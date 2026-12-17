//! The sidebar's spaces side by side while two fingers page between them (SpaceSwipe.tsx with usePageStyle): the
//! space shown and the spaces it pages past, each a page wide, placed by the pager's position.

use gpui::{AnyElement, Context, Window, div, prelude::*, px};

use bay_theme::Theme;

use super::inner_width;
use super::rows::RowContext;
use crate::window::BrowserWindow;

/// `list` (the shown space's rows) in its page, with the pages either side while the pager is off its space.
pub fn paged(
    view: &BrowserWindow,
    _theme: &Theme,
    width: f32,
    list: AnyElement,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    // Toward the Library, before the first space, the whole sidebar is the page that moves (library_slide.rs).
    let offset = if view.motion.pager.lead_reveal() > 0. {
        0.
    } else {
        view.motion.pager_offset()
    };
    if offset.abs() < 0.001 {
        return list;
    }
    let selected = view.motion.pager.selected;
    let neighbours: Vec<(isize, String)> = {
        let b = &view.shell.read(cx).store;
        view.motion
            .pager_neighbours()
            .filter_map(|d| {
                let slot = selected as isize + d;
                usize::try_from(slot)
                    .ok()
                    .and_then(|i| b.space_order.get(i))
                    .map(|id| (d, id.clone()))
            })
            .collect()
    };
    let place = |d: isize| ((d as f64 - offset) * f64::from(width)) as f32;
    let mut pages = div().relative().size_full().overflow_hidden().child(
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .w(px(width))
            .left(px(place(0)))
            .child(list),
    );
    for (d, space) in neighbours {
        let neighbour_theme = view.space_theme(&space, window, cx);
        let rows = neighbour_rows(view, &neighbour_theme, width, &space, window, cx);
        pages = pages.child(
            div()
                .id(gpui::SharedString::from(format!("sidebar-page-{space}")))
                .absolute()
                .top_0()
                .bottom_0()
                .w(px(width))
                .left(px(place(d)))
                .px(px(crate::window::layout::SIDEBAR_INSET))
                .overflow_hidden()
                .flex()
                .flex_col()
                .children(rows),
        );
    }
    pages.into_any_element()
}

/// A neighbour space's rows as the sidebar would show them.
fn neighbour_rows(
    view: &BrowserWindow,
    theme: &Theme,
    width: f32,
    space: &str,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> Vec<AnyElement> {
    let layout = super::layouts::layout(
        view.shell.read(cx),
        &view.id,
        Some(space),
        inner_width(width) as f64,
        false,
    );
    let ctx = RowContext::new(view, theme, width, cx).in_space(space, cx);
    let rows = &layout.rows;
    let height = f64::from(f32::from(window.viewport_size().height));
    rows.iter()
        .take_while(|row| row.y < height)
        .enumerate()
        .map(|(i, r)| {
            let next = rows.get(i + 1).map_or(r.y + r.height, |n| n.y);
            div()
                .flex_none()
                .h(px((next - r.y) as f32))
                .child(ctx.row(r, window, cx))
                .into_any_element()
        })
        .collect()
}
