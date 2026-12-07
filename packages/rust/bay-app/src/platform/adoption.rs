//! Store changes for pages Chrome already owns. No navigation is replayed here.
use bay_state::{
    Browser,
    store::{CreateWindow, DEFAULT_SPACE_ID, NewTab},
};

pub(crate) struct Offer<'a> {
    pub id: &'a str,
    pub url: &'a str,
    pub profile: &'a str,
    pub private: bool,
    pub source: Option<&'a str>,
    pub source_offer: Option<&'a str>,
    pub source_window: Option<&'a str>,
    pub disposition: &'a str,
}

/// Accepts the token into the exact source context, or a new matching window.
pub(crate) fn accept(b: &mut Browser, offer: Offer<'_>) -> bool {
    if b.tabs
        .values()
        .any(|t| t.adopt_id.as_deref() == Some(offer.id))
    {
        return true;
    }
    let source = offer
        .source
        .and_then(|id| b.tabs.get(id))
        .or_else(|| {
            offer
                .source_offer
                .and_then(|id| b.tabs.values().find(|t| t.adopt_id.as_deref() == Some(id)))
        })
        .cloned()
        .filter(|t| {
            b.windows
                .get(&t.window_id)
                .is_some_and(|w| w.incognito == offer.private)
        })
        .filter(|t| offer.private || b.engine_profile(&t.space_id) == offer.profile);
    let window = source
        .as_ref()
        .map(|t| t.window_id.as_str())
        .or(offer.source_window)
        .and_then(|id| b.windows.get(id))
        .filter(|w| w.incognito == offer.private)
        .filter(|w| offer.private || b.engine_profile(&w.space_id) == offer.profile)
        .cloned();
    if let Some(window) = &window
        && matches!(offer.disposition, "foreground" | "background")
    {
        return b
            .new_tab(
                &window.id,
                NewTab {
                    url: Some(offer.url.into()),
                    adopt_id: Some(offer.id.into()),
                    opener_id: source.as_ref().map(|t| t.id.clone()),
                    space_id: Some(window.space_id.clone()),
                    background: offer.disposition == "background",
                    ..Default::default()
                },
            )
            .is_some();
    }
    let space = if offer.private {
        None
    } else {
        let matching = b
            .spaces
            .values()
            .find(|s| b.engine_profile(&s.id) == offer.profile)
            .map(|s| s.id.clone());
        Some(matching.unwrap_or_else(|| {
            let id = b.create_space(offer.profile, None, None, None, None);
            if let Some(space) = b.spaces.get_mut(&id) {
                space.profile_id = Some(
                    if offer.profile.is_empty() {
                        DEFAULT_SPACE_ID
                    } else {
                        offer.profile
                    }
                    .into(),
                );
            }
            id
        }))
    };
    b.create_window(CreateWindow {
        space_id: space,
        incognito: offer.private,
        private_context: window
            .as_ref()
            .filter(|_| offer.private)
            .map(|w| w.space_id.clone()),
        url: Some(offer.url.into()),
        adopt_id: Some(offer.id.into()),
        background: offer.disposition == "background",
        ..Default::default()
    });
    true
}

/// A private tab whose live page still belongs to its previous window.
#[derive(Clone, Debug)]
pub(crate) struct PrivateMove {
    pub tab: String,
    pub source: String,
    pub has_page: bool,
}

/// Destination creation failed before any page mounted. Restore the source
/// placement; the broker still owns the original contents and transfer key.
pub(crate) fn restore(b: &mut Browser, target: &str, moves: &[PrivateMove]) {
    for moved in moves {
        let Some(source) = b
            .windows
            .get(&moved.source)
            .filter(|w| w.incognito)
            .cloned()
        else {
            continue;
        };
        let Some(tab) = b.tabs.get_mut(&moved.tab).filter(|t| t.window_id == target) else {
            continue;
        };
        tab.window_id.clone_from(&source.id);
        tab.space_id.clone_from(&source.space_id);
        let list = b.tab_lists.entry(source.space_id.clone()).or_default();
        if !list.contains(&moved.tab) {
            list.push(moved.tab.clone());
        }
        if let Some(list) = b
            .windows
            .get(target)
            .and_then(|w| b.tab_lists.get_mut(&w.space_id))
        {
            list.retain(|id| id != &moved.tab);
        }
        if let Some(window) = b.windows.get_mut(&source.id) {
            window
                .active_tab_ids
                .insert(source.space_id, moved.tab.clone());
        }
        b.set_focused_window(&source.id);
    }
    // Only the restored destination is removed. Unrelated later changes survive.
    if !moves.is_empty() && !b.tabs.values().any(|t| t.window_id == target) {
        b.close_window(target);
    }
}

/// External pages remain provisional until their native mount succeeds.
#[derive(Default)]
pub(crate) struct PendingOffers(std::collections::HashMap<String, String>);

impl PendingOffers {
    pub(crate) fn track(&mut self, b: &Browser, offer: &str) {
        if let Some(tab) = b
            .tabs
            .values()
            .find(|t| t.adopt_id.as_deref() == Some(offer))
        {
            self.0.insert(tab.id.clone(), offer.into());
        }
    }

    pub(crate) fn contains(&self, tab: &str) -> bool {
        self.0.contains_key(tab)
    }

    pub(crate) fn mounted(&mut self, tab: &str) {
        self.0.remove(tab);
    }

    pub(crate) fn reject(&mut self, b: &mut Browser, tab: &str) -> Option<String> {
        let token = self.0.remove(tab)?;
        // An offer that never mounted is not a recently closed navigation.
        b.discard_tab(tab);
        Some(token)
    }

    pub(crate) fn failed_window(
        &mut self,
        b: &mut Browser,
        windows: &mut bay_runtime::Windows,
        window: &str,
        moves: &[PrivateMove],
    ) -> Vec<String> {
        // A matching private context can make an external popup resemble a transfer.
        // Only pre-existing pages may roll back into their source window.
        let transfers: Vec<_> = moves
            .iter()
            .filter(|m| !self.contains(&m.tab))
            .cloned()
            .collect();
        restore(b, window, &transfers);
        let tabs: Vec<_> = b
            .tabs
            .values()
            .filter(|t| t.window_id == window && self.contains(&t.id))
            .map(|t| t.id.clone())
            .collect();
        let tokens: Vec<_> = tabs.iter().filter_map(|tab| self.reject(b, tab)).collect();
        if !tokens.is_empty() || !b.windows.contains_key(window) {
            windows.closed(b, window, false);
        }
        tokens
    }

    /// A user can close a provisional tab before its queued mount reply arrives.
    pub(crate) fn removed(&mut self, b: &Browser) -> Vec<String> {
        let mut tokens = Vec::new();
        self.0.retain(|tab, token| {
            if b.tabs
                .get(tab)
                .is_some_and(|t| t.adopt_id.as_deref() == Some(token.as_str()))
            {
                true
            } else {
                tokens.push(token.clone());
                false
            }
        });
        tokens
    }
}
