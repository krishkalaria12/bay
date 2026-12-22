//! State machine for the floating Control Pill ("<Caller> is controlling Bay · Stop").
//!
//! Reading commands never show the pill; page-driving connections and mutating commands do.
//! Once shown, the pill lingers for `PILL_LINGER_SECS` after the last active connection ends
//! so rapid bursts display one steady indicator without flickering.

use std::collections::HashSet;

use super::caller::CallerInfo;

pub const PILL_LINGER_SECS: f64 = 3.0;
const DEFAULT_CALLER_LABEL: &str = "The bay command";

/// Renderable snapshot of the Control Pill when visible.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PillDisplay {
    pub caller_name: String,
    pub label: String,
    pub compact_tooltip: String,
}

/// Pure state machine driving Control Pill visibility and caller attribution.
#[derive(Debug, Default)]
pub struct ControlPillState {
    /// Active native control socket connections that triggered the pill.
    native_active: HashSet<u64>,
    /// Active Chromium DevTools control connections reported by `nn_cli_control`.
    devtools_connections: u64,
    /// Most recent attributed caller while active or lingering.
    last_caller: Option<CallerInfo>,
    /// Epoch seconds until which the pill lingers after activity ends.
    linger_until: Option<f64>,
    /// Generation counter bumped whenever the pill transitions from hidden to shown.
    generation: u64,
    /// Generation the user explicitly hid via the close button (resets on next new burst).
    hidden_generation: Option<u64>,
}

impl ControlPillState {
    /// Records pill-worthy activity on a native control socket connection.
    pub fn note_native_activity(
        &mut self,
        connection_id: u64,
        caller: Option<CallerInfo>,
        now: f64,
    ) {
        let was_visible = self.is_active_or_lingering(now);
        self.native_active.insert(connection_id);
        self.linger_until = Some(now + PILL_LINGER_SECS);
        if let Some(caller) = caller {
            self.last_caller = Some(caller);
        }
        if !was_visible {
            self.generation += 1;
            self.hidden_generation = None;
        }
    }

    /// Updates the caller label without forcing the pill visible unless `active` is true.
    pub fn set_caller(&mut self, connection_id: u64, caller: CallerInfo, active: bool, now: f64) {
        self.last_caller = Some(caller.clone());
        if active {
            self.note_native_activity(connection_id, Some(caller), now);
        }
    }

    /// Marks a native control connection as closed; starts the linger window if none remain.
    pub fn note_native_disconnect(&mut self, connection_id: u64, now: f64) {
        if self.native_active.remove(&connection_id) && self.active_count() == 0 {
            self.linger_until = Some(now + PILL_LINGER_SECS);
        }
    }

    /// Mirrors Chromium DevTools connection count from `nn_cli_control`.
    pub fn note_devtools_connections(&mut self, connections: u64, now: f64) {
        let was_visible = self.is_active_or_lingering(now);
        let prev = self.devtools_connections;
        self.devtools_connections = connections;
        if connections > 0 {
            self.linger_until = Some(now + PILL_LINGER_SECS);
            if !was_visible {
                self.generation += 1;
                self.hidden_generation = None;
            }
        } else if prev > 0 && self.active_count() == 0 {
            self.linger_until = Some(now + PILL_LINGER_SECS);
        }
    }

    /// Hides the pill for the current burst without turning control off.
    pub fn dismiss(&mut self) {
        self.hidden_generation = Some(self.generation);
    }

    /// Immediately clears all state when the user clicks Stop or turns control off.
    pub fn stop(&mut self) {
        self.native_active.clear();
        self.devtools_connections = 0;
        self.last_caller = None;
        self.linger_until = None;
        self.hidden_generation = None;
    }

    /// Clears expired linger state and returns the pill display if currently visible.
    pub fn display(&mut self, now: f64) -> Option<PillDisplay> {
        if self.active_count() == 0 {
            match self.linger_until {
                Some(until) if now < until => {}
                _ => {
                    self.linger_until = None;
                    self.last_caller = None;
                    return None;
                }
            }
        }
        if self.hidden_generation == Some(self.generation) {
            return None;
        }
        let caller_name = self
            .last_caller
            .as_ref()
            .map(|c| c.name.as_str())
            .filter(|n| !n.is_empty())
            .unwrap_or(DEFAULT_CALLER_LABEL)
            .to_owned();
        let label = format!("{caller_name} is controlling Bay");
        Some(PillDisplay {
            compact_tooltip: label.clone(),
            caller_name,
            label,
        })
    }

    /// Remaining seconds until the linger timer expires (for scheduling one wakeup, no polling).
    pub fn linger_remaining(&self, now: f64) -> Option<f64> {
        if self.active_count() > 0 {
            return None;
        }
        self.linger_until
            .map(|until| (until - now).max(0.0))
            .filter(|left| *left > 0.0)
    }

    fn active_count(&self) -> u64 {
        self.native_active.len() as u64 + self.devtools_connections
    }

    fn is_active_or_lingering(&self, now: f64) -> bool {
        self.active_count() > 0 || self.linger_until.is_some_and(|until| now < until)
    }
}
