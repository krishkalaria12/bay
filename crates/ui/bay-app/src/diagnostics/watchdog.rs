//! The platform marks run-loop waits, and named spans give the innermost
//! activity. Never count the time spent idle between UI callbacks as a stall.
use super::*;
#[cfg(not(target_os = "macos"))]
use std::sync::Condvar;

use bay_runtime::watchdog::Watch;

static WATCH: LazyLock<Mutex<Watch>> = LazyLock::new(|| Mutex::new(Watch::default()));
#[cfg(not(target_os = "macos"))]
static WAKE: Condvar = Condvar::new();

pub(super) fn install() {
    #[cfg(target_os = "macos")]
    {
        native::watchdog_init(on_freeze_timer);
        native::observe();
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = std::thread::Builder::new()
            .name("bay-watchdog".into())
            .spawn(sample);
    }
}
pub(super) fn period(epoch: Option<u64>) {
    if let Ok(mut watch) = WATCH.lock() {
        watch.epoch = epoch;
    }
}
#[cfg(target_os = "macos")]
pub fn activity(busy: bool) {
    let Ok(mut watch) = WATCH.lock() else {
        return;
    };
    if busy {
        if watch.since().is_none() {
            watch.start(Instant::now(), "main");
            native::watchdog_arm(perf::FREEZE_MS);
        }
    } else {
        finish(&mut watch);
    }
}
fn finish(watch: &mut Watch) {
    if watch.since().is_none() {
        return;
    }
    #[cfg(target_os = "macos")]
    native::watchdog_disarm();
    watch.finish(Instant::now());
}

fn capture(since: Instant) {
    let resolve = native::main_stack();
    // The walk must belong to this turn. Only resolving image IDs and
    // offsets is allowed to outlive it, always outside the watch lock.
    let sample = WATCH.lock().ok().and_then(|mut watch| watch.capture(since));
    if let Some(sample) = sample {
        let _ = sample.set(resolve());
    }
}

#[cfg(target_os = "macos")]
extern "C" fn on_freeze_timer(_: *mut std::ffi::c_void) {
    let since = {
        let Ok(watch) = WATCH.lock() else {
            return;
        };
        let Some(since) = watch.unsampled() else {
            return;
        };
        let remaining = Duration::from_millis(perf::FREEZE_MS).saturating_sub(since.elapsed());
        if !remaining.is_zero() {
            native::watchdog_arm(remaining.as_millis().max(1) as u64);
            return;
        }
        since
    };
    capture(since);
}
#[cfg(not(target_os = "macos"))]
fn sample() {
    let Ok(mut watch) = WATCH.lock() else {
        return;
    };
    loop {
        let Some(since) = watch.unsampled() else {
            let Ok(next) = WAKE.wait(watch) else {
                return;
            };
            watch = next;
            continue;
        };
        let remaining = Duration::from_millis(perf::FREEZE_MS).saturating_sub(since.elapsed());
        if remaining.is_zero() {
            drop(watch);
            capture(since);
            let Ok(next) = WATCH.lock() else {
                return;
            };
            watch = next;
        } else {
            let Ok((next, _)) = WAKE.wait_timeout(watch, remaining) else {
                return;
            };
            watch = next;
        }
    }
}
pub struct Span {
    start: Instant,
    previous: Option<&'static str>,
}
pub fn span(name: &'static str) -> Span {
    let start = Instant::now();
    let mut previous = None;
    if let Ok(mut watch) = WATCH.lock() {
        previous = watch.replace_activity(name);
        if previous.is_none() {
            watch.start(start, name);
            #[cfg(target_os = "macos")]
            native::watchdog_arm(perf::FREEZE_MS);
            #[cfg(not(target_os = "macos"))]
            WAKE.notify_one();
        }
    }
    Span { start, previous }
}
impl Drop for Span {
    fn drop(&mut self) {
        if let Ok(mut watch) = WATCH.lock() {
            if let Some(previous) = self.previous {
                watch.replace_activity(previous);
            } else if watch.since() == Some(self.start) {
                finish(&mut watch);
            }
        }
    }
}
pub(super) fn drain() {
    let Ok(mut watch) = WATCH.lock() else {
        return;
    };
    let stalls = watch.take_ready();
    drop(watch);
    for stall in stalls {
        let Some(bucket) = perf::stall_bucket(stall.duration) else {
            continue;
        };
        let report = STATE.with_borrow_mut(|s| {
            let allowed = s.epoch.is_some() && s.epoch == stall.epoch;
            if allowed {
                s.performance.stall(stall.duration);
            }
            if stall.duration < perf::FREEZE_MS {
                return None;
            }
            let data = json!({
                "freeze_duration": bucket,
                "freeze_ms": stall.duration,
                "freeze_ongoing": false,
                "stack_capture": if cfg!(target_os = "macos") { stall.capture_status() } else { "unsupported" },
                "activity": stall.activity,
                "signature": crash::signature(stall.activity, stall.frames()),
                "frames": json!(stall.frames()).to_string(),
                "uptime": elapsed() / 1000,
                "memory_pressure": pressure(s.system),
                "on_battery": s.system.on_battery,
                "tabs_floor": s.tabs,
                "windows": s.windows
            });
            s.history.push_front(data.clone());
            s.history.truncate(20);
            if let Some(dir) = app::data_dir() {
                let _ = dir.write(FREEZES, &json!(s.history).to_string());
            }
            if !allowed || s.freezes >= perf::MAX_FREEZES {
                return None;
            }
            s.freezes += 1;
            Some(data)
        });
        if let Some(report) = report {
            telemetry::emit("app_freeze", report);
        }
    }
}
