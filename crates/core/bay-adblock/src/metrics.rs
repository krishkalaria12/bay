//! Aggregate desktop response work. No request data leaves the blocker.
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

static PERIOD: AtomicU64 = AtomicU64::new(0);
static COUNTS: Mutex<ResponseCounts> = Mutex::new(ResponseCounts {
    checked: 0,
    headers: 0,
});

#[derive(Default)]
pub struct ResponseCounts {
    pub checked: u64,
    pub headers: u64,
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

pub(crate) fn response(ticket: u64, headers: bool) {
    if ticket != 0 {
        let mut counts = COUNTS.lock().unwrap_or_else(|e| e.into_inner());
        if ticket == period() {
            counts.checked += 1;
            counts.headers += u64::from(headers);
        }
    }
}
