//! Clipped fold bodies and retained closing rows on the virtual sidebar.

use std::ops::Range;
use std::rc::Rc;

use bay_runtime::sidebar::SidebarLayout;
use bay_runtime::sidebar_rows::Frame;
use bay_widgets::ListLayout;
use gpui::{AnyElement, Context, Window, div, prelude::*, px};

use super::rows::RowContext;
use crate::window::BrowserWindow;

pub struct Settled {
    pub expanded: Rc<SidebarLayout>,
    pub top_gap: f32,
    pub frames: Rc<Vec<Frame>>,
    pub animated: Rc<SidebarLayout>,
    pub list_layout: Rc<ListLayout>,
}

fn build_list_layout(top_gap: f32, frames: &[Frame]) -> Rc<ListLayout> {
    let heights = (top_gap > 0.)
        .then_some(top_gap)
        .into_iter()
        .chain(
            frames
                .iter()
                .map(|frame| (frame.height + frame.gap + frame.lead) as f32),
        )
        .chain(std::iter::once(24.));
    Rc::new(ListLayout::from_heights(heights))
}

pub fn sample(
    view: &mut BrowserWindow,
    width: f32,
    top_gap: f32,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> (Rc<Vec<Frame>>, Rc<SidebarLayout>, Rc<ListLayout>) {
    let shell = view.shell.clone();
    let b = &shell.read(cx).store;
    let expanded = super::layouts::layout(
        shell.read(cx),
        &view.id,
        None,
        super::inner_width(width) as f64,
        true,
    );
    let now = crate::motion::now();
    let rows_moving = view.sidebar.rows.moving(now);
    let drag_idle = view.sidebar.drag.is_idle();
    // Settled rows over the same layout with no active drag: reuse cached Rc<Frames>, Rc<SidebarLayout> and Rc<ListLayout> with zero cloning.
    if !rows_moving
        && drag_idle
        && let Some(settled) = &view.sidebar.settled
        && Rc::ptr_eq(&settled.expanded, &expanded)
        && settled.top_gap.to_bits() == top_gap.to_bits()
    {
        return (
            settled.frames.clone(),
            settled.animated.clone(),
            settled.list_layout.clone(),
        );
    }
    let mut frames = match &view.sidebar.settled {
        Some(settled) if Rc::ptr_eq(&settled.expanded, &expanded) && !rows_moving => {
            (*settled.frames).clone()
        }
        _ => view
            .sidebar
            .rows
            .sample(b, &view.id, &expanded, now, cx.reduce_motion()),
    };
    let rows_moving = view.sidebar.rows.moving(now);
    if rows_moving {
        window.request_animation_frame();
    }
    let list_top = if super::field_shown(b, &view.id) {
        super::FIELD_TOP + super::field_height(b)
    } else {
        crate::window::layout::SIDEBAR_HEADER
    };
    super::drag_motion::sample(view, &mut frames, window, cx);
    let mut rows = Vec::with_capacity(expanded.rows.len());
    let mut y = expanded.rows.first().map_or(0., |r| r.y);
    for frame in &mut frames {
        frame.place(y, &mut rows);
        y += frame.height + frame.gap + frame.lead;
    }
    super::dev::record(|| {
        serde_json::json!({
            "kind": "rows", "window": view.id, "at": now,
            "listTop": list_top,
            "scrollY": f32::from(view.sidebar.scroll.offset().y),
            "rows": rows.iter().map(|row| serde_json::json!({"key": row.key, "y": row.y, "height": row.height, "indent": row.indent})).collect::<Vec<_>>(),
            "blocks": frames.iter().map(describe).collect::<Vec<_>>(),
        })
    });
    let layout = Rc::new(SidebarLayout { rows, height: y });
    super::drag_motion::retarget_scroll(view, &layout, cx);
    let list_layout = build_list_layout(top_gap, &frames);
    let frames = Rc::new(frames);
    if !rows_moving && view.sidebar.drag.is_idle() {
        view.sidebar.settled = Some(Settled {
            expanded,
            top_gap,
            frames: frames.clone(),
            animated: layout.clone(),
            list_layout: list_layout.clone(),
        });
    } else if rows_moving {
        view.sidebar.settled = None;
    }
    (frames, layout, list_layout)
}

fn describe(frame: &Frame) -> serde_json::Value {
    serde_json::json!({ "key": frame.key, "height": frame.height, "gap": frame.gap, "lead": frame.lead, "body": frame.body, "alpha": frame.opacity, "bodyAlpha": frame.body_opacity, "fold": frame.progress, "interactive": frame.interactive, "closing": frame.ghost.is_some(), "children": frame.children.iter().map(describe).collect::<Vec<_>>() })
}

pub fn render(
    frame: &Frame,
    band: Range<f64>,
    context: &RowContext,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
    skipped: &mut usize,
) -> AnyElement {
    let editing = context.renaming.as_deref();
    let header = frame.row.as_ref().map(|row| {
        if (band.start >= frame.lead + frame.header || band.end <= frame.lead)
            && editing != Some(row.key.as_str())
        {
            return div().h(px(frame.header as f32)).into_any_element();
        }
        match &frame.ghost {
            Some((tab, active)) => context.closing(tab, *active, cx),
            None => context.row(row, window, cx),
        }
    });
    let mut children = Vec::new();
    let omitted = frame.for_each_visible_child(band, editing, |child, space, band| {
        if space > 0. {
            children.push(div().h(px(space as f32)).flex_none().into_any_element());
        }
        children.push(render(child, band, context, window, cx, skipped));
    });
    *skipped += omitted;
    div()
        .relative()
        .h(px((frame.height + frame.gap + frame.lead) as f32))
        .w_full()
        .flex_none()
        .pt(px(frame.lead as f32))
        .child(super::drag_motion::anchor(
            &context.window_id,
            &frame.key,
            frame.row.as_ref().map_or(0., |r| r.indent),
            frame.gap,
            frame.lead,
        ))
        .opacity(frame.opacity as f32)
        .when(!frame.interactive, |d| d.pointer_events_none())
        .child(
            div()
                .h(px(frame.height as f32))
                .w_full()
                .when(frame.clip, |d| d.overflow_hidden())
                .children(header)
                .when(!children.is_empty(), |d| {
                    d.child(
                        div()
                            .h(px(frame.body as f32))
                            .w_full()
                            .when(frame.body_clip, |d| d.overflow_hidden())
                            .opacity(frame.body_opacity as f32)
                            .child(
                                div()
                                    .w_full()
                                    .pt(px(frame.pad as f32))
                                    .flex()
                                    .flex_col()
                                    .children(children),
                            ),
                    )
                }),
        )
        .into_any_element()
}
