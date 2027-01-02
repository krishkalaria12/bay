//! Frame pacing for macOS windows.
//!
//! On macOS 14 and later a window is paced by a `CAMetalDisplayLink` on its
//! layer ([`MetalFrameSource`]). Earlier systems use
//! the shared `CVDisplayLink` registry described below ([`WindowFrameSource`]).
//!
//! CVDisplayLink has no safe teardown: `CVDisplayLinkStop` merely flags the
//! link's io thread to exit "soon" and returns immediately, and there is no
//! way to learn when (or whether) a final output callback has finished. Two
//! crash classes came from ignoring this:
//!
//! * releasing the link after `stop` let the still-running io thread read the
//!   freed link's internals (segfault in `CVHWTime::reset`, fixed by leaking
//!   the link in #32116);
//! * releasing the dispatch source that the output callback dereferenced via
//!   its context pointer let a straggler callback read freed memory (segfault
//!   in `dispatch_source_merge_data`, Sentry issue ZED-7XR).
//!
//! Instead of leaking one link and one source per teardown (and teardown
//! happens on every resize tick, activation, and occlusion change), we keep a
//! single immortal `CVDisplayLink` per display in a static registry and have
//! windows subscribe to it:
//!
//! * Links are created lazily and never released, so the release race cannot
//!   occur. The output callback's context is the display id (an integer, not
//!   a pointer), and the only memory the callback dereferences is the static
//!   registry, so a straggler callback after `stop` is a harmless no-op.
//! * Each window owns one dispatch source for the life of the window. On
//!   window close it is removed from the registry under the lock (making it
//!   unreachable from the callback), cancelled, and genuinely released.
//! * A display's link runs iff it has subscribers; windows never start or
//!   stop links directly, so interleaved starts/stops of windows sharing a
//!   display cannot conflict.
//!
//! One tradeoff of immortal entries: a link created for a given
//! `CGDirectDisplayID` is reused forever, including after the display is
//! unplugged and one reappears with the same id, or after mode/refresh-rate
//! changes. `CVDisplayLink` looks up display timing dynamically, so a cached
//! link keeps pacing correctly; if that ever proves untrue the fix is to
//! also refresh entries from a display-reconfiguration callback, not to
//! release links (which would reintroduce the teardown race).
//!
//! Lock ordering: the output callback runs on the link's io thread and takes
//! the registry lock, possibly while holding CVDisplayLink-internal locks. To
//! avoid a lock cycle through those (undocumented) internals, we never call a
//! CoreVideo function while holding the registry lock. Registry mutations and
//! link start/stop happen on the main thread only, which keeps the `running`
//! flag and the link's actual state consistent without holding the lock
//! across the calls.
//!
//! `std::sync::Mutex` rather than `parking_lot` is deliberate: on macOS it is
//! currently backed by `os_unfair_lock`, whose priority donation resolves
//! inversions between the high-priority io thread and the main thread. (That
//! is a std implementation detail, not a guarantee; if it changes, the cost
//! is added latency under contention, not incorrectness.)

mod gesture_mode;
mod input_latency;
mod metal_frame_source;
mod vsync_clock;

pub use gesture_mode::{GesturePhase, GesturePresenter, GestureTransition};
pub use input_latency::{FrameTimes, InputKind, InputLatencyLog, LatencySink, PendingInput};
pub use metal_frame_source::MetalFrameSource;

use crate::main_thread_marker;
use anyhow::Result;
use block2::RcBlock;
use core_graphics::display::CGDirectDisplayID;
use dispatch2::{
    _dispatch_source_type_data_add, DispatchObject, DispatchQueue, DispatchRetained, DispatchSource,
};
use gpui::{FrameRequestSource, PlatformFrameSignal};
use gpui_util::ResultExt;
use objc2::{
    msg_send,
    runtime::{AnyObject, ProtocolObject},
};
use objc2_quartz_core::{CAMetalDisplayLinkUpdate, CAMetalDrawable, CAMetalLayer};
use gpui_scheduler::Instant;
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, btree_map},
    ffi::c_void,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

static REGISTRY: Mutex<Registry> = Mutex::new(Registry::new());

struct Registry {
    displays: BTreeMap<CGDirectDisplayID, DisplayEntry>,
    next_subscriber_id: u64,
}

impl Registry {
    const fn new() -> Self {
        Registry {
            displays: BTreeMap::new(),
            next_subscriber_id: 0,
        }
    }
}

struct DisplayEntry {
    link: sys::DisplayLink,
    running: bool,
    subscribers: Vec<DisplayLinkSubscriber>,
}

struct DisplayLinkSubscriber {
    id: SubscriberId,
    frame_requests: DispatchRetained<DispatchSource>,
    signal: Arc<PlatformFrameSignal>,
}

// SAFETY: Both fields wrapping raw pointers are refcounted handles to
// thread-safe objects that are valid on any thread: `sys::DisplayLink` to a
// CoreVideo object, and each subscriber's `DispatchRetained<DispatchSource>`
// to a GCD object (which the display's io thread really does use, calling
// `merge_data` from the output callback). All mutation of the entry itself
// is serialized by the registry lock.
unsafe impl Send for DisplayEntry {}

#[derive(Copy, Clone, PartialEq, Eq)]
struct SubscriberId(u64);

fn lock_registry() -> MutexGuard<'static, Registry> {
    // Proceeding past poison is safe here (the map's invariants hold after
    // any partial mutation), and panicking instead would abort the process
    // when this is reached from the extern "C" output callback.
    REGISTRY.lock().unwrap_or_else(PoisonError::into_inner)
}

fn debug_assert_main_thread() {
    debug_assert!(
        main_thread_marker().is_some(),
        "display link registry mutations must happen on the main thread; \
         the registry's lock ordering and state consistency depend on it"
    );
}

unsafe extern "C" fn display_link_output_callback(
    _display_link_out: *mut sys::CVDisplayLink,
    current_time: *const sys::CVTimeStamp,
    _output_time: *const sys::CVTimeStamp,
    _flags_in: i64,
    _flags_out: *mut i64,
    display_id: *mut c_void,
) -> i32 {
    let signal_at = PlatformFrameSignal::capture(|| {
        // Instant cannot be constructed from Mach ticks, so sample both clock domains.
        let current_host_time = objc2_core_video::CVGetCurrentHostTime();
        let received_at = Instant::now();
        let host_clock_frequency = objc2_core_video::CVGetHostClockFrequency();
        // SAFETY: CoreVideo owns this timestamp for the lifetime of the callback.
        let current_time = unsafe { current_time.as_ref() };
        frame_request_instant(
            current_time,
            current_host_time,
            host_clock_frequency,
            received_at,
        )
    });
    let display_id = display_id as usize as CGDirectDisplayID;
    let registry = lock_registry();
    if let Some(entry) = registry.displays.get(&display_id) {
        for subscriber in &entry.subscribers {
            if let Some(signal_at) = signal_at {
                subscriber
                    .signal
                    .record(signal_at, FrameRequestSource::NativeCallback);
            }
            subscriber.frame_requests.merge_data(1);
        }
    }
    0
}

/// Maps a CoreVideo host timestamp using a paired clock sample.
///
/// Invalid timestamps or clock conversions fall back to callback receipt time.
fn frame_request_instant(
    timestamp: Option<&sys::CVTimeStamp>,
    current_host_time: u64,
    host_clock_frequency: f64,
    received_at: Instant,
) -> Instant {
    let Some(timestamp) = timestamp.filter(|timestamp| {
        timestamp.version == 0 && timestamp.flags & sys::kCVTimeStampHostTimeValid != 0
    }) else {
        return received_at;
    };
    if !host_clock_frequency.is_finite() || host_clock_frequency <= 0.0 {
        return received_at;
    }
    current_host_time
        .checked_sub(timestamp.host_time)
        .and_then(|elapsed_ticks| {
            Duration::try_from_secs_f64(elapsed_ticks as f64 / host_clock_frequency).ok()
        })
        .and_then(|elapsed| received_at.checked_sub(elapsed))
        .unwrap_or(received_at)
}

fn subscribe(
    display_id: CGDirectDisplayID,
    frame_requests: DispatchRetained<DispatchSource>,
    signal: Arc<PlatformFrameSignal>,
) -> Result<SubscriberId> {
    debug_assert_main_thread();

    let needs_link = !lock_registry().displays.contains_key(&display_id);
    let new_link = if needs_link {
        // Created outside the registry lock; see the lock ordering note above.
        Some(unsafe {
            sys::DisplayLink::new(
                display_id,
                display_link_output_callback,
                display_id as usize as *mut c_void,
            )?
        })
    } else {
        None
    };

    let (subscriber_id, link_to_start) = {
        let mut registry = lock_registry();
        let registry = &mut *registry;
        let subscriber_id = SubscriberId(registry.next_subscriber_id);
        registry.next_subscriber_id += 1;
        let entry = match (registry.displays.entry(display_id), new_link) {
            // If an entry appeared since the check above, dropping `new_link`
            // is safe: a never-started link has no io thread, so releasing it
            // doesn't race.
            (btree_map::Entry::Occupied(entry), _) => entry.into_mut(),
            (btree_map::Entry::Vacant(vacant), Some(link)) => vacant.insert(DisplayEntry {
                link,
                running: false,
                subscribers: Vec::new(),
            }),
            (btree_map::Entry::Vacant(_), None) => {
                // Entries are never removed, so an entry observed above cannot
                // have disappeared while subscriptions stay on the main thread.
                anyhow::bail!("display link registry entry vanished for display {display_id}");
            }
        };
        entry.subscribers.push(DisplayLinkSubscriber {
            id: subscriber_id,
            frame_requests,
            signal,
        });
        let link_to_start = if entry.running {
            None
        } else {
            entry.running = true;
            // Clone the refcounted handle so the CVDisplayLinkStart call can
            // happen after the lock is released.
            Some(entry.link.clone())
        };
        (subscriber_id, link_to_start)
    };

    if let Some(mut link) = link_to_start {
        if let Err(error) = unsafe { link.start() } {
            let mut registry = lock_registry();
            if let Some(entry) = registry.displays.get_mut(&display_id) {
                entry.running = false;
                entry.subscribers.retain(|subscriber| {
                    if subscriber.id == subscriber_id {
                        subscriber.signal.take();
                        false
                    } else {
                        true
                    }
                });
            }
            return Err(error);
        }
    }

    Ok(subscriber_id)
}

fn unsubscribe(display_id: CGDirectDisplayID, subscriber_id: SubscriberId) {
    debug_assert_main_thread();

    let link_to_stop = {
        let mut registry = lock_registry();
        let Some(entry) = registry.displays.get_mut(&display_id) else {
            return;
        };
        entry
            .subscribers
            .retain(|subscriber| subscriber.id != subscriber_id);
        if entry.subscribers.is_empty() && entry.running {
            entry.running = false;
            Some(entry.link.clone())
        } else {
            None
        }
    };

    if let Some(mut link) = link_to_stop {
        // A final output callback can still fire after this returns; it finds
        // no subscribers for this display and does nothing.
        unsafe { link.stop().log_err() };
    }
}

/// A window's `CAMetalDisplayLink`, shared with GPUI's frame waker so that a
/// wake reaches the current link without taking the window's lock.
///
/// The link pauses after any update in which GPUI neither drew, presented,
/// nor asked for another frame, so an idle window acquires no drawables. GPUI
/// decides when frames are needed (including presenting after high-rate
/// input); this only stops the link between those decisions.
#[derive(Default)]
pub struct MetalFrames {
    source: RefCell<Option<MetalFrameSource>>,
    /// Whether GPUI asked for a frame since the current update began.
    woken: Cell<bool>,
    /// Whether GPUI asked for a frame since the current input was dispatched.
    input_woke: Cell<bool>,
    latency_log: RefCell<Option<InputLatencyLog>>,
    gesture: Option<GestureFrames>,
}

const GESTURE_PRESENT_ENV: &str = "BAY_GPUI_GESTURE_PRESENT";
const FALLBACK_REFRESH_INTERVAL: f64 = 1.0 / 60.0;
// Resume display-link rendering before a slow pool request can stall the gesture.
const DRAWABLE_REQUEST_TIMEOUT: f64 = 0.04;

/// Frame requests during trackpad scroll gestures. See [`GesturePresenter`].
#[derive(Default)]
struct GestureFrames {
    /// Leaves single inputs on the display link.
    scroll_only: bool,
    presenter: RefCell<GesturePresenter>,
    /// Whether GPUI asked for a frame since the last gesture draw.
    wanted: Cell<bool>,
    tick_scheduled: Cell<bool>,
    /// Kept until completion, even if a resize or timeout cancelled this gesture.
    acquiring: Cell<Option<f64>>,
    old_timeout: Cell<Option<bool>>,
    old_display_sync: Cell<Option<bool>>,
    old_drawable_count: Cell<Option<usize>>,
    refresh_interval: Cell<f64>,
    /// Reports the display's refreshes while a single input's frames follow them.
    refresh_clock: RefCell<Option<WindowFrameSource>>,
    frame_started: Cell<f64>,
    /// When the current frame committed, for its presented handler.
    frame_committed: RefCell<Arc<AtomicU64>>,
    /// Commit and presentation times reported by presented handlers.
    displayed: Arc<Mutex<Vec<(f64, f64)>>>,
}

impl GestureFrames {
    fn observe_displayed_frames(&self) {
        if self.old_display_sync.get().is_some() {
            return;
        }
        let displayed = std::mem::take(
            &mut *self
                .displayed
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        let mut presenter = self.presenter.borrow_mut();
        for (committed, presented) in displayed {
            presenter.observe_display(committed, presented);
        }
    }

    fn watch_display(&self, drawable: &ProtocolObject<dyn CAMetalDrawable>) {
        let committed = Arc::new(AtomicU64::new(0));
        self.frame_committed.replace(committed.clone());
        let displayed = self.displayed.clone();
        let handler = RcBlock::new(move |presented: *mut AnyObject| {
            let committed = f64::from_bits(committed.load(Ordering::Relaxed));
            if presented.is_null() || committed <= 0.0 {
                return;
            }
            let presented_time: f64 = unsafe { msg_send![presented, presentedTime] };
            if presented_time > 0.0 {
                displayed
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push((committed, presented_time));
            }
        });
        let _: () = unsafe { msg_send![drawable, addPresentedHandler: &*handler] };
    }
}

fn gesture_frames(value: Option<&str>) -> Option<GestureFrames> {
    let value = value.map(str::trim);
    (value != Some("0")).then(|| GestureFrames {
        scroll_only: value == Some("scroll"),
        ..Default::default()
    })
}

impl MetalFrames {
    /// Frames for a new window, logging input latency when the environment
    /// names a log.
    pub fn from_env() -> Self {
        let gesture_present = std::env::var(GESTURE_PRESENT_ENV).ok();
        Self {
            latency_log: RefCell::new(InputLatencyLog::from_env()),
            gesture: gesture_frames(gesture_present.as_deref()),
            ..Self::default()
        }
    }

    /// Whether gesture mode is on for this window.
    pub fn is_in_gesture_mode(&self) -> bool {
        self.gesture
            .as_ref()
            .is_some_and(|gesture| gesture.presenter.borrow().is_active())
    }

    /// Require the first event to dirty the window. During a gesture, keep
    /// any frame still owed from a previous event.
    pub fn begin_gesture_dispatch(&self) {
        self.input_woke.set(false);
        if let Some(gesture) = &self.gesture
            && !self.is_in_gesture_mode()
        {
            gesture.wanted.set(false);
        }
    }

    /// Records a dispatched event of `phase`, returning how presentation changes.
    pub fn gesture_after_event(&self, phase: GesturePhase) -> GestureTransition {
        let Some(gesture) = &self.gesture else {
            return GestureTransition::Stay;
        };
        if !self.is_in_gesture_mode() && (!self.is_attached() || gesture.acquiring.get().is_some())
        {
            return GestureTransition::Stay;
        }
        if phase == GesturePhase::Input && gesture.scroll_only {
            return GestureTransition::Stay;
        }
        gesture
            .presenter
            .borrow_mut()
            .after_event(host_time_seconds(), phase, gesture.wanted.get())
    }

    /// Hand the layer to the gesture renderer, paced at `refresh_interval` seconds.
    pub fn enter_gesture_mode(
        &self,
        renderer: &mut crate::renderer::Renderer,
        refresh_interval: f64,
    ) {
        self.replace(None);
        // The gesture supplies drawables too. Keep normal asynchronous
        // command-buffer presentation so drawing never waits for GPU scheduling.
        renderer.set_display_link_attached(true);
        if let Some(gesture) = &self.gesture {
            if let Some(layer) = renderer.layer() {
                gesture
                    .old_timeout
                    .set(Some(layer.allowsNextDrawableTimeout()));
                layer.setAllowsNextDrawableTimeout(true);
                // With two, a frame waits for the display to let go of one and
                // starts half a refresh late.
                if self.is_for_single_input() {
                    gesture
                        .old_drawable_count
                        .set(Some(layer.maximumDrawableCount()));
                    layer.setMaximumDrawableCount(3);
                }
            }
            let interval = if refresh_interval.is_finite() && refresh_interval > 0.0 {
                refresh_interval
            } else {
                FALLBACK_REFRESH_INTERVAL
            };
            gesture.refresh_interval.set(interval);
        }
    }

    /// Has `callback(view)` run at every refresh of `display_id` until gesture
    /// mode ends, unless it already does.
    pub fn start_refresh_clock(
        &self,
        display_id: CGDirectDisplayID,
        view: *mut c_void,
        callback: extern "C" fn(*mut c_void),
    ) {
        if let Some(gesture) = &self.gesture {
            let mut clock = gesture.refresh_clock.borrow_mut();
            let clock = clock.get_or_insert_with(|| WindowFrameSource::new(view, callback));
            if !clock.is_running() {
                clock.start(display_id).log_err();
            }
        }
    }

    /// Releases the refresh clock, whose callback uses the window's view.
    pub fn close_refresh_clock(&self) {
        if let Some(gesture) = &self.gesture {
            gesture.refresh_clock.take();
        }
    }

    /// Keeps the frames of a large motion evenly spaced while it runs.
    pub fn prefer_steady_frames(&self) {
        if let Some(gesture) = &self.gesture {
            gesture
                .presenter
                .borrow_mut()
                .prefer_steady_frames(host_time_seconds());
        }
    }

    /// Whether gesture mode draws for a single input rather than a gesture.
    pub fn is_for_single_input(&self) -> bool {
        self.gesture
            .as_ref()
            .is_some_and(|gesture| gesture.presenter.borrow().is_for_single_input())
    }

    /// Shows a windowed gesture's frames without waiting for a refresh. The
    /// presenter already paces them, and another wait in Metal queues input
    /// behind older frames. Full screen keeps the wait, as its layer may scan
    /// out directly. So do single inputs: the display stays uneven for a while
    /// after frames like these, which shows in what a click or a key animates.
    pub fn skip_display_sync(&self, layer: &CAMetalLayer) {
        if let Some(gesture) = &self.gesture
            && gesture.old_display_sync.get().is_none()
        {
            gesture.old_display_sync.set(Some(layer.displaySyncEnabled()));
            layer.setDisplaySyncEnabled(false);
        }
    }

    /// Whether a large motion runs.
    pub fn prefers_steady_frames(&self) -> bool {
        self.gesture.as_ref().is_some_and(|gesture| {
            gesture
                .presenter
                .borrow()
                .prefers_steady_frames(host_time_seconds())
        })
    }

    /// Records that the display refreshed.
    pub fn refreshed(&self) {
        if let Some(gesture) = &self.gesture {
            gesture
                .presenter
                .borrow_mut()
                .refreshed(host_time_seconds());
        }
    }

    /// Returns the layer to the window before the display link restarts.
    pub fn exit_gesture_mode(&self, renderer: &mut crate::renderer::Renderer) {
        if let Some(gesture) = &self.gesture {
            gesture.presenter.borrow_mut().abandon();
            if let Some(clock) = &mut *gesture.refresh_clock.borrow_mut() {
                clock.stop();
            }
            if let (Some(layer), Some(timeout)) = (renderer.layer(), gesture.old_timeout.take()) {
                layer.setAllowsNextDrawableTimeout(timeout);
                if let Some(count) = gesture.old_drawable_count.take() {
                    layer.setMaximumDrawableCount(count);
                }
                if let Some(sync) = gesture.old_display_sync.take() {
                    layer.setDisplaySyncEnabled(sync);
                }
            }
        }
        renderer.set_display_link_attached(false);
    }

    /// Reserve the only outstanding request for this window. Inputs received
    /// while the drawable is in flight are drawn together when it arrives.
    pub fn request_gesture_frame(&self) -> bool {
        let Some(gesture) = &self.gesture else {
            return false;
        };
        gesture.observe_displayed_frames();
        let now = host_time_seconds();
        if self.is_attached()
            || gesture.acquiring.get().is_some()
            || !gesture.wanted.get()
            || !gesture
                .presenter
                .borrow()
                .may_present(now, gesture.refresh_interval.get())
        {
            return false;
        }
        gesture.acquiring.set(Some(now));
        true
    }

    /// Drop a late drawable if occlusion, a resize or the watchdog already
    /// handed the layer back to the display link.
    pub fn finish_gesture_request(&self) -> bool {
        self.gesture.as_ref().is_some_and(|gesture| {
            gesture.acquiring.take().is_some() && self.is_in_gesture_mode() && !self.is_attached()
        })
    }

    /// Starts a gesture draw into `drawable`, logging its presentation.
    pub fn begin_gesture_frame(&self, drawable: &ProtocolObject<dyn CAMetalDrawable>) {
        let now = host_time_seconds();
        if let Some(gesture) = &self.gesture {
            gesture.wanted.set(false);
            gesture.frame_started.set(now);
            // Unsynced presentation times do not mark refresh boundaries.
            // Use the presenter's refresh-interval timer for these frames.
            if gesture.old_display_sync.get().is_none() {
                gesture.watch_display(drawable);
            }
        }
        if let Some(log) = &*self.latency_log.borrow() {
            let frame = FrameTimes {
                update_start: now,
                target: None,
            };
            log.begin_frame(drawable, frame);
        }
    }

    /// Ends a gesture draw that `used_drawable` or not.
    pub fn end_gesture_frame(&self, used_drawable: bool) {
        let Some(gesture) = &self.gesture else {
            return;
        };
        if used_drawable {
            let committed = host_time_seconds();
            gesture
                .frame_committed
                .borrow()
                .store(committed.to_bits(), Ordering::Relaxed);
            gesture
                .presenter
                .borrow_mut()
                .presented(gesture.frame_started.get(), committed);
        }
        if let Some(log) = &*self.latency_log.borrow() {
            log.end_frame(used_drawable, !used_drawable && !gesture.wanted.get());
        }
    }

    /// Checks whether the gesture is over, returning [`GestureTransition::Exit`]
    /// when the window should present with its display link again.
    pub fn gesture_tick(&self) -> GestureTransition {
        let Some(gesture) = &self.gesture else {
            return GestureTransition::Stay;
        };
        if self.is_attached() {
            gesture.presenter.borrow_mut().abandon();
            return GestureTransition::Stay;
        }
        let now = host_time_seconds();
        if gesture
            .acquiring
            .get()
            .is_some_and(|start| now - start > DRAWABLE_REQUEST_TIMEOUT)
            && self.is_in_gesture_mode()
        {
            return GestureTransition::Exit;
        }
        gesture.presenter.borrow_mut().tick(
            now,
            gesture.wanted.get() || gesture.acquiring.get().is_some(),
        )
    }

    /// Claims the gesture timer, returning how long to wait before the next
    /// tick, or `None` if one is already scheduled or gesture mode is off.
    pub fn schedule_gesture_tick(&self) -> Option<Duration> {
        let gesture = self.gesture.as_ref()?;
        gesture.observe_displayed_frames();
        let presenter = gesture.presenter.borrow();
        if !presenter.is_active() || gesture.tick_scheduled.replace(true) {
            return None;
        }
        let now = host_time_seconds();
        let interval = gesture.refresh_interval.get();
        let at = if gesture.wanted.get() && gesture.acquiring.get().is_none() {
            presenter.next_present_at(now, interval)
        } else {
            now + interval
        };
        Some(Duration::from_secs_f64((at - now).clamp(0.001, interval)))
    }

    /// Releases the gesture timer when it fires.
    pub fn gesture_tick_fired(&self) {
        if let Some(gesture) = &self.gesture {
            gesture.tick_scheduled.set(false);
        }
    }

    /// Sends presentations of inputs to `sink` as well as the latency log
    /// file, or stops with `None`. Inputs are only tracked while one of them
    /// is open.
    pub fn set_latency_sink(&self, sink: Option<Arc<LatencySink>>) {
        let mut log = self.latency_log.borrow_mut();
        *log = InputLatencyLog::with_sink(log.take(), sink);
    }

    /// Records an input that isn't a scroll or pinch for the latency log file,
    /// once its dispatch has asked for a frame. Nothing else counts these, so
    /// they never take a scroll's place in what a window observes.
    pub fn record_logged_input(&self, kind: InputKind, timestamp: f64, received: f64) {
        if let Some(log) = &*self.latency_log.borrow()
            && log.writes_file()
            && self.input_woke.get()
        {
            log.record_input(PendingInput {
                kind,
                timestamp,
                received,
            });
        }
    }

    /// Records an input for the latency log, if one is open.
    pub fn record_input(&self, kind: InputKind, timestamp: f64) {
        if let Some(log) = &*self.latency_log.borrow() {
            log.record_input(PendingInput {
                kind,
                timestamp,
                received: host_time_seconds(),
            });
        }
    }

    pub fn replace(&self, source: Option<MetalFrameSource>) {
        *self.source.borrow_mut() = source;
    }

    pub fn is_attached(&self) -> bool {
        self.source.borrow().is_some()
    }

    pub fn wake(&self) {
        self.woken.set(true);
        self.input_woke.set(true);
        if let Some(gesture) = &self.gesture {
            gesture.wanted.set(true);
        }
        // A source being replaced starts unpaused, so skipping it is safe.
        if let Ok(source) = self.source.try_borrow()
            && let Some(source) = source.as_ref()
        {
            source.set_paused(false);
        }
    }

    pub fn begin_frame(&self) {
        self.woken.set(false);
    }

    /// Logs when this update's drawable presents, if the latency log is open
    /// and an input is waiting for it.
    pub fn watch_presentation(&self, update: &CAMetalDisplayLinkUpdate) {
        if let Some(log) = &*self.latency_log.borrow() {
            let frame = FrameTimes {
                update_start: host_time_seconds(),
                target: Some(update.targetPresentationTimestamp()),
            };
            log.begin_frame(&update.drawable(), frame);
        }
    }

    pub fn debug_state(&self) -> serde_json::Value {
        let paused = self
            .source
            .try_borrow()
            .ok()
            .and_then(|source| source.as_ref().map(MetalFrameSource::is_paused));
        let frame_latency = self
            .source
            .try_borrow()
            .ok()
            .and_then(|source| source.as_ref().map(MetalFrameSource::frame_latency));
        serde_json::json!({
            "kind": "CAMetalDisplayLink",
            "attached": self.is_attached(),
            "paused": paused,
            "frame_latency": frame_latency,
            "latency_log": self
                .latency_log
                .try_borrow()
                .is_ok_and(|log| log.as_ref().is_some_and(InputLatencyLog::writes_file)),
            "gesture_present": self.gesture.is_some(),
            "gesture_mode": self.is_in_gesture_mode(),
            "woken": self.woken.get(),
        })
    }

    /// Ends an update, pausing the link if GPUI neither used its drawable nor
    /// asked for another frame while it ran. Returns whether it paused.
    pub fn end_frame(&self, used_drawable: bool) -> bool {
        let pause = !used_drawable && !self.woken.get();
        if pause && let Some(source) = self.source.borrow().as_ref() {
            source.set_paused(true);
        }
        if let Some(log) = &*self.latency_log.borrow() {
            log.end_frame(used_drawable, pause);
        }
        pause
    }
}

pub fn host_time_seconds() -> f64 {
    objc2_foundation::NSProcessInfo::processInfo().systemUptime()
}

/// The host time `seconds`, as from an event timestamp or a display link, as
/// an [`Instant`].
pub fn host_time_instant(seconds: f64) -> Option<Instant> {
    input_latency::instant_at(seconds, host_time_seconds(), Instant::now())
}

/// The current host time and [`Instant`], for converting a batch of host times.
pub fn host_time_now() -> (f64, Instant) {
    (host_time_seconds(), Instant::now())
}

/// A per-window source of frame requests, paced by the display the window is
/// on. The wrapped dispatch source coalesces vsync ticks from the display's
/// io thread and invokes `callback(data)` on the main queue.
pub struct WindowFrameSource {
    frame_requests: DispatchRetained<DispatchSource>,
    registration: Option<(CGDirectDisplayID, SubscriberId)>,
    signal: Arc<PlatformFrameSignal>,
}

impl WindowFrameSource {
    pub fn new(data: *mut c_void, callback: extern "C" fn(*mut c_void)) -> Self {
        let frame_requests = unsafe {
            let frame_requests = DispatchSource::new(
                &raw const _dispatch_source_type_data_add as *mut _,
                0,
                0,
                Some(DispatchQueue::main()),
            );
            frame_requests.set_context(data);
            frame_requests.set_event_handler_f(callback);
            // Resume before this source can ever be dropped: destroying a
            // suspended dispatch source is undefined behavior (#50875).
            frame_requests.resume();
            frame_requests
        };
        Self {
            frame_requests,
            registration: None,
            signal: Arc::new(PlatformFrameSignal::new()),
        }
    }

    pub fn start(&mut self, display_id: CGDirectDisplayID) -> Result<()> {
        self.stop();
        let subscriber_id =
            subscribe(display_id, self.frame_requests.clone(), self.signal.clone())?;
        self.registration = Some((display_id, subscriber_id));
        Ok(())
    }

    pub fn debug_state(&self) -> serde_json::Value {
        serde_json::json!({
            "kind": "CVDisplayLink",
            "attached": self.is_running(),
            "display_id": self.registration.map(|(display_id, _)| display_id),
        })
    }

    /// Whether the display's link is asking this window for frames.
    pub fn is_running(&self) -> bool {
        self.registration.is_some()
    }

    pub fn take_signal(&self) -> Option<(Instant, FrameRequestSource)> {
        self.signal.take()
    }

    pub fn stop(&mut self) {
        if let Some((display_id, subscriber_id)) = self.registration.take() {
            unsubscribe(display_id, subscriber_id);
        }
        self.signal.take();
    }
}

impl Drop for WindowFrameSource {
    fn drop(&mut self) {
        self.stop();
        // Unsubscribing makes this source unreachable from the output
        // callback, so unlike before (ZED-7XR) it is safe to actually release
        // it. Cancelling first guarantees the event handler never runs again;
        // its context points at the window's native view, which may be
        // deallocated after this.
        self.frame_requests.cancel();
    }
}

mod sys {
    //! Derived from display-link crate under the following license:
    //! <https://github.com/BrainiumLLC/display-link/blob/master/LICENSE-MIT>
    //! Apple docs: [CVDisplayLink](https://developer.apple.com/documentation/corevideo/cvdisplaylinkoutputcallback?language=objc)
    #![allow(dead_code, non_upper_case_globals)]

    use anyhow::Result;
    use core_graphics::display::CGDirectDisplayID;
    use foreign_types::{ForeignType, foreign_type};
    use std::{
        ffi::c_void,
        fmt::{self, Debug, Formatter},
    };

    #[derive(Debug)]
    pub enum CVDisplayLink {}

    foreign_type! {
        pub unsafe type DisplayLink {
            type CType = CVDisplayLink;
            fn drop = CVDisplayLinkRelease;
            fn clone = CVDisplayLinkRetain;
        }
    }

    impl Debug for DisplayLink {
        fn fmt(&self, formatter: &mut Formatter) -> fmt::Result {
            formatter
                .debug_tuple("DisplayLink")
                .field(&self.as_ptr())
                .finish()
        }
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub(crate) struct CVTimeStamp {
        pub version: u32,
        pub video_time_scale: i32,
        pub video_time: i64,
        pub host_time: u64,
        pub rate_scalar: f64,
        pub video_refresh_period: i64,
        pub smpte_time: CVSMPTETime,
        pub flags: u64,
        pub reserved: u64,
    }

    pub type CVTimeStampFlags = u64;

    pub const kCVTimeStampVideoTimeValid: CVTimeStampFlags = 1 << 0;
    pub const kCVTimeStampHostTimeValid: CVTimeStampFlags = 1 << 1;
    pub const kCVTimeStampSMPTETimeValid: CVTimeStampFlags = 1 << 2;
    pub const kCVTimeStampVideoRefreshPeriodValid: CVTimeStampFlags = 1 << 3;
    pub const kCVTimeStampRateScalarValid: CVTimeStampFlags = 1 << 4;
    pub const kCVTimeStampTopField: CVTimeStampFlags = 1 << 16;
    pub const kCVTimeStampBottomField: CVTimeStampFlags = 1 << 17;
    pub const kCVTimeStampVideoHostTimeValid: CVTimeStampFlags =
        kCVTimeStampVideoTimeValid | kCVTimeStampHostTimeValid;
    pub const kCVTimeStampIsInterlaced: CVTimeStampFlags =
        kCVTimeStampTopField | kCVTimeStampBottomField;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub(crate) struct CVSMPTETime {
        pub subframes: i16,
        pub subframe_divisor: i16,
        pub counter: u32,
        pub time_type: u32,
        pub flags: u32,
        pub hours: i16,
        pub minutes: i16,
        pub seconds: i16,
        pub frames: i16,
    }

    pub type CVSMPTETimeType = u32;

    pub const kCVSMPTETimeType24: CVSMPTETimeType = 0;
    pub const kCVSMPTETimeType25: CVSMPTETimeType = 1;
    pub const kCVSMPTETimeType30Drop: CVSMPTETimeType = 2;
    pub const kCVSMPTETimeType30: CVSMPTETimeType = 3;
    pub const kCVSMPTETimeType2997: CVSMPTETimeType = 4;
    pub const kCVSMPTETimeType2997Drop: CVSMPTETimeType = 5;
    pub const kCVSMPTETimeType60: CVSMPTETimeType = 6;
    pub const kCVSMPTETimeType5994: CVSMPTETimeType = 7;

    pub type CVSMPTETimeFlags = u32;

    pub const kCVSMPTETimeValid: CVSMPTETimeFlags = 1 << 0;
    pub const kCVSMPTETimeRunning: CVSMPTETimeFlags = 1 << 1;

    pub type CVDisplayLinkOutputCallback = unsafe extern "C" fn(
        display_link_out: *mut CVDisplayLink,
        // A pointer to the current timestamp. This represents the timestamp when the callback is called.
        current_time: *const CVTimeStamp,
        // A pointer to the output timestamp. This represents the timestamp for when the frame will be displayed.
        output_time: *const CVTimeStamp,
        // Unused
        flags_in: i64,
        // Unused
        flags_out: *mut i64,
        // A pointer to app-defined data.
        display_link_context: *mut c_void,
    ) -> i32;

    #[link(name = "CoreFoundation", kind = "framework")]
    #[link(name = "CoreVideo", kind = "framework")]
    #[allow(improper_ctypes, unknown_lints, clippy::duplicated_attributes)]
    unsafe extern "C" {
        pub fn CVDisplayLinkCreateWithActiveCGDisplays(
            display_link_out: *mut *mut CVDisplayLink,
        ) -> i32;
        pub fn CVDisplayLinkSetCurrentCGDisplay(
            display_link: &mut DisplayLinkRef,
            display_id: u32,
        ) -> i32;
        pub fn CVDisplayLinkSetOutputCallback(
            display_link: &mut DisplayLinkRef,
            callback: CVDisplayLinkOutputCallback,
            user_info: *mut c_void,
        ) -> i32;
        pub fn CVDisplayLinkStart(display_link: &mut DisplayLinkRef) -> i32;
        pub fn CVDisplayLinkStop(display_link: &mut DisplayLinkRef) -> i32;
        pub fn CVDisplayLinkRelease(display_link: *mut CVDisplayLink);
        pub fn CVDisplayLinkRetain(display_link: *mut CVDisplayLink) -> *mut CVDisplayLink;
    }

    impl DisplayLink {
        /// Apple docs: [CVDisplayLinkCreateWithCGDisplay](https://developer.apple.com/documentation/corevideo/1456981-cvdisplaylinkcreatewithcgdisplay?language=objc)
        pub unsafe fn new(
            display_id: CGDirectDisplayID,
            callback: CVDisplayLinkOutputCallback,
            user_info: *mut c_void,
        ) -> Result<Self> {
            unsafe {
                let mut display_link: *mut CVDisplayLink = 0 as _;

                let code = CVDisplayLinkCreateWithActiveCGDisplays(&mut display_link);
                anyhow::ensure!(code == 0, "could not create display link, code: {}", code);

                let mut display_link = DisplayLink::from_ptr(display_link);

                let code = CVDisplayLinkSetOutputCallback(&mut display_link, callback, user_info);
                anyhow::ensure!(code == 0, "could not set output callback, code: {}", code);

                let code = CVDisplayLinkSetCurrentCGDisplay(&mut display_link, display_id);
                anyhow::ensure!(
                    code == 0,
                    "could not assign display to display link, code: {}",
                    code
                );

                Ok(display_link)
            }
        }
    }

    impl DisplayLinkRef {
        /// Apple docs: [CVDisplayLinkStart](https://developer.apple.com/documentation/corevideo/1457193-cvdisplaylinkstart?language=objc)
        pub unsafe fn start(&mut self) -> Result<()> {
            unsafe {
                let code = CVDisplayLinkStart(self);
                anyhow::ensure!(code == 0, "could not start display link, code: {}", code);
                Ok(())
            }
        }

        /// Apple docs: [CVDisplayLinkStop](https://developer.apple.com/documentation/corevideo/1457281-cvdisplaylinkstop?language=objc)
        pub unsafe fn stop(&mut self) -> Result<()> {
            unsafe {
                let code = CVDisplayLinkStop(self);
                anyhow::ensure!(code == 0, "could not stop display link, code: {}", code);
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod gesture_tests {
    use super::*;

    fn active_frames() -> MetalFrames {
        let frames = MetalFrames {
            gesture: gesture_frames(None),
            ..Default::default()
        };
        let gesture = frames.gesture.as_ref().unwrap();
        gesture.refresh_interval.set(FALLBACK_REFRESH_INTERVAL);
        gesture
            .presenter
            .borrow_mut()
            .after_event(host_time_seconds(), GesturePhase::Moving, true);
        frames.wake();
        frames
    }

    #[test]
    fn gesture_requests_coalesce_and_keep_the_last_input() {
        let frames = active_frames();
        assert!(frames.request_gesture_frame());
        frames.begin_gesture_dispatch();
        frames.wake();
        assert!(!frames.request_gesture_frame());
        assert!(frames.finish_gesture_request());
        assert!(!frames.finish_gesture_request());
        assert!(frames.gesture.as_ref().unwrap().wanted.get());
    }

    #[test]
    fn paused_link_fallback_drops_late_drawable() {
        let frames = active_frames();
        assert!(frames.request_gesture_frame());
        let gesture = frames.gesture.as_ref().unwrap();
        gesture
            .acquiring
            .set(Some(host_time_seconds() - DRAWABLE_REQUEST_TIMEOUT - 0.001));
        assert_eq!(frames.gesture_tick(), GestureTransition::Exit);
        gesture.presenter.borrow_mut().abandon();
        assert_eq!(
            frames.gesture_after_event(GesturePhase::Moving),
            GestureTransition::Stay
        );
        assert!(!frames.finish_gesture_request());
    }

    #[test]
    fn disabled_or_detached_gestures_leave_frame_requests_alone() {
        for value in [Some("0"), None] {
            let frames = MetalFrames {
                gesture: gesture_frames(value),
                ..Default::default()
            };
            frames.begin_gesture_dispatch();
            frames.wake();
            assert_eq!(
                frames.gesture_after_event(GesturePhase::Moving),
                GestureTransition::Stay
            );
            assert!(!frames.request_gesture_frame());
            assert!(frames.woken.get());
        }
    }
}
