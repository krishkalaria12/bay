//! Aggregate desktop filtering work. No request data leaves the blocker.
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

static PERIOD: AtomicU64 = AtomicU64::new(0);
static COUNTS: Mutex<ResponseCounts> = Mutex::new(ResponseCounts {
    checked: 0,
    scriptlet_lookups: 0,
    headers: 0,
    scripts_rewritten: 0,
    cosmetic_frames: 0,
    shared_sheets: 0,
});

#[derive(Default)]
pub struct ResponseCounts {
    pub checked: u64,
    pub scriptlet_lookups: u64,
    pub headers: u64,
    pub scripts_rewritten: u64,
    pub cosmetic_frames: u64,
    pub shared_sheets: u64,
}

/// Clear counts on every consent change. Zero means collection is off.
pub fn set_period(epoch: Option<u64>) {
    let mut counts = COUNTS.lock().unwrap_or_else(|e| e.into_inner());
    PERIOD.store(epoch.unwrap_or(0), Ordering::Relaxed);
    *counts = ResponseCounts::default();
}

pub fn take() -> ResponseCounts {
    std::mem::take(&mut *COUNTS.lock().unwrap_or_else(|e| e.into_inner()))
}

pub(crate) fn period() -> u64 {
    PERIOD.load(Ordering::Relaxed)
}

fn record(ticket: u64, update: impl FnOnce(&mut ResponseCounts)) {
    if ticket != 0 {
        let mut counts = COUNTS.lock().unwrap_or_else(|e| e.into_inner());
        if ticket == period() {
            update(&mut counts);
        }
    }
}

pub(crate) fn response(ticket: u64, headers: bool) {
    record(ticket, |counts| {
        counts.checked += 1;
        counts.headers += u64::from(headers);
    });
}

pub(crate) fn scriptlet_lookup(ticket: u64) {
    record(ticket, |counts| counts.scriptlet_lookups += 1);
}

pub(crate) fn script_rewritten(ticket: u64) {
    record(ticket, |counts| counts.scripts_rewritten += 1);
}

pub(crate) fn frame(ticket: u64, shared: bool) {
    record(ticket, |counts| {
        counts.cosmetic_frames += 1;
        counts.shared_sheets += u64::from(shared);
    });
}
