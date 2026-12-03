//! The players' seek bar (MiniPlayer.tsx SeekBar), a live stream's place in its stead (LiveLabel), and the clock that
//! draws them again while something plays.

use std::cell::RefCell;
use std::collections::HashSet;
use std::time::Duration;

use bay_runtime::media::player::hover_segment;
use bay_runtime::media::session::{format_behind, format_time};
use bay_runtime::media::{MediaTokens, SEEK_HOVER_SEGMENTS, Session};
use bay_widgets::color;
use gpui::{
    AnyElement, App, Context, Entity, FontFeatures, FontWeight, MouseButton, MouseMoveEvent,
    MouseUpEvent, SharedString, Window, canvas, div, prelude::*, px, relative,
};

use super::kit;
use crate::app::Shell;
use crate::window::BrowserWindow;

/// The bar under the pointer, and where it points; the bar a drag holds, and where.
#[derive(Default)]
struct Pointer {
    hover: Option<(String, f64)>,
    drag: Option<(String, f64)>,
}

thread_local! {
    static POINTER: RefCell<Pointer> = RefCell::new(Pointer::default());
    /// Windows whose clock waits to draw again.
    static TICKING: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

/// Draws the window again in `ms`, while something in it plays (useTicker).
pub fn tick(window_id: &str, ms: u64, cx: &mut Context<BrowserWindow>) {
    let id = window_id.to_owned();
    if !TICKING.with_borrow_mut(|t| t.insert(id.clone())) {
        return;
    }
    cx.spawn(async move |view, cx| {
        cx.background_executor()
            .timer(Duration::from_millis(ms))
            .await;
        TICKING.with_borrow_mut(|t| t.remove(&id));
        let _ = view.update(cx, |_, cx| cx.notify());
    })
    .detach();
}

/// Digits as wide as each other, so a time keeps its place as it counts.
pub fn tabular() -> FontFeatures {
    FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]))
}

fn held(key: &str) -> Option<f64> {
    POINTER.with_borrow(|p| p.drag.as_ref().filter(|d| d.0 == key).map(|d| d.1))
}

fn at(key: &str, x: f32) -> f64 {
    let (left, _, width, _) = kit::frame(key).unwrap_or((0., 0., 1., 0.));
    f64::from((x - left) / width.max(1.)).clamp(0., 1.)
}

/// Where the session is shown to be: where a drag on the bar `key` holds it, else where it plays.
pub fn shown_position(key: &str, session: &Session, now: f64) -> f64 {
    match (held(key), session.now.duration) {
        (Some(p), Some(d)) => p * d,
        _ => session.position_at(now),
    }
}

/// The bar of a tab's session: how far it is, the part under the pointer, and a press or drag that seeks.
pub fn seek_bar(
    shell: &Entity<Shell>,
    key: String,
    tab_id: &str,
    progress: f64,
    (height, bar): (f32, f32),
    tokens: &MediaTokens,
) -> AnyElement {
    let drag = held(&key);
    let hover = POINTER
        .with_borrow(|p| p.hover.as_ref().filter(|h| h.0 == key).map(|h| h.1))
        .filter(|_| drag.is_none());
    let filled = |p: f64, fill: &str| {
        div()
            .absolute()
            .left_0()
            .top_0()
            .bottom_0()
            .w(relative(p.clamp(0., 1.) as f32))
            .rounded(px(bar / 2.))
            .bg(color(fill))
    };
    let (press, moved, left) = (key.clone(), key.clone(), key.clone());
    let held_key = key.clone();
    let (seek_shell, seek_tab) = (shell.clone(), tab_id.to_owned());
    div()
        .id(SharedString::from(key.clone()))
        .relative()
        .flex_1()
        .min_w_0()
        .h(px(height))
        .role(gpui::Role::Slider)
        .aria_label("Position")
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px((height - bar) / 2.))
                .h(px(bar))
                .rounded(px(bar / 2.))
                .overflow_hidden()
                .bg(color(tokens.track))
                .child(filled(drag.unwrap_or(progress), tokens.fill))
                .children(hover.map(|h| filled(h, tokens.hover_fill))),
        )
        .child(kit::keep_frame(key))
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            cx.stop_propagation();
            let p = at(&press, f32::from(event.position.x));
            POINTER.with_borrow_mut(|s| s.drag = Some((press.clone(), p)));
            window.refresh();
        })
        .on_mouse_move(move |event, window, _| {
            let p = at(&moved, f32::from(event.position.x));
            let segment = Some((moved.clone(), hover_segment(p, SEEK_HOVER_SEGMENTS)));
            let changed = POINTER.with_borrow_mut(|s| {
                let changed = s.hover != segment;
                s.hover = segment;
                changed
            });
            if changed {
                window.refresh();
            }
        })
        .on_hover(move |inside, window, _| {
            if !inside {
                POINTER.with_borrow_mut(|s| {
                    s.hover.take_if(|h| h.0 == left);
                });
                window.refresh();
            }
        })
        .when(drag.is_some(), |d| {
            d.child(follow_drag(held_key, seek_shell, seek_tab))
        })
        .into_any_element()
}

/// While a drag holds the bar, the pointer moves it anywhere in the window, and letting go seeks.
fn follow_drag(key: String, shell: Entity<Shell>, tab_id: String) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, _, window: &mut Window, _: &mut App| {
            let moving = key.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, _, window, _| {
                let p = at(&moving, f32::from(event.position.x));
                POINTER.with_borrow_mut(|s| {
                    if let Some(drag) = s.drag.as_mut().filter(|d| d.0 == moving) {
                        drag.1 = p;
                    }
                });
                window.refresh();
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                if !phase.bubble() {
                    return;
                }
                let dragged = POINTER.with_borrow_mut(|s| s.drag.take_if(|d| d.0 == key));
                if dragged.is_some() {
                    let p = at(&key, f32::from(event.position.x));
                    shell.update(cx, |shell, cx| {
                        super::seek(shell, &tab_id, p);
                        shell.changed(cx);
                    });
                }
            });
        },
    )
    .absolute()
    .size_0()
}

/// A live stream's place: Live at its end, else how far behind, which jumps back to live.
pub fn live_label(
    shell: &Entity<Shell>,
    tab_id: &str,
    session: &Session,
    now: f64,
    size: f32,
    tokens: &MediaTokens,
) -> AnyElement {
    let behind = session.live_behind_at(now);
    let text = div()
        .flex()
        .flex_1()
        .items_center()
        .text_size(px(size))
        .font_weight(FontWeight::SEMIBOLD)
        .font_features(tabular())
        .text_color(color(tokens.secondary));
    if behind == 0. {
        return text
            .child(
                div()
                    .size(px(6.))
                    .mr(px(5.))
                    .rounded(px(3.))
                    .bg(color("#FF3B30")),
            )
            .child("Live")
            .into_any_element();
    }
    let (shell, tab, label) = (shell.clone(), tab_id.to_owned(), color(tokens.label));
    text.child(
        div()
            .id(SharedString::from(format!("live:{tab_id}")))
            .hover(move |d| d.text_color(label))
            .role(gpui::Role::Button)
            .tooltip(bay_widgets::tooltip("Jump to Live"))
            .child(format_behind(behind))
            .on_click(move |_, _, cx| {
                shell.update(cx, |shell, cx| {
                    super::seek_to_live(shell, &tab);
                    shell.changed(cx);
                });
            }),
    )
    .into_any_element()
}

/// The mini player's time: how far, the bar, and what's left.
pub fn time_bar(
    shell: &Entity<Shell>,
    tab_id: &str,
    session: &Session,
    now: f64,
    tokens: &MediaTokens,
) -> AnyElement {
    if session.now.live {
        return live_label(shell, tab_id, session, now, 10., tokens);
    }
    let key = format!("seek-mini:{tab_id}");
    let position = shown_position(&key, session, now);
    let label = |text: String| {
        div()
            .flex_none()
            .text_size(px(10.))
            .font_features(tabular())
            .text_color(color(tokens.secondary))
            .child(text)
    };
    let duration = session.now.duration.filter(|d| *d > 0.);
    div()
        .flex()
        .flex_1()
        .items_center()
        .gap(px(6.))
        .child(label(format_time(position)))
        .when_some(duration, |d, duration| {
            d.child(seek_bar(
                shell,
                key,
                tab_id,
                position / duration,
                (18., 6.),
                tokens,
            ))
            .child(label(format!("-{}", format_time(duration - position))))
        })
        .into_any_element()
}
