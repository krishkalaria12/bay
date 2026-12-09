use std::collections::VecDeque;

const SAMPLES: usize = 32;
const EPSILON: f64 = 1e-4;

/// Predicts which display refresh a Core Animation commit reaches, from when
/// earlier frames were committed and when they reached the display.
///
/// Refreshes fall on a grid anchored at the last presentation time. The
/// shortest commit-to-presentation time seen recently is taken as the
/// display's latency, so a commit at `t` shows at the first refresh at or
/// after `t` plus that latency. Times are host-time seconds.
#[derive(Debug, Default)]
pub struct VsyncClock {
    anchor: Option<f64>,
    latencies: VecDeque<f64>,
}

impl VsyncClock {
    /// Records that a frame committed at `committed` reached the display at
    /// `presented`.
    pub fn observe(&mut self, committed: f64, presented: f64) {
        let latency = presented - committed;
        if !latency.is_finite() || latency <= 0.0 {
            return;
        }
        self.anchor = Some(presented);
        if self.latencies.len() == SAMPLES {
            self.latencies.pop_front();
        }
        self.latencies.push_back(latency);
    }

    fn latency(&self) -> Option<f64> {
        self.latencies.iter().copied().reduce(f64::min)
    }

    /// The refresh a commit at `committed` reaches, once any frame has been
    /// observed.
    pub fn display_time(&self, committed: f64, refresh_interval: f64) -> Option<f64> {
        let anchor = self.anchor?;
        let earliest = committed + self.latency()?;
        let refreshes = ((earliest - anchor) / refresh_interval - EPSILON).ceil();
        Some(anchor + refreshes * refresh_interval)
    }

    /// The earliest commit time that reaches a later refresh than `committed`.
    pub fn next_refresh_commit(&self, committed: f64, refresh_interval: f64) -> Option<f64> {
        let shown = self.display_time(committed, refresh_interval)?;
        Some(shown + refresh_interval * EPSILON * 2.0 - self.latency()?)
    }
}

