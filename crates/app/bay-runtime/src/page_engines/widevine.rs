//! The Linux component belongs to the whole browser. Only offer it from the
//! focused, non-private page. A page report alone never authorizes a download.

use bay_state::Browser;
use bay_state::store::is_incognito_space;

pub fn can_offer(browser: &Browser, tab_id: &str) -> bool {
    let Some(window) = browser.ui.focused_window_id.as_deref() else {
        return false;
    };
    browser.active_tab_id_ref(window, None) == Some(tab_id)
        && browser.windows.get(window).is_some_and(|w| !w.incognito)
        && browser
            .tabs
            .get(tab_id)
            .is_some_and(|t| !is_incognito_space(&t.space_id))
        && browser.shown_address(tab_id).starts_with("https://")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Missing,
    Installing,
    Restart,
    Active,
    External,
    Removing,
    Removed,
    Unavailable,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Check,
    Install,
    Restart,
    Remove,
}

impl Status {
    /// Registration runs asynchronously. A missing reply or an older host
    /// only allows another status check, never an implicit installation.
    pub fn action(self) -> Option<Action> {
        match self {
            Self::Unavailable => Some(Action::Check),
            Self::Missing | Self::Failed => Some(Action::Install),
            Self::Active => Some(Action::Remove),
            Self::Restart | Self::Removed => Some(Action::Restart),
            Self::Installing | Self::Removing | Self::External => None,
        }
    }

    pub fn from_host(value: Option<&str>) -> Self {
        match value {
            Some("missing") => Self::Missing,
            Some("restart") => Self::Restart,
            Some("active") => Self::Active,
            Some("external") => Self::External,
            Some("removed") => Self::Removed,
            Some("failed") => Self::Failed,
            _ => Self::Unavailable,
        }
    }

    /// The status can arrive late, e.g. when a tab reports stalled playback
    /// during a change started in Settings.
    pub fn busy(self) -> bool {
        matches!(self, Self::Installing | Self::Removing)
    }
}
