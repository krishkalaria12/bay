//! Desktop scriptlet lookups during the current consent period.
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

static PERIOD: AtomicU64 = AtomicU64::new(0);
static LOOKUPS: Mutex<Option<u64>> = Mutex::new(None);

pub fn set_period(epoch: Option<u64>) {
    let mut lookups = LOOKUPS.lock().unwrap_or_else(|e| e.into_inner());
    PERIOD.store(epoch.unwrap_or(0), Ordering::Relaxed);
    *lookups = None;
}

pub fn take() -> Option<u64> {
    LOOKUPS.lock().unwrap_or_else(|e| e.into_inner()).take()
}

pub(crate) fn period() -> u64 {
    PERIOD.load(Ordering::Relaxed)
}

fn record(ticket: u64, count: u64) {
    if ticket != 0 {
        let mut lookups = LOOKUPS.lock().unwrap_or_else(|e| e.into_inner());
        if ticket == period() {
            *lookups.get_or_insert(0) += count;
        }
    }
}

pub(crate) fn scriptlet_lookup(ticket: u64) {
    record(ticket, 1);
}

// A frame that skips all lookups is a real zero, unlike an idle period.
pub(crate) fn frame(ticket: u64) {
    record(ticket, 0);
}
