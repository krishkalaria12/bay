//! Clipped fold bodies and retained closing rows on the virtual sidebar.

use bay_runtime::sidebar::SidebarLayout;
use bay_runtime::sidebar_rows::Frame;
use gpui::{AnyElement, Context, Window, div, prelude::*, px};

use super::rows::RowContext;
use crate::window::BrowserWindow;

pub fn sample(
    view: &mut BrowserWindow,
    width: f32,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> (Vec<Frame>, SidebarLayout) {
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
    // Settled rows over the same layout sample alike: the last ones are kept rather than sampled again.
    let mut frames = match &view.sidebar.settled {
        Some((layout, frames))
            if std::rc::Rc::ptr_eq(layout, &expanded) && !view.sidebar.rows.moving(now) =>
        {
            frames.clone()
        }
        _ => {
            let frames = view
                .sidebar
                .rows
                .sample(b, &view.id, &expanded, now, cx.reduce_motion());
            view.sidebar.settled =
                (!view.sidebar.rows.moving(now)).then(|| (expanded.clone(), frames.clone()));
            frames
        }
    };
    if view.sidebar.rows.moving(now) {
        window.request_animation_frame();
    }
    let list_top = if super::field_shown(b, &view.id) {
        super::FIELD_TOP + super::field_height(b)
    } else {
        crate::window::layout::SIDEBAR_HEADER
    };
    super::drag_motion::sample(view, &mut frames, window, cx);
    let mut rows = Vec::new();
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
    let layout = SidebarLayout { rows, height: y };
    super::drag_motion::retarget_scroll(view, &layout, cx);
    (frames, layout)
}

fn describe(frame: &Frame) -> serde_json::Value {
    serde_json::json!({ "key": frame.key, "height": frame.height, "gap": frame.gap, "lead": frame.lead, "body": frame.body, "alpha": frame.opacity, "bodyAlpha": frame.body_opacity, "fold": frame.progress, "interactive": frame.interactive, "closing": frame.ghost.is_some(), "children": frame.children.iter().map(describe).collect::<Vec<_>>() })
}

pub fn render(
    frame: &Frame,
    context: &RowContext,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let header = frame.row.as_ref().map(|row| match &frame.ghost {
        Some((tab, active)) => context.closing(tab, *active, cx),
        None => context.row(row, window, cx),
    });
    let children = frame
        .children
        .iter()
        .map(|child| render(child, context, window, cx))
        .collect::<Vec<_>>();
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
