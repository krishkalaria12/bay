//! A tap is a request to review a page. Only a fresh, unchanged choice can become a store action.
use super::phone::engine::{SyncDoc, space_profile, space_tabs};
use super::tab_search::{SyncedTabSource, grouped_tabs};
use super::widget::key;
use crate::store::{Action, BrowserData, model::create_tab};

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum HandoffChoice {
    SwitchLocal,
    FromStart,
    Resume,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct HandoffOffer {
    pub origin_id: String,
    pub space_id: String,
    pub source: SyncedTabSource,
    pub local_id: Option<String>,
    pub key: String,
    pub offline: bool,
    pub widget: bool,
}

impl HandoffOffer {
    pub(super) fn review(
        data: &BrowserData,
        doc: &SyncDoc,
        space: &str,
        device: &str,
        url: &str,
        now_ms: i64,
        reading: bool,
    ) -> Option<Self> {
        if data.private.showing || !data.spaces.iter().any(|s| s.id == space) {
            return None;
        }
        let profile = space_profile(doc, space)?;
        let peer = space_tabs(doc, space)
            .into_iter()
            .find(|d| d.device_id == device)?;
        let source = grouped_tabs(&[peer], now_ms, reading)
            .into_iter()
            .find(|tab| tab.url == url)?
            .sources
            .into_iter()
            .next()?;
        let local_id = data
            .tabs
            .iter()
            .filter(|t| !t.private && t.space_id == space && t.url == url)
            .max_by_key(|t| (t.id == data.active_tab_id, t.last_visit))
            .map(|t| t.id.clone());
        let group = key(&[&doc.device_id, space, profile, device]);
        Some(Self {
            origin_id: data.active_space_id.clone(),
            space_id: space.into(),
            source,
            local_id,
            key: key(&[&group, url]),
            offline: false,
            widget: false,
        })
    }

    pub(super) fn action(
        &self,
        current: &Self,
        choice: HandoffChoice,
        new_id: &str,
        now: i64,
    ) -> Option<Action> {
        // Last-seen and connectivity can change without invalidating the page. A newly opened local
        // match, a relinked profile or a different reading position must never silently change the choice.
        if self.key != current.key
            || self.origin_id != current.origin_id
            || self.local_id != current.local_id
        {
            return None;
        }
        match choice {
            HandoffChoice::SwitchLocal => Some(Action::ActivateTab {
                id: current.local_id.clone()?,
                now,
            }),
            HandoffChoice::Resume
                if current.source.percent == 0 || self.source.percent != current.source.percent =>
            {
                None
            }
            HandoffChoice::FromStart | HandoffChoice::Resume => Some(Action::NewTab {
                tab: create_tab(new_id, now, &current.source.url, false, &current.space_id),
                background: false,
            }),
        }
    }
}
