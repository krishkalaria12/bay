//! New Tab's interrupted springs and timings, sampled on the window's animation frames.

use std::collections::HashMap;

use bay_runtime::motion::{Animated, Spring, Tween};
use gpui::{App, Global, IntoElement, Styled};

thread_local! {
    static FRAMES: std::cell::RefCell<HashMap<String, [f32; 4]>> = std::cell::RefCell::default();
}

pub fn probe(window: &str, id: &str) -> impl IntoElement {
    let key = format!("{window}|{id}");
    gpui::canvas(
        move |bounds, _, _| {
            FRAMES.with_borrow_mut(|frames| {
                frames.insert(
                    key,
                    [
                        f32::from(bounds.origin.x),
                        f32::from(bounds.origin.y),
                        f32::from(bounds.size.width),
                        f32::from(bounds.size.height),
                    ],
                )
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

pub const QUAD_OUT: [f64; 4] = [1. / 3., 2. / 3., 2. / 3., 1.];
pub const QUAD_IN: [f64; 4] = [1. / 3., 0., 2. / 3., 1. / 3.];
pub const CUBIC_IN: [f64; 4] = [1. / 3., 0., 2. / 3., 0.];

#[derive(Default)]
struct Motion {
    timings: HashMap<(String, String), Tween>,
    springs: HashMap<(String, String), Animated>,
    ticking: bool,
    reduced: Option<bool>,
}
impl Global for Motion {}

pub fn reduced(cx: &App) -> bool {
    cx.try_global::<Motion>()
        .and_then(|s| s.reduced)
        .unwrap_or_else(|| cx.reduce_motion())
}

pub fn set_reduced(reduced: Option<bool>, cx: &mut App) {
    if std::env::var_os("BAY_BACKGROUND").is_some() {
        cx.default_global::<Motion>().reduced = reduced;
        cx.refresh_windows();
    }
}

pub fn describe(window: &str, cx: &App) -> serde_json::Value {
    let now = bay_widgets::clock::now();
    let Some(state) = cx.try_global::<Motion>() else {
        return serde_json::Value::Null;
    };
    let timings: serde_json::Map<String, serde_json::Value> = state.timings.iter().filter(|((w, _), _)| w == window).map(|((_, id), t)| (id.clone(), serde_json::json!({"value":t.value(now),"target":t.to,"duration":t.duration,"done":t.done(now)}))).collect();
    let springs: serde_json::Map<String, serde_json::Value> = state.springs.iter().filter(|((w, _), _)| w == window).map(|((_, id), t)| (id.clone(), serde_json::json!({"value":t.value(now),"target":t.target(),"moving":t.moving(now)}))).collect();
    let frames: serde_json::Map<String, serde_json::Value> = FRAMES.with_borrow(|frames| {
        frames
            .iter()
            .filter_map(|(key, frame)| {
                key.strip_prefix(&format!("{window}|"))
                    .map(|id| (id.to_owned(), serde_json::json!(frame)))
            })
            .collect()
    });
    serde_json::json!({"reduced":reduced(cx),"timings":timings,"springs":springs,"frames":frames})
}

fn tick(cx: &mut App) {
    if cx.default_global::<Motion>().ticking {
        return;
    }
    cx.default_global::<Motion>().ticking = true;
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(16))
                .await;
            let moving = cx.update(|cx| {
                let now = bay_widgets::clock::now();
                let state = cx.default_global::<Motion>();
                let moving = state.timings.values().any(|run| !run.done(now))
                    || state.springs.values().any(|run| run.moving(now));
                state.ticking = moving;
                cx.refresh_windows();
                moving
            });
            if !moving {
                break;
            }
        }
    })
    .detach();
}

pub fn reset(window: &str, prefix: &str, cx: &mut App) {
    let state = cx.default_global::<Motion>();
    state
        .timings
        .retain(|(w, id), _| w != window || !id.starts_with(prefix));
    state
        .springs
        .retain(|(w, id), _| w != window || !id.starts_with(prefix));
}

pub fn timing(
    window: &str,
    id: &str,
    initial: f64,
    target: f64,
    timing: (f64, f64, [f64; 4]),
    cx: &mut App,
) -> f32 {
    let (duration, delay, curve) = timing;
    let now = bay_widgets::clock::now();
    let reduced = reduced(cx);
    let run = cx
        .default_global::<Motion>()
        .timings
        .entry((window.to_owned(), id.to_owned()))
        .or_insert_with(|| {
            let mut run = Tween::still(initial);
            run.to(target, duration, curve, now, delay);
            run
        });
    if reduced {
        *run = Tween::still(target);
    } else if run.to != target {
        run.to(target, duration, curve, now, 0.);
    }
    let (value, moving) = (run.value(now) as f32, !run.done(now));
    if moving {
        tick(cx);
    }
    value
}

pub fn spring(
    window: &str,
    id: &str,
    initial: f64,
    target: f64,
    spring: Spring,
    cx: &mut App,
) -> f32 {
    let now = bay_widgets::clock::now();
    let reduced = reduced(cx);
    let run = cx
        .default_global::<Motion>()
        .springs
        .entry((window.to_owned(), id.to_owned()))
        .or_insert_with(|| Animated::at_rest(initial));
    if reduced {
        run.set(target);
    } else {
        run.spring_to(target, spring, now);
    }
    let (value, moving) = (run.value(now) as f32, run.moving(now));
    if moving {
        tick(cx);
    }
    value
}

pub fn moving(window: &str, cx: &App) -> bool {
    let Some(state) = cx.try_global::<Motion>() else {
        return false;
    };
    let now = bay_widgets::clock::now();
    state
        .timings
        .iter()
        .any(|((w, _), run)| w == window && !run.done(now))
        || state
            .springs
            .iter()
            .any(|((w, _), run)| w == window && run.moving(now))
}
