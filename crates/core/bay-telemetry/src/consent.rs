use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Saved {
    pub version: u32,
    pub sharing: bool,
    pub epoch: u64,
    pub decided_at: Option<f64>,
    pub ask_done_at: Option<f64>,
    pub install_id: Option<String>,
    pub crash_cursor: f64,
    pub last_version: Option<String>,
    pub last_build: Option<String>,
    pub last_launch_at: Option<f64>,
    pub last_quit_at: Option<f64>,
    pub session_id: Option<String>,
    pub session_open: bool,
    pub settings_day: Option<String>,
    pub watch_report: Option<String>,
    pub watch_started_at: Option<f64>,
    pub watch_until: Option<f64>,
    pub sharing_until: Option<f64>,
    pub watch_counted_ms: f64,
    pub watch_checked_at: Option<f64>,
    pub watch_ended_notice: bool,
}

impl Saved {
    pub fn previous_session(&self) -> &'static str {
        if self.session_open {
            "unclean"
        } else if self.last_quit_at.is_some() {
            "clean"
        } else {
            "none"
        }
    }

    pub(crate) fn clear_watch(&mut self) {
        self.watch_report = None;
        self.watch_until = None;
        self.watch_started_at = None;
        self.watch_checked_at = None;
        self.sharing_until = None;
        self.watch_counted_ms = 0.;
    }
}

/// The scope distinguishes simultaneous clients, even when they read the same document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Consent {
    pub epoch: u64,
    pub(crate) scope: u64,
}

/// A delayed callback must present both its original permit and the current one.
/// A stale callback never replaces or drains the current period's counters.
#[derive(Default)]
pub struct PeriodTally<T>(Option<(Consent, T)>);

impl<T: Default> PeriodTally<T> {
    pub fn update(
        &mut self,
        origin: Consent,
        current: Option<Consent>,
        update: impl FnOnce(&mut T),
    ) {
        if current != Some(origin) {
            return;
        }
        if self.0.as_ref().is_none_or(|(period, _)| *period != origin) {
            self.0 = Some((origin, T::default()));
        }
        if let Some((_, tally)) = self.0.as_mut() {
            update(tally);
        }
    }
    pub fn take(&mut self, current: Option<Consent>) -> T {
        self.0
            .take()
            .filter(|(period, _)| Some(*period) == current)
            .map(|(_, value)| value)
            .unwrap_or_default()
    }
}
