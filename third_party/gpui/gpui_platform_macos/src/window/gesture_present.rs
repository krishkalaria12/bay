//! During trackpad scroll gestures, and after a key, a mouse button, a wheel
//! tick or a pointer move, prepare at most one Metal drawable off the main
//! thread. Draw the latest input when it arrives, then submit it to the GPU
//! without waiting for the command buffer. BAY_GPUI_GESTURE_PRESENT=0 keeps
//! every event on the display link, and =scroll all but the scroll gestures.

use super::{
    FrameSource, MacWindowState, display_id_for_screen, frame_drawable, get_window_state,
    native_views,
};
use crate::{
    GesturePhase, GestureTransition, InputKind, MetalFrames, display_link::host_time_seconds,
};
use gpui::{FrameRequestSource, PlatformFrameSignal, RequestFrameOptions};
use objc2::{
    Message, msg_send,
    rc::{Retained, autoreleasepool},
    runtime::AnyObject,
};
use objc2_quartz_core::CAMetalLayer;
use objc2_app_kit::{NSEventPhase, NSEventType};
use parking_lot::Mutex;
use std::{ffi::c_void, rc::Rc};

/// What an event does to the frame source, given the kind `logged_kind` found for it.
fn gesture_phase(native_event: *mut AnyObject, logged: Option<InputKind>) -> Option<GesturePhase> {
    let event_type: NSEventType = unsafe { msg_send![native_event, type] };
    if event_type != NSEventType::ScrollWheel {
        return logged.map(|_| GesturePhase::Input);
    }
    let momentum: NSEventPhase = unsafe { msg_send![native_event, momentumPhase] };
    let phase: NSEventPhase = unsafe { msg_send![native_event, phase] };
    Some(
        match GesturePhase::from_bits(phase.0 as u64, momentum.0 as u64) {
            GesturePhase::Unphased => GesturePhase::Input,
            phase => phase,
        },
    )
}

/// An event around its dispatch.
pub(super) struct Dispatch {
    phase: Option<GesturePhase>,
    /// What the latency log calls it, when it happened and when it arrived.
    logged: Option<(InputKind, f64, f64)>,
}

impl Dispatch {
    pub(super) fn begin(state: &MacWindowState, native_event: *mut AnyObject) -> Self {
        let kind = logged_kind(native_event);
        let phase = gesture_phase(native_event, kind);
        let logged = kind.map(|kind| {
            let timestamp: f64 = unsafe { msg_send![native_event, timestamp] };
            (kind, timestamp, host_time_seconds())
        });
        if phase.is_some()
            && let Some(metal_frames) = metal_frames(state)
        {
            metal_frames.begin_gesture_dispatch();
        }
        Self { phase, logged }
    }

    /// Draws what the event changed, unless the display link will.
    pub(super) fn finish(self, window_state: &Rc<Mutex<MacWindowState>>) {
        if let Some((kind, timestamp, received)) = self.logged
            && let Some(metal_frames) = metal_frames(&window_state.lock())
        {
            metal_frames.record_logged_input(kind, timestamp, received);
        }
        if let Some(phase) = self.phase {
            after_dispatch(window_state, phase);
        }
    }
}

/// The kind of an event that `record_latency_input` leaves out.
fn logged_kind(native_event: *mut AnyObject) -> Option<InputKind> {
    let event_type: NSEventType = unsafe { msg_send![native_event, type] };
    match event_type {
        NSEventType::KeyDown => Some(InputKind::Key),
        NSEventType::LeftMouseDown
        | NSEventType::LeftMouseUp
        | NSEventType::RightMouseDown
        | NSEventType::RightMouseUp
        | NSEventType::OtherMouseDown
        | NSEventType::OtherMouseUp => Some(InputKind::Click),
        NSEventType::MouseMoved
        | NSEventType::LeftMouseDragged
        | NSEventType::RightMouseDragged
        | NSEventType::OtherMouseDragged => Some(InputKind::Hover),
        _ => None,
    }
}

fn metal_frames(state: &MacWindowState) -> Option<Rc<MetalFrames>> {
    match &state.frame_source {
        FrameSource::Metal(metal_frames) => Some(metal_frames.clone()),
        FrameSource::DisplayLink(_) => None,
    }
}

fn after_dispatch(window_state: &Rc<Mutex<MacWindowState>>, phase: GesturePhase) {
    let Some(metal_frames) = metal_frames(&window_state.lock()) else {
        return;
    };
    if metal_frames.gesture_after_event(phase) == GestureTransition::Enter {
        let mut lock = window_state.lock();
        let refresh_interval = refresh_interval(&lock);
        metal_frames.enter_gesture_mode(&mut lock.renderer, refresh_interval);
    }
    if phase == GesturePhase::Moving && metal_frames.is_in_gesture_mode() {
        let lock = window_state.lock();
        let windowed = !lock.is_fullscreen() && lock.simple_fullscreen_state.is_none();
        if windowed && let Some(layer) = lock.renderer.layer() {
            metal_frames.skip_display_sync(layer);
        }
    }
    if phase == GesturePhase::Input && metal_frames.is_in_gesture_mode() {
        let lock = window_state.lock();
        let screen: *mut AnyObject = unsafe { msg_send![lock.native_window, screen] };
        if let Some(display_id) = display_id_for_screen(screen) {
            let view = lock.native_view.as_ptr() as *mut c_void;
            metal_frames.start_refresh_clock(display_id, view, refreshed);
        }
    }
    present_if_due(window_state, &metal_frames);
}

/// The display refreshed: draws the next frame of what an input animates.
extern "C" fn refreshed(view: *mut c_void) {
    let window_state = unsafe { get_window_state(&*(view as *mut AnyObject)) };
    let Some(metal_frames) = metal_frames(&window_state.lock()) else {
        return;
    };
    metal_frames.refreshed();
    present_if_due(&window_state, &metal_frames);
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
    leave_if_over(window_state, metal_frames);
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
    if !leave_if_over(window_state, &metal_frames) {
        present_if_due(window_state, &metal_frames);
    }
}

/// Goes back to the display link once the input or gesture needs no more.
fn leave_if_over(window_state: &Rc<Mutex<MacWindowState>>, metal_frames: &MetalFrames) -> bool {
    let over = metal_frames.gesture_tick() == GestureTransition::Exit;
    if over {
        let mut lock = window_state.lock();
        metal_frames.exit_gesture_mode(&mut lock.renderer);
        lock.start_display_link(window_state);
    }
    over
}
