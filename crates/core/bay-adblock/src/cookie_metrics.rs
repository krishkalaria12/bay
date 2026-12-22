//! Counts of desktop cookie rule decisions within one diagnostics consent period.
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

static ENABLED: AtomicBool = AtomicBool::new(false);
static COUNTS: Mutex<Counts> = Mutex::new(Counts {
    checks: 0,
    matches: 0,
});

#[derive(Default)]
pub struct Counts {
    pub checks: u64,
    pub matches: u64,
}

pub fn set_enabled(enabled: bool) {
    let mut counts = COUNTS.lock().unwrap_or_else(|e| e.into_inner());
    ENABLED.store(enabled, Ordering::Relaxed);
    *counts = Counts::default();
}

pub fn take() -> Counts {
    std::mem::take(&mut *COUNTS.lock().unwrap_or_else(|e| e.into_inner()))
}

pub(crate) fn record(matched: bool) {
    if ENABLED.load(Ordering::Relaxed) {
        let mut counts = COUNTS.lock().unwrap_or_else(|e| e.into_inner());
        if ENABLED.load(Ordering::Relaxed) {
            counts.checks += 1;
            counts.matches += u64::from(matched);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_only_within_a_consent_period() {
        set_enabled(false);
        record(true);
        assert_eq!(take().checks, 0);
        set_enabled(true);
        record(false);
        record(true);
        let counts = take();
        assert_eq!((counts.checks, counts.matches), (2, 1));
        assert_eq!(take().checks, 0);
        record(true);
        set_enabled(false);
        assert_eq!(take().checks, 0);
    }
}
