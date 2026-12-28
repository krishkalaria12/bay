//! Counts of desktop cookie rule decisions within one diagnostics consent period.
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
struct Metrics {
    enabled: AtomicBool,
    counts: Mutex<Counts>,
}

static METRICS: Metrics = Metrics {
    enabled: AtomicBool::new(false),
    counts: Mutex::new(Counts {
        checks: 0,
        matches: 0,
    }),
};

#[derive(Default)]
pub struct Counts {
    pub checks: u64,
    pub matches: u64,
}

pub fn set_enabled(enabled: bool) {
    METRICS.set_enabled(enabled);
}

pub fn take() -> Counts {
    METRICS.take()
}

pub(crate) fn record(matched: bool) {
    METRICS.record(matched);
}

impl Metrics {
    fn set_enabled(&self, enabled: bool) {
        let mut counts = self.counts.lock().unwrap_or_else(|e| e.into_inner());
        self.enabled.store(enabled, Ordering::Relaxed);
        *counts = Counts::default();
    }

    fn take(&self) -> Counts {
        std::mem::take(&mut *self.counts.lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn record(&self, matched: bool) {
        if self.enabled.load(Ordering::Relaxed) {
            let mut counts = self.counts.lock().unwrap_or_else(|e| e.into_inner());
            if self.enabled.load(Ordering::Relaxed) {
                counts.checks += 1;
                counts.matches += u64::from(matched);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_only_within_a_consent_period() {
        let metrics = Metrics::default();
        metrics.set_enabled(false);
        metrics.record(true);
        assert_eq!(metrics.take().checks, 0);
        metrics.set_enabled(true);
        metrics.record(false);
        metrics.record(true);
        let counts = metrics.take();
        assert_eq!((counts.checks, counts.matches), (2, 1));
        assert_eq!(metrics.take().checks, 0);
        metrics.record(true);
        metrics.set_enabled(false);
        assert_eq!(metrics.take().checks, 0);
    }
}
