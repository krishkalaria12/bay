//! General's update controls and the optional pending-update row (General.tsx, NewMenu.tsx).

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct State {
    pub available: bool,
    pub configured: bool,
    pub automatic_checks: bool,
    pub automatic_downloads: bool,
    pub can_check: bool,
    pub session_in_progress: bool,
    pub last_check: Option<f64>,
    pub version: String,
    pub channel: String,
    pub pending: Option<Pending>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Pending {
    pub version: String,
    pub ready: bool,
    pub downloading: bool,
}

impl State {
    pub fn channel_enabled(&self) -> bool {
        self.configured
            && !self.session_in_progress
            && !self.pending.as_ref().is_some_and(|p| p.ready)
    }

    pub fn check_enabled(&self) -> bool {
        !self.configured || (self.can_check && !self.session_in_progress)
    }

    pub fn downloads_enabled(&self) -> bool {
        self.configured && self.automatic_checks
    }
}

#[derive(Clone, Debug)]
pub enum Action {
    Check,
    InstallPending,
    AutomaticChecks(bool),
    AutomaticDownloads(bool),
    Channel(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unconfigured_available_build_can_explain_check_now() {
        let state = State {
            available: true,
            ..State::default()
        };
        assert!(state.check_enabled());
        assert!(!state.channel_enabled());
        assert!(!state.downloads_enabled());
    }

    #[test]
    fn an_active_session_disables_check_and_channel() {
        let state = State {
            configured: true,
            can_check: true,
            session_in_progress: true,
            ..State::default()
        };
        assert!(!state.check_enabled());
        assert!(!state.channel_enabled());
    }

    #[test]
    fn a_ready_pending_update_locks_the_channel() {
        let state = State {
            configured: true,
            pending: Some(Pending {
                ready: true,
                ..Pending::default()
            }),
            ..State::default()
        };
        assert!(!state.channel_enabled());
    }

    #[test]
    fn downloads_need_automatic_checks() {
        let mut state = State {
            configured: true,
            ..State::default()
        };
        assert!(!state.downloads_enabled());
        state.automatic_checks = true;
        assert!(state.downloads_enabled());
    }
}
