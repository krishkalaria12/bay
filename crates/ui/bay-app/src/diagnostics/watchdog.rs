//! The platform marks run-loop waits, and named spans give the innermost
//! activity. Never count the time spent idle between UI callbacks as a stall.
use super::*;
#[cfg(not(target_os = "macos"))]
use std::sync::Condvar;

struct Busy {
    since: Instant,
    activity: &'static str,
    epoch: Option<u64>,
    frames: Option<Vec<Value>>,
}
struct Stall {
    duration: u64,
    activity: &'static str,
    epoch: Option<u64>,
    frames: Vec<Value>,
}
#[derive(Default)]
struct Watch {
    epoch: Option<u64>,
    busy: Option<Busy>,
    completed: VecDeque<Stall>,
}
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
        if watch.busy.is_none() {
            watch.busy = Some(Busy {
                since: Instant::now(),
                activity: "main",
                epoch: watch.epoch,
                frames: None,
            });
            native::watchdog_arm(perf::FREEZE_MS);
        }
    } else {
        finish(&mut watch);
    }
}
fn finish(watch: &mut Watch) {
    let Some(busy) = watch.busy.take() else {
        return;
    };
    #[cfg(target_os = "macos")]
    native::watchdog_disarm();
    let duration = busy.since.elapsed().as_millis() as u64;
    if duration < 250 {
        return;
    }
    if watch.completed.len() >= 128 {
        watch.completed.pop_front();
    }
    watch.completed.push_back(Stall {
        duration,
        activity: busy.activity,
        epoch: busy.epoch,
        frames: busy.frames.unwrap_or_default(),
    });
}
#[cfg(target_os = "macos")]
extern "C" fn on_freeze_timer(_: *mut std::ffi::c_void) {
    let since = {
        let Ok(watch) = WATCH.lock() else {
            return;
        };
        let Some(busy) = watch.busy.as_ref().filter(|b| b.frames.is_none()) else {
            return;
        };
        let remaining = Duration::from_millis(perf::FREEZE_MS).saturating_sub(busy.since.elapsed());
        if !remaining.is_zero() {
            native::watchdog_arm(remaining.as_millis().max(1) as u64);
            return;
        }
        busy.since
    };
    let frames = native::main_stack();
    if let Ok(mut watch) = WATCH.lock()
        && let Some(busy) = watch.busy.as_mut().filter(|b| b.since == since)
    {
        busy.frames = Some(frames);
    }
}
#[cfg(not(target_os = "macos"))]
fn sample() {
    let Ok(mut watch) = WATCH.lock() else {
        return;
    };
    loop {
        let Some(busy) = watch.busy.as_ref().filter(|b| b.frames.is_none()) else {
            let Ok(next) = WAKE.wait(watch) else {
                return;
            };
            watch = next;
            continue;
        };
        let remaining = Duration::from_millis(perf::FREEZE_MS).saturating_sub(busy.since.elapsed());
        if remaining.is_zero() {
            let since = busy.since;
            drop(watch);
            let frames = native::main_stack();
            let Ok(next) = WATCH.lock() else {
                return;
            };
            watch = next;
            if let Some(busy) = watch.busy.as_mut().filter(|b| b.since == since) {
                busy.frames = Some(frames);
            }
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
        if let Some(busy) = watch.busy.as_mut() {
            previous = Some(busy.activity);
            if busy.frames.is_none() {
                busy.activity = name;
            }
        } else {
            watch.busy = Some(Busy {
                since: start,
                activity: name,
                epoch: watch.epoch,
                frames: None,
            });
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
        if let Ok(mut watch) = WATCH.lock()
            && let Some(busy) = watch.busy.as_mut()
        {
            if let Some(previous) = self.previous {
                if busy.frames.is_none() {
                    busy.activity = previous;
                }
            } else if busy.since == self.start {
                finish(&mut watch);
            }
        }
    }
}
pub(super) fn drain() {
    let Ok(mut watch) = WATCH.lock() else {
        return;
    };
    let stalls = std::mem::take(&mut watch.completed);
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
                "activity": stall.activity,
                "signature": crash::signature(stall.activity, &stall.frames),
                "frames": json!(stall.frames).to_string(),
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
