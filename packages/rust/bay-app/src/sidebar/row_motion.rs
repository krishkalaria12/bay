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
    let live = crate::live::sidebar_blocks(b, &view.id, None);
    let files = crate::mac::files::rows(b, &view.id, None);
    let mut expanded = bay_runtime::sidebar::sidebar_layout_expanded(
        b,
        &view.id,
        None,
        super::inner_width(width) as f64,
        super::field_shown(b, &view.id),
        &live,
        &files,
    );
    if crate::tidy::divider::has_buttons(b, &view.id, None) {
        expanded.add_room_under("divider", crate::tidy::divider::BUTTONS_GAP);
    }
    let now = crate::motion::now();
    let mut frames = view
        .sidebar
        .rows
        .sample(b, &view.id, &expanded, now, cx.reduce_motion());
    if view.sidebar.rows.moving(now) {
        window.request_animation_frame();
    }
    let mut rows = Vec::new();
    let mut y = expanded.rows.first().map_or(0., |r| r.y);
    for frame in &mut frames {
        frame.place(y, &mut rows);
        y += frame.height + frame.gap;
    }
    super::dev::record(serde_json::json!({
        "kind": "rows", "window": view.id, "at": now,
        "listTop": if super::field_shown(b, &view.id) { super::FIELD_TOP + super::field_height(b) } else { crate::window::layout::SIDEBAR_HEADER },
        "scrollY": f32::from(view.sidebar.scroll.offset().y),
        "rows": rows.iter().map(|row| serde_json::json!({"key": row.key, "y": row.y, "height": row.height, "indent": row.indent})).collect::<Vec<_>>(),
        "blocks": frames.iter().map(describe).collect::<Vec<_>>(),
    }));
    (frames, SidebarLayout { rows, height: y })
}

fn describe(frame: &Frame) -> serde_json::Value {
    serde_json::json!({ "key": frame.key, "height": frame.height, "gap": frame.gap, "body": frame.body, "alpha": frame.opacity, "bodyAlpha": frame.body_opacity, "fold": frame.progress, "interactive": frame.interactive, "closing": frame.ghost.is_some(), "children": frame.children.iter().map(describe).collect::<Vec<_>>() })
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
        .h(px((frame.height + frame.gap) as f32))
        .w_full()
        .flex_none()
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
