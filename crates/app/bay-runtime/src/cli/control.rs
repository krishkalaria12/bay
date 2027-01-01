//! The terminal control (components/cli automationService.ts startCli, driverControl.ts): whether the engine serves the
//! bay command, following the setting, and the tab its commands act on, following the window in use. The engine makes
//! the server, its token and BayControl.json, and keeps every connection to web page tabs (nn_cli_control.cc,
//! nn_cli_token_policy.cc).

use bay_engine_api::calls::CliControl;
use bay_state::Browser;
use bay_state::store::CHROMIUM;
use serde_json::Value;

use crate::PageFacts;

/// What the engine's server does now (CliControlStatus).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ControlStatus {
    /// "off", "starting", "on" or "external" (started by a debugging switch).
    pub state: String,
    pub connections: u64,
    pub generation: Option<u64>,
    /// Why it's off when it was asked for.
    pub reason: Option<String>,
}

impl ControlStatus {
    /// None when the engine's payload isn't a status.
    pub fn parse(payload: &Value) -> Option<Self> {
        let state = payload.get("state")?.as_str()?;
        if !["off", "starting", "on", "external"].contains(&state) {
            return None;
        }
        Some(Self {
            state: state.to_owned(),
            connections: payload
                .get("connections")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            generation: payload.get("generation").and_then(Value::as_u64),
            reason: payload
                .get("reason")
                .and_then(Value::as_str)
                .filter(|r| !r.is_empty())
                .map(str::to_owned),
        })
    }

    /// An answer to a call: an error is the server off, saying why.
    fn answered(answer: &Value) -> Self {
        Self::parse(answer).unwrap_or_else(|| Self {
            state: "off".to_owned(),
            reason: Some(
                answer
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("The engine didn’t answer.")
                    .to_owned(),
            ),
            ..Default::default()
        })
    }

    fn serving(&self) -> bool {
        self.state == "on" || self.state == "starting"
    }
}

/// A call of nn_cli_control to make: its arguments, and the request its answer belongs to.
#[derive(Clone, PartialEq)]
pub struct Ask {
    pub request: u64,
    pub args: CliControl,
}

/// The server as the app last heard of it, and what it was last told.
#[derive(Debug, Default)]
pub struct Control {
    pub server: Option<ControlStatus>,
    /// The setting as last asked for, and the latest request: the answer that settles last is the one that counts.
    asked: Option<bool>,
    request: u64,
    in_flight: usize,
    generation: u64,
    /// The active tab last sent: None when it isn't known to the engine.
    sent: Option<Option<i32>>,
}

impl Control {
    /// Shell changes matter while serving or when the setting needs applying.
    /// Server status changes arrive independently through the engine.
    pub fn needs_shell_updates(&self, on: bool) -> bool {
        on || self.asked != Some(false) || self.server.as_ref().is_some_and(ControlStatus::serving)
    }

    /// Follows the setting. The first time, a setting that's off only asks how the server is.
    pub fn follow(&mut self, on: bool) -> Option<Ask> {
        if self.asked == Some(on) {
            return None;
        }
        let first = self.asked.replace(on).is_none();
        self.request += 1;
        self.in_flight += 1;
        let args = if first && !on {
            CliControl::default()
        } else if cfg!(target_os = "macos") && on {
            // An older engine ignores this field. Never send it the old
            // enable command, which would publish a reusable token on disk.
            CliControl {
                approved_control: Some(true),
                ..Default::default()
            }
        } else {
            CliControl {
                on: Some(on),
                ..Default::default()
            }
        };
        Some(Ask {
            request: self.request,
            args,
        })
    }

    /// The answer to `request`: true when the setting must go off (the engine refused to serve, and says why).
    pub fn answered(&mut self, request: u64, answer: &Value, setting_on: bool) -> bool {
        self.in_flight = self.in_flight.saturating_sub(1);
        let mut status = ControlStatus::answered(answer);
        if cfg!(target_os = "macos")
            && self.asked == Some(true)
            && status.state == "off"
            && status.reason.is_none()
        {
            status.reason = Some("Update Bay’s engine to use approved terminal clients.".into());
        }
        request == self.request && self.apply(status, true) && self.refused(setting_on)
    }

    /// The server's own report ("cliControl"): true when the setting must go off.
    pub fn reported(&mut self, payload: &Value, setting_on: bool) -> bool {
        let Some(status) = ControlStatus::parse(payload) else {
            return false;
        };
        let settled = self.in_flight == 0;
        self.apply(status, settled) && self.refused(setting_on)
    }

    /// Takes a status unless it's older than the last; whether it may change the setting.
    fn apply(&mut self, status: ControlStatus, settles: bool) -> bool {
        let generation = status.generation.unwrap_or(self.generation);
        if generation < self.generation {
            return false;
        }
        if generation > self.generation {
            self.sent = None;
        }
        self.generation = generation;
        self.server = Some(status);
        settles
    }

    fn refused(&self, setting_on: bool) -> bool {
        setting_on
            && self
                .server
                .as_ref()
                .is_some_and(|s| s.state == "off" && s.reason.is_some())
    }

    /// The active tab to tell the engine, when the server runs and it changed (pushActive): nn_cli_control's arguments.
    pub fn push_active(&mut self, active: Option<i32>) -> Option<CliControl> {
        if !self.server.as_ref().is_some_and(ControlStatus::serving) {
            self.sent = None;
            return None;
        }
        if self.sent == Some(active) {
            return None;
        }
        self.sent = Some(active);
        Some(CliControl {
            active: Some(active.unwrap_or(-1)),
            ..Default::default()
        })
    }

    /// The engine didn't take the active tab: the next push tries again.
    pub fn push_failed(&mut self) {
        self.sent = None;
    }
}

/// Chrome's id of the tab the bay command's `tab` is: the shown pane of the window in use, or the Peek over it, once its
/// Chromium page exists (shownCliTab).
pub fn shown_cli_tab<'a>(b: &Browser, facts: &dyn Fn(&str) -> &'a PageFacts) -> Option<i32> {
    let window_id =
        b.ui.focused_window_id
            .as_deref()
            .filter(|id| b.windows.contains_key(*id))?;
    let id = match b.shown_peek(window_id) {
        Some(peek) => peek.tab_id.as_str(),
        None => b.active_tab_id_ref(window_id, None)?,
    };
    let tab = b.tabs.get(id)?;
    let scheme = tab.url.split_once(':')?.0.to_ascii_lowercase();
    let web = ["http", "https", "about", "data", "blob"].contains(&scheme.as_str());
    let has_page = tab.navigation.is_some() || tab.adopt_id.is_some();
    if !web || !has_page || tab.new_tab_history.is_some() || b.tab_engine_str(id) != CHROMIUM {
        return None;
    }
    i32::try_from(facts(id).chrome_tab)
        .ok()
        .filter(|tab| *tab > 0)
}

/// The control's row in Settings (describeCliControl).
pub fn describe_control(server: Option<&ControlStatus>) -> String {
    let Some(server) = server else {
        return OFF.to_owned();
    };
    if let Some(reason) = &server.reason {
        return reason.clone();
    }
    match (server.state.as_str(), server.connections) {
        ("starting", _) => "Starting terminal control…".to_owned(),
        ("external", _) => "This development instance uses an explicit debugging port.".to_owned(),
        ("on", 1) => "1 command is connected.".to_owned(),
        ("on", n) if n > 0 => format!("{n} commands are connected."),
        _ => OFF.to_owned(),
    }
}

#[cfg(target_os = "macos")]
const OFF: &str =
    "Pair clients below. Turning this off disconnects all clients and forgets their keys.";
#[cfg(not(target_os = "macos"))]
const OFF: &str = "Any program you run can use your open pages, install userscripts and use plugins without asking. Turning this off disconnects them.";
