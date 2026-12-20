//! During horizontal trackpad gestures, prepare at most one Metal drawable
//! off the main thread. Draw the latest input when it arrives, then submit
//! it to the GPU without waiting for the command buffer. Other gestures
//! stay on the display link, as do all events with ARDIA_GPUI_GESTURE_PRESENT=0.

use super::{FrameSource, MacWindowState, frame_drawable, native_views};
use crate::{GesturePhase, GestureTransition, MetalFrames};
use gpui::{FrameRequestSource, PlatformFrameSignal, RequestFrameOptions};
use objc2::{
    Message, msg_send,
    rc::{Retained, autoreleasepool},
    runtime::AnyObject,
};
use objc2_quartz_core::CAMetalLayer;
use objc2_app_kit::{NSEventPhase, NSEventType};
use parking_lot::Mutex;
use std::rc::Rc;

pub(super) fn gesture_phase(native_event: *mut AnyObject) -> Option<GesturePhase> {
    let event_type: NSEventType = unsafe { msg_send![native_event, type] };
    let momentum = match event_type {
        NSEventType::ScrollWheel => {
            let momentum: NSEventPhase = unsafe { msg_send![native_event, momentumPhase] };
            momentum
        }
        _ => return None,
    };
    let phase: NSEventPhase = unsafe { msg_send![native_event, phase] };
    let phase = GesturePhase::from_bits(phase.0 as u64, momentum.0 as u64);
    if phase == GesturePhase::Moving {
        let dx: f64 = unsafe { msg_send![native_event, scrollingDeltaX] };
        let dy: f64 = unsafe { msg_send![native_event, scrollingDeltaY] };
        if dx.abs() <= dy.abs() {
            return None;
        }
    }
    Some(phase)
}

fn metal_frames(state: &MacWindowState) -> Option<Rc<MetalFrames>> {
    match &state.frame_source {
        FrameSource::Metal(metal_frames) => Some(metal_frames.clone()),
        FrameSource::DisplayLink(_) => None,
    }
}

pub(super) fn before_dispatch(state: &MacWindowState) {
    if let Some(metal_frames) = metal_frames(state) {
        metal_frames.begin_gesture_dispatch();
    }
}

pub(super) fn after_dispatch(window_state: &Rc<Mutex<MacWindowState>>, phase: GesturePhase) {
    let Some(metal_frames) = metal_frames(&window_state.lock()) else {
        return;
    };
    if metal_frames.gesture_after_event(phase) == GestureTransition::Enter {
        let mut lock = window_state.lock();
        let refresh_interval = refresh_interval(&lock);
        metal_frames.enter_gesture_mode(&mut lock.renderer, refresh_interval);
    }
    present_if_due(window_state, &metal_frames);
}

fn present_if_due(window_state: &Rc<Mutex<MacWindowState>>, metal_frames: &Rc<MetalFrames>) {
    if !metal_frames.is_in_gesture_mode() {
        return;
    }
    if metal_frames.request_gesture_frame() {
        request_drawable(window_state, metal_frames);
    }
    schedule_tick(window_state, metal_frames);
}

fn refresh_interval(state: &MacWindowState) -> f64 {
    let screen: *mut AnyObject = unsafe { msg_send![state.native_window, screen] };
    if screen.is_null() {
        return 0.0;
    }
    unsafe { msg_send![screen, minimumRefreshInterval] }
}

// Only the Metal pool operation runs off-thread. The view and all layer
// properties stay on the main thread, as do GPUI drawing and presentation.
struct GestureLayer(Retained<CAMetalLayer>);
struct GestureDrawable(frame_drawable::Drawable);

// SAFETY: nextDrawable is a thread-safe pool operation on a retained Metal
// layer. No AppKit objects or window state cross threads.
unsafe impl Send for GestureLayer {}
// SAFETY: The retained Metal drawable is transferred once, exclusively, from
// its acquiring worker to the renderer on the main thread.
unsafe impl Send for GestureDrawable {}

impl GestureLayer {
    fn acquire(self) -> Option<GestureDrawable> {
        autoreleasepool(|_| self.0.nextDrawable().map(GestureDrawable))
    }
}

fn request_drawable(window_state: &Rc<Mutex<MacWindowState>>, frames: &Rc<MetalFrames>) {
    let lock = window_state.lock();
    let Some(layer) = lock
        .renderer
        .layer()
        .map(|layer| GestureLayer(layer.retain()))
    else {
        frames.finish_gesture_request();
        return;
    };
    let task = lock
        .background_executor
        .spawn(async move { layer.acquire() });
    let window = Rc::downgrade(window_state);
    let frames = frames.clone();
    lock.foreground_executor
        .spawn(async move {
            let drawable = task.await;
            if !frames.finish_gesture_request() {
                return;
            }
            let Some(window) = window.upgrade() else {
                return;
            };
            if let Some(drawable) = drawable {
                draw(&window, &frames, drawable.0);
            } else {
                let mut lock = window.lock();
                lock.start_display_link(&window);
            }
        })
        .detach();
}

fn draw(
    window_state: &Rc<Mutex<MacWindowState>>,
    metal_frames: &MetalFrames,
    drawable: frame_drawable::Drawable,
) {
    let signal_at = PlatformFrameSignal::capture(gpui_scheduler::Instant::now);
    let mut lock = window_state.lock();
    let Some(mut callback) = lock.request_frame_callback.take() else {
        return;
    };
    if metal_frames.is_attached() {
        lock.request_frame_callback = Some(callback);
        return;
    }
    metal_frames.begin_gesture_frame(&drawable);
    lock.renderer.set_frame_drawable(Some(drawable));
    drop(lock);
    frame_drawable::in_transaction(|| {
        callback(RequestFrameOptions {
            signal_at,
            signal_source: FrameRequestSource::NativeCallback,
            ..Default::default()
        })
    });
    let mut lock = window_state.lock();
    lock.request_frame_callback = Some(callback);
    let used_drawable = if metal_frames.is_attached() {
        true
    } else {
        lock.renderer.set_frame_drawable(None).is_none()
    };
    drop(lock);
    metal_frames.end_gesture_frame(used_drawable);
    native_views::check_pointer_after_frame(window_state);
}

fn schedule_tick(window_state: &Rc<Mutex<MacWindowState>>, metal_frames: &MetalFrames) {
    let Some(delay) = metal_frames.schedule_gesture_tick() else {
        return;
    };
    let lock = window_state.lock();
    let foreground_executor = lock.foreground_executor.clone();
    let background_executor = lock.background_executor.clone();
    drop(lock);
    let window_state = Rc::downgrade(window_state);
    foreground_executor
        .spawn(async move {
            background_executor.timer(delay).await;
            if let Some(window_state) = window_state.upgrade() {
                tick(&window_state);
            }
        })
        .detach();
}

fn tick(window_state: &Rc<Mutex<MacWindowState>>) {
    let Some(metal_frames) = metal_frames(&window_state.lock()) else {
        return;
    };
    metal_frames.gesture_tick_fired();
    if metal_frames.gesture_tick() == GestureTransition::Exit {
        let mut lock = window_state.lock();
        metal_frames.exit_gesture_mode(&mut lock.renderer);
        lock.start_display_link(window_state);
        return;
    }
    present_if_due(window_state, &metal_frames);
}
