use block2::RcBlock;
pub use gpui::InputLatencyKind as InputKind;
use gpui::InputLatencySample;
use objc2::{
    msg_send,
    runtime::{AnyObject, ProtocolObject},
};
use objc2_quartz_core::CAMetalDrawable;
use gpui_scheduler::Instant;
use std::{
    cell::RefCell,
    fs::{File, OpenOptions},
    io::Write,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

const LATENCY_LOG_ENV: &str = "BAY_GPUI_LATENCY_LOG";
const LATE_TOLERANCE_SECONDS: f64 = 0.001;
const MAX_PENDING_SAMPLES: usize = 256;

fn label(kind: InputKind) -> &'static str {
    match kind {
        InputKind::Scroll => "scroll",
        InputKind::Momentum => "momentum",
        InputKind::Magnify => "magnify",
        InputKind::Key => "key",
        InputKind::Click => "click",
        InputKind::Hover => "hover",
    }
}

/// An input waiting for the first frame drawn after it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PendingInput {
    /// What the input was.
    pub kind: InputKind,
    /// The event's timestamp, in host-time seconds.
    pub timestamp: f64,
    /// When the window received the event, in host-time seconds.
    pub received: f64,
}

/// When an update started and the presentation time it targets, in host-time
/// seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameTimes {
    /// When the display link's update began.
    pub update_start: f64,
    /// The time the update's drawable is meant to reach the display, when a
    /// display link set one.
    pub target: Option<f64>,
}

/// Matches inputs to the frames that show them.
///
/// The oldest input not yet shown waits for the next frame that draws. An
/// update that neither draws nor asks for another frame means the input
/// changed nothing, so it stops waiting.
#[derive(Default, Debug)]
pub struct InputLatencyTracker {
    pending: Option<PendingInput>,
    in_flight: Option<PendingInput>,
}

impl InputLatencyTracker {
    /// Records an input unless an older one is still waiting.
    pub fn record_input(&mut self, input: PendingInput) {
        self.pending.get_or_insert(input);
    }

    /// Starts an update, returning the input its frame would show.
    pub fn begin_frame(&mut self) -> Option<PendingInput> {
        self.in_flight = self.pending;
        self.in_flight
    }

    /// Ends an update that `drew` a frame, or `went_idle` without one.
    pub fn end_frame(&mut self, drew: bool, went_idle: bool) {
        let in_flight = self.in_flight.take();
        if (drew && in_flight.is_some()) || (!drew && went_idle) {
            self.pending = None;
        }
    }
}

/// One frame's line in the latency log, in milliseconds except for the flag
/// and the last two columns: the input kind, input to presentation, whether
/// the frame missed its target, presentation after the target, input to the
/// window receiving it, receipt to the update that drew it, that update to its
/// target, and the times it was presented and its input received in host-time
/// seconds. Columns that need a target show `-` without one, and so do those
/// that need a presentation when a newer frame took this one's place.
pub fn latency_line(input: PendingInput, presented_time: Option<f64>, frame: FrameTimes) -> String {
    let ms = |seconds: f64| format!("{:.2}", seconds * 1000.0);
    let received = ms(input.received - input.timestamp);
    let waited = ms(frame.update_start - input.received);
    let kind = label(input.kind);
    let Some(presented_time) = presented_time else {
        return format!("{kind} - - - {received} {waited} - - {:.4}\n", input.received);
    };
    let (late, past_target, lead) = match frame.target {
        Some(target) => (
            u8::from(presented_time > target + LATE_TOLERANCE_SECONDS).to_string(),
            ms(presented_time - target),
            ms(target - frame.update_start),
        ),
        None => ("-".into(), "-".into(), "-".into()),
    };
    format!(
        "{kind} {} {late} {past_target} {received} {waited} {lead} {presented_time:.4} {:.4}\n",
        ms(presented_time - input.timestamp),
        input.received,
    )
}

/// The host time `seconds` as an [`Instant`], given the host time and the
/// [`Instant`] of one moment. Both clocks count from the same machine
/// timebase, so the offset between them carries over.
pub fn instant_at(seconds: f64, now_seconds: f64, now: Instant) -> Option<Instant> {
    let offset = seconds - now_seconds;
    if !offset.is_finite() {
        return None;
    }
    if offset >= 0.0 {
        now.checked_add(Duration::from_secs_f64(offset))
    } else {
        now.checked_sub(Duration::from_secs_f64(-offset))
    }
}

/// An input whose frame reached the display, as a presented handler saw it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PresentedInput {
    /// The input the frame showed.
    pub input: PendingInput,
    /// When the frame reached the display, in host-time seconds.
    pub presented_time: f64,
    /// The update that drew the frame.
    pub frame: FrameTimes,
}

impl PresentedInput {
    /// The sample for this presentation, converting host times with the host
    /// time and [`Instant`] of one recent moment.
    pub fn sample(&self, now_seconds: f64, now: Instant) -> Option<InputLatencySample> {
        let at = |seconds: f64| instant_at(seconds, now_seconds, now);
        Some(InputLatencySample {
            kind: self.input.kind,
            event_time: at(self.input.timestamp)?,
            received_time: at(self.input.received)?,
            frame_start: at(self.frame.update_start)?,
            target_presented_time: match self.frame.target {
                Some(target) => Some(at(target)?),
                None => None,
            },
            presented_time: at(self.presented_time)?,
            late: self
                .frame
                .target
                .map(|target| self.presented_time > target + LATE_TOLERANCE_SECONDS),
        })
    }
}

/// Presentations waiting for the main thread. Presented handlers run on a
/// system thread, push here and call `notify`, which should arrange for the
/// main thread to [`take`](Self::take) them.
pub struct LatencySink {
    pending: Mutex<Vec<PresentedInput>>,
    notify: Box<dyn Fn() + Send + Sync>,
}

impl LatencySink {
    /// A sink that calls `notify` after each presentation it receives.
    pub fn new(notify: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            pending: Mutex::default(),
            notify: Box::new(notify),
        }
    }

    /// Queues a presentation, dropping it when the main thread has fallen
    /// [`MAX_PENDING_SAMPLES`] behind.
    pub fn push(&self, presented: PresentedInput) {
        let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        if pending.len() >= MAX_PENDING_SAMPLES {
            return;
        }
        pending.push(presented);
        drop(pending);
        (self.notify)();
    }

    /// Takes the queued presentations, oldest first.
    pub fn take(&self) -> Vec<PresentedInput> {
        std::mem::take(&mut *self.pending.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// Reports that `input`'s frame reached the display at `presented_time`, or
/// never did if that is zero: a line in the latency log file, and for a shown
/// frame a presentation for the sink, for whichever are open. Called from the
/// drawable's presented handler.
pub fn report_presentation(
    presented: PresentedInput,
    file: Option<&Mutex<File>>,
    sink: Option<&LatencySink>,
) {
    let shown = Some(presented.presented_time).filter(|time| time.is_finite() && *time > 0.0);
    if let Some(file) = file {
        let line = latency_line(presented.input, shown, presented.frame);
        let mut file = file.lock().unwrap_or_else(PoisonError::into_inner);
        file.write_all(line.as_bytes()).ok();
    }
    if let Some(sink) = sink.filter(|_| shown.is_some()) {
        sink.push(presented);
    }
}

/// A window's input-to-presentation latency tracking, writing the log named
/// by `BAY_GPUI_LATENCY_LOG=<path>` and feeding a [`LatencySink`], for
/// whichever are open.
pub struct InputLatencyLog {
    file: Option<Arc<Mutex<File>>>,
    sink: Option<Arc<LatencySink>>,
    tracker: RefCell<InputLatencyTracker>,
    watching: RefCell<Option<Arc<AtomicBool>>>,
}

impl InputLatencyLog {
    /// Opens the log named by the environment, or returns `None` when unset.
    pub fn from_env() -> Option<Self> {
        let path = std::env::var_os(LATENCY_LOG_ENV)?;
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .inspect_err(|error| log::error!("opening the latency log {path:?}: {error}"))
            .ok()?;
        Some(Self::new(Some(Arc::new(Mutex::new(file))), None))
    }

    fn new(file: Option<Arc<Mutex<File>>>, sink: Option<Arc<LatencySink>>) -> Self {
        Self {
            file,
            sink,
            tracker: RefCell::default(),
            watching: RefCell::default(),
        }
    }

    /// Replaces where presentations go besides the log file, returning `None`
    /// when neither remains.
    pub fn with_sink(log: Option<Self>, sink: Option<Arc<LatencySink>>) -> Option<Self> {
        match log {
            Some(mut log) => {
                log.sink = sink;
                (log.file.is_some() || log.sink.is_some()).then_some(log)
            }
            None => sink.map(|sink| Self::new(None, Some(sink))),
        }
    }

    /// Whether presentations are written to the log file.
    pub fn writes_file(&self) -> bool {
        self.file.is_some()
    }

    /// Records an input that may dirty the window.
    pub fn record_input(&self, input: PendingInput) {
        self.tracker.borrow_mut().record_input(input);
    }

    /// Starts an update, logging when `drawable` presents if its frame would
    /// show a waiting input. A drawable the update leaves unused logs nothing,
    /// even when it is presented by a later update.
    pub fn begin_frame(&self, drawable: &ProtocolObject<dyn CAMetalDrawable>, frame: FrameTimes) {
        let Some(input) = self.tracker.borrow_mut().begin_frame() else {
            return;
        };
        let file = self.file.clone();
        let sink = self.sink.clone();
        let armed = Arc::new(AtomicBool::new(true));
        self.watching.replace(Some(armed.clone()));
        let handler = RcBlock::new(move |presented: *mut AnyObject| {
            if presented.is_null() || !armed.swap(false, Ordering::Relaxed) {
                return;
            }
            let presented_time: f64 = unsafe { msg_send![presented, presentedTime] };
            report_presentation(
                PresentedInput {
                    input,
                    presented_time,
                    frame,
                },
                file.as_deref(),
                sink.as_deref(),
            );
        });
        let _: () = unsafe { msg_send![drawable, addPresentedHandler: &*handler] };
    }

    /// Ends an update. See [`InputLatencyTracker::end_frame`].
    pub fn end_frame(&self, drew: bool, went_idle: bool) {
        if let Some(armed) = self.watching.take()
            && !drew
        {
            armed.store(false, Ordering::Relaxed);
        }
        self.tracker.borrow_mut().end_frame(drew, went_idle);
    }
}

#[test]
fn a_replaced_frame_still_logs_when_its_input_arrived() {
    let input = PendingInput {
        kind: InputKind::Key,
        timestamp: 10.0,
        received: 10.001,
    };
    let frame = FrameTimes {
        update_start: 10.002,
        target: None,
    };
    assert_eq!(
        latency_line(input, Some(10.02), frame),
        "key 20.00 - - 1.00 1.00 - 10.0200 10.0010\n"
    );
    assert_eq!(
        latency_line(input, None, frame),
        "key - - - 1.00 1.00 - - 10.0010\n"
    );
}
