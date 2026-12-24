//! The sidebar's Clear: the cleared rows break into their own pixels, which blow away as the rows close
//! (bay_runtime::clear_specks).

use std::collections::HashSet;

use bay_runtime::clear_specks::{Burst, MAX_ROWS, Picture, RowRect};
use gpui::{AnyElement, App, Bounds, Rgba, Window, canvas, fill, point, prelude::*, px, size};

use crate::window::BrowserWindow;

/// The rows Clear would put away that the list shows, where they are in the window.
fn rows(view: &BrowserWindow, cx: &App) -> Vec<RowRect> {
    let Some(settled) = &view.sidebar.settled else {
        return Vec::new();
    };
    let b = &view.shell.read(cx).store;
    let cleared = b
        .clean_up_candidates(&view.id, 0., b.now(), None)
        .into_iter()
        .map(|id| format!("t:{id}"))
        .collect::<HashSet<_>>();
    let list = view.sidebar.scroll.bounds();
    let (top, bottom) = (
        f64::from(f32::from(list.top())),
        f64::from(f32::from(list.bottom())),
    );
    // Only rows the list drew have a place to trust: the others' is from when they last were.
    let shown = bay_widgets::visible_range(&settled.list_layout, &view.sidebar.scroll);
    let first = usize::from(settled.top_gap > 0.);
    shown
        .filter_map(|i| settled.frames.get(i.checked_sub(first)?))
        .filter(|frame| cleared.contains(&frame.key))
        .filter_map(|frame| super::drag_motion::row_rect(&view.id, &frame.key, cx))
        .filter_map(|row| {
            let y = row.y.max(top);
            let height = (row.y + row.height).min(bottom) - y;
            (height > 0.).then_some(RowRect { y, height, ..row })
        })
        .take(MAX_ROWS)
        .collect()
}

/// Breaks up the rows Clear is about to put away, while the window still shows them. Where a window can't be drawn to a
/// picture (Windows, Linux) they just go.
pub fn start(view: &mut BrowserWindow, window: &Window, cx: &mut App) {
    if cx.reduce_motion() {
        return;
    }
    let rows = rows(view, cx);
    if rows.is_empty() {
        return;
    }
    let now = crate::motion::now();
    let Ok(image) = window.render_to_image(1.) else {
        return;
    };
    let picture = Picture {
        rgba: image.as_raw(),
        width: image.width() as usize,
        height: image.height() as usize,
        scale: f64::from(window.scale_factor()),
    };
    let Some(mut burst) = Burst::new(&picture, &rows, now.to_bits()) else {
        return;
    };
    let started = crate::motion::now();
    burst.start(started);
    super::dev::record(|| {
        serde_json::json!({
            "kind": "clearStart", "window": view.id, "at": started, "rows": rows.len(),
            "ms": (started - now) * 1000.,
        })
    });
    view.sidebar.clear = Some(burst);
    if crate::feature_metrics::counted(&view.shell.read(cx).store, &view.id) {
        crate::diagnostics::hit("clear_animations");
    }
}

/// The specks, over the window.
pub fn render(view: &BrowserWindow) -> Option<AnyElement> {
    let now = crate::motion::now();
    let burst = view.sidebar.clear.as_ref().filter(|b| b.moving(now))?;
    let dots = burst.dots(now).collect::<Vec<_>>();
    super::dev::record(
        || serde_json::json!({"kind": "clear", "window": view.id, "at": now, "dots": dots.len()}),
    );
    Some(
        canvas(
            |_, _, _| {},
            move |_, (), window, _| {
                let scale = f64::from(window.scale_factor());
                window.paint_layer(|window| {
                    for dot in dots {
                        // Quads land on whole pixels: a speck keeps its weight by fading for what rounding adds.
                        let side = (dot.size * scale).round().max(1.) / scale;
                        let [r, g, b, a] = dot.color;
                        let weight = (dot.size / side).powi(2).min(1.) as f32;
                        let origin = point(
                            px((dot.x - side / 2.) as f32),
                            px((dot.y - side / 2.) as f32),
                        );
                        let side = px(side as f32);
                        window.paint_quad(fill(
                            Bounds::new(origin, size(side, side)),
                            Rgba {
                                r,
                                g,
                                b,
                                a: a * weight,
                            },
                        ));
                    }
                });
            },
        )
        .absolute()
        .inset_0()
        .into_any_element(),
    )
}
