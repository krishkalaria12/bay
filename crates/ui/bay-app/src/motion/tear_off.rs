//! A torn-off tab grows as a picture over its new, fully laid out window (Windows.swift DragPreview).

use crate::app::Shell;
use base64::Engine as _;
use gpui::{App, Entity, Window};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::io::Cursor;
use std::time::Duration;

struct Prepared {
    image: image::RgbaImage,
    scale: f64,
    generation: u64,
    pages: usize,
}
thread_local! {
    static PICTURE: RefCell<Option<Prepared>> = const { RefCell::new(None) };
    static GENERATION: Cell<u64> = const { Cell::new(0) };
    static LOG: RefCell<Vec<Value>> = const { RefCell::new(Vec::new()) };
}
#[cfg(feature = "harness")]
thread_local! {
    static WINDOWS: RefCell<Vec<Value>> = const { RefCell::new(Vec::new()) };
}

fn scene(window: &Window) -> Option<Prepared> {
    let image = window.render_to_image(0.5).ok()?;
    let width = f64::from(f32::from(window.viewport_size().width));
    let generation = GENERATION.get().wrapping_add(1);
    GENERATION.set(generation);
    Some(Prepared {
        scale: f64::from(image.width()) / width.max(1.),
        image,
        generation,
        pages: 0,
    })
}

/// GPU chrome and the engine's own page pixels, all from this app. No screen capture or permission is involved.
pub fn prepare_drag(shell: &Shell, window_id: &str, window: &Window) {
    PICTURE.take();
    let Some(picture) = scene(window) else { return };
    let generation = picture.generation;
    PICTURE.set(Some(picture));
    for tab in shell.shown_tabs(window_id) {
        if let Some(live) = shell.live(&tab) {
            live.page().capture_picture(0.5, move |answer| {
                let Some(value) = answer.and_then(|text| serde_json::from_str::<Value>(&text).ok())
                else {
                    return;
                };
                let Some(bytes) = value["data"]
                    .as_str()
                    .and_then(|s| base64::engine::general_purpose::STANDARD.decode(s).ok())
                else {
                    return;
                };
                let Ok(page) = image::load_from_memory(&bytes) else {
                    return;
                };
                let Some(rect) = value["frame"].as_array().filter(|r| r.len() == 4) else {
                    return;
                };
                let rect: Vec<f64> = rect.iter().filter_map(Value::as_f64).collect();
                if rect.len() != 4
                    || rect.iter().any(|v| !v.is_finite())
                    || rect[2] <= 0.
                    || rect[3] <= 0.
                {
                    return;
                }
                PICTURE.with_borrow_mut(|picture| {
                    let Some(picture) = picture.as_mut().filter(|p| p.generation == generation)
                    else {
                        return;
                    };
                    let w = (rect[2] * picture.scale)
                        .round()
                        .clamp(1., f64::from(picture.image.width()) * 2.)
                        as u32;
                    let h = (rect[3] * picture.scale)
                        .round()
                        .clamp(1., f64::from(picture.image.height()) * 2.)
                        as u32;
                    let page =
                        image::imageops::resize(&page, w, h, image::imageops::FilterType::Triangle);
                    picture.pages += 1;
                    image::imageops::overlay(
                        &mut picture.image,
                        &page,
                        (rect[0] * picture.scale).round() as i64,
                        (rect[1] * picture.scale).round() as i64,
                    );
                });
            });
        }
    }
}

/// A cancelled or internal drop releases the temporary picture soon; an external drop consumes it first.
pub fn end_drag(cx: &mut App) {
    let generation = GENERATION.get();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_secs(1)).await;
        cx.update(|_| {
            PICTURE.with_borrow_mut(|p| {
                if p.as_ref().is_some_and(|p| p.generation == generation) {
                    *p = None;
                }
            })
        });
    })
    .detach();
}

/// The real window keeps its full size; only a nonactivating picture panel grows and fades away.
pub fn grow_window(shell: &Entity<Shell>, id: &str, point: (f64, f64), cx: &mut App) -> bool {
    let picture = PICTURE.take().or_else(|| {
        let (handle, _) = shell.read(cx).window_view(id, cx)?;
        handle
            .update(cx, |_, window, _| scene(window))
            .ok()
            .flatten()
    });
    let Some(picture) = picture else { return false };
    let pages = picture.pages;
    let mut png = Cursor::new(Vec::new());
    if image::DynamicImage::ImageRgba8(picture.image)
        .write_to(&mut png, image::ImageFormat::Png)
        .is_err()
    {
        return false;
    }
    let Some(chrome) = shell.read(cx).chrome(id) else {
        return false;
    };
    let (w, h) = bay_runtime::motion::DRAG_CARD;
    let from = [point.0 - w / 2., point.1 - h / 2., w, h];
    let target = chrome.frame();
    let started = chrome.grow_picture(from, png.get_ref());
    LOG.with_borrow_mut(|log| {
        log.push(json!({"id":id,"from":from,"target":target,"picture":started,"pages":pages}));
        let over = log.len().saturating_sub(20);
        log.drain(..over);
    });
    started
}

/// Background harness coverage of the same preparation, store move and grow path as a drag-out.
#[cfg(feature = "harness")]
pub fn dev(command: &Value, shell: &Entity<Shell>, cx: &mut App) -> Value {
    if command["do"] == "pager" {
        let id = command["window"].as_str().unwrap_or("w1");
        if let Some((_, view)) = shell.read(cx).window_view(id, cx)
            && let Some(steps) = command["steps"].as_array()
        {
            for step in steps {
                let phase = match step["phase"].as_str() {
                    Some("began") => gpui::ScrollPhase::Began,
                    Some("changed") => gpui::ScrollPhase::Changed,
                    Some("ended") => gpui::ScrollPhase::Ended,
                    _ => gpui::ScrollPhase::Cancelled,
                };
                let event = gpui::ScrollEvent {
                    delta: gpui::ScrollDelta::Pixels(gpui::point(
                        gpui::px(step["dx"].as_f64().unwrap_or(0.) as f32),
                        gpui::px(0.),
                    )),
                    gesture_phase: phase,
                    ..Default::default()
                };
                let _ = view.update(cx, |view, cx| {
                    view.continue_swipe(&event, cx);
                    view.swipe(&event, cx);
                });
            }
        }
    }
    if command["do"] == "tearOff" || command["do"] == "prepare" {
        let tab = command["tab"].as_str().unwrap_or_default().to_owned();
        let window = shell
            .read(cx)
            .store
            .tabs
            .get(&tab)
            .map(|t| t.window_id.clone());
        if let Some(window) = window {
            if (command["do"] == "prepare" || PICTURE.with_borrow(Option::is_none))
                && let Some((handle, _)) = shell.read(cx).window_view(&window, cx)
            {
                let _ = handle.update(cx, |_, view, cx| {
                    prepare_drag(shell.read(cx), &window, view)
                });
            }
            if command["do"] == "prepare" {
                return json!({"prepared":true});
            }
            shell.update(cx, |s, cx| {
                let frame = s.store.windows.get(&window).and_then(|w| w.frame);
                if let Some(to) =
                    crate::platform::drop_tabs_outside(&mut s.store, &[tab], &window, -100., 100.)
                {
                    let point =
                        frame.map_or((100., 100.), |[x, y, _, h]| (x.0 - 100., y.0 + h.0 - 100.));
                    s.grow_from.insert(to, point);
                }
                s.changed(cx);
            });
        }
    }
    let windows: Vec<_> = shell
        .read(cx)
        .store
        .windows
        .keys()
        .filter_map(|id| {
            shell
                .read(cx)
                .window_view(id, cx)
                .map(|(handle, view)| (id.clone(), handle, view))
        })
        .collect();
    let windows: Vec<_> = windows.into_iter().filter_map(|(id,handle,view)| {
        handle.update(cx,|_,window,cx| {
            let view=view.upgrade()?;
            let view=view.read(cx);
            Some(json!({"id":id,"selected":view.motion.pager.selected,"position":view.motion.pager.position,
                "width":view.motion.page_width,"tint":view.theme(window,cx).window_tint}))
        }).ok().flatten()
    }).collect();
    WINDOWS.set(windows);
    describe()
}

/// The last deferred sample, readable while the harness holds the shell's update lease.
#[cfg(feature = "harness")]
pub fn describe() -> Value {
    LOG.with_borrow(|log| WINDOWS.with_borrow(|windows| json!({"grows":*log,"windows":*windows})))
}
