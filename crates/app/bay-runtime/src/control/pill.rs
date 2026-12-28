//! State machine for the floating Control Pill, which shows that a command or agent is controlling Bay.
//!
//! Reading commands never show the pill; page-driving connections and mutating commands do.
//! Once shown, the pill lingers for `PILL_LINGER_SECS` after the last active connection ends
//! so rapid bursts display one steady indicator without flickering.

use std::collections::{BTreeMap, BTreeSet};

use super::caller::{CallerInfo, CallerKind};

pub const PILL_LINGER_SECS: f64 = 3.0;
const DEFAULT_CALLER_LABEL: &str = "The bay command";

/// Renderable snapshot of the Control Pill when visible.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PillDisplay {
    /// Who controls Bay, when the connection said so.
    pub caller: Option<CallerInfo>,
    /// The whole sentence, for the tooltip and assistive technology.
    pub label: String,
}

/// Display-only attribution. A native session is always keyed by the server's connection ID.
#[derive(Debug, Default)]
pub struct NativeSession {
    pub caller: Option<CallerInfo>,
    pub tabs: BTreeSet<String>,
}

/// Pure state machine driving Control Pill visibility and caller attribution.
#[derive(Debug, Default)]
pub struct ControlPillState {
    /// Active native control socket connections that triggered the pill.
    native_active: BTreeMap<u64, NativeSession>,
    /// Active Chromium DevTools control connections reported by `nn_cli_control`.
    devtools_connections: u64,
    current_native: Option<u64>,
    /// Most recent attributed caller.
    last_caller: Option<CallerInfo>,
    /// Epoch seconds until which the pill lingers after activity ends.
    linger_until: Option<f64>,
    /// The user hid the pill: it stays hidden until control is turned off and on again.
    dismissed: bool,
}

impl ControlPillState {
    /// Records pill-worthy activity on a native control socket connection.
    pub fn note_native_activity(
        &mut self,
        connection_id: u64,
        caller: Option<CallerInfo>,
        now: f64,
    ) {
        let session = self.native_active.entry(connection_id).or_default();
        session.caller.clone_from(&caller);
        self.linger_until = Some(now + PILL_LINGER_SECS);
        self.current_native = Some(connection_id);
        self.last_caller = caller;
    }

    /// Updates the caller label without forcing the pill visible unless `active` is true.
    pub fn set_caller(&mut self, connection_id: u64, caller: CallerInfo, active: bool, now: f64) {
        if active || self.native_active.contains_key(&connection_id) {
            self.note_native_activity(connection_id, Some(caller), now);
        }
    }

    /// Marks a native control connection as closed; starts the linger window if none remain.
    pub fn note_native_disconnect(&mut self, connection_id: u64, now: f64) {
        if self.native_active.remove(&connection_id).is_none() {
            return;
        }
        if self.current_native == Some(connection_id) {
            let next = self.native_active.last_key_value();
            self.current_native = next.map(|(&id, _)| id);
            self.last_caller = next.and_then(|(_, session)| session.caller.clone());
        }
        if self.active_count() == 0 {
            self.linger_until = Some(now + PILL_LINGER_SECS);
        }
    }

    pub fn sessions(&self) -> &BTreeMap<u64, NativeSession> {
        &self.native_active
    }

    pub fn devtools_count(&self) -> u64 {
        self.devtools_connections
    }

    /// Remember only successful, public targets, never names from a request.
    pub fn note_tabs(
        &mut self,
        id: u64,
        tabs: impl IntoIterator<Item = String>,
        b: &bay_state::Browser,
    ) {
        if let Some(session) = self.native_active.get_mut(&id) {
            session.tabs.extend(tabs);
            session.tabs.retain(|id| {
                b.tabs
                    .get(id)
                    .is_some_and(|tab| super::is_public_tab(b, tab))
            });
        }
    }

    /// Mirrors Chromium DevTools connection count from `nn_cli_control`.
    pub fn note_devtools_connections(&mut self, connections: u64, now: f64) {
        let prev = self.devtools_connections;
        self.devtools_connections = connections;
        if connections > 0 || (prev > 0 && self.active_count() == 0) {
            self.linger_until = Some(now + PILL_LINGER_SECS);
        }
    }

    /// Names the program behind a DevTools connection, which may say so before the count of them arrives.
    pub fn note_devtools_caller(&mut self, caller: CallerInfo, now: f64) {
        self.current_native = None;
        self.last_caller = Some(caller);
        self.linger_until = Some(now + PILL_LINGER_SECS);
    }

    /// The kind of program that controls Bay, for telemetry.
    pub fn caller_kind(&self) -> Option<CallerKind> {
        self.last_caller.as_ref().map(|caller| caller.kind)
    }

    /// Hides the pill without turning control off.
    pub fn dismiss(&mut self) {
        self.dismissed = true;
    }

    /// Immediately clears all state when the user clicks Stop or turns control off.
    pub fn stop(&mut self) {
        *self = Self::default();
    }

    /// Clears expired linger state and returns the pill display if currently visible.
    pub fn display(&mut self, now: f64) -> Option<PillDisplay> {
        if !self.controlling(now) {
            self.linger_until = None;
            self.last_caller = None;
            return None;
        }
        if self.dismissed {
            return None;
        }
        let name = self
            .last_caller
            .as_ref()
            .map_or(DEFAULT_CALLER_LABEL, |c| c.name.as_str());
        Some(PillDisplay {
            label: format!("{name} is controlling Bay"),
            caller: self.last_caller.clone(),
        })
    }

    /// Whether anything controls Bay now, or did a moment ago.
    pub fn controlling(&self, now: f64) -> bool {
        self.active_count() > 0 || self.linger_until.is_some_and(|until| now < until)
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
}
