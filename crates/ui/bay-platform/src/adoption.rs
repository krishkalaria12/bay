//! Store changes for pages Chrome already owns. No navigation is replayed here.
use bay_state::{
    Browser, JsNumber,
    model::BrowserWindow,
    store::{CreateWindow, DEFAULT_SPACE_ID, LinkDestination, NewTab, normalize_link_destination},
};
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub struct Offer<'a> {
    pub id: &'a str,
    pub url: &'a str,
    pub profile: &'a str,
    pub private: bool,
    pub source: Option<&'a str>,
    pub source_offer: Option<&'a str>,
    pub source_window: Option<&'a str>,
    pub disposition: &'a str,
    pub frame: Option<[f64; 4]>,
    pub size: Option<[f64; 2]>,
    /// A page of the window Chrome opens by itself as Bay starts.
    pub launch: bool,
}

/// Chrome's own new tab page. Bay draws its own for a tab with no address.
fn is_new_tab_page(url: &str) -> bool {
    url.split_once("://").is_some_and(|(scheme, rest)| {
        matches!(scheme, "chrome" | "bay")
            && matches!(rest.trim_end_matches('/'), "newtab" | "new-tab-page")
    })
}

/// The frontmost of Bay's main windows on the engine profile that `wanted` accepts.
fn main_window(
    b: &Browser,
    profile: &str,
    wanted: impl Fn(&BrowserWindow) -> bool,
) -> Option<String> {
    b.ui.focus_order
        .iter()
        .find(|id| {
            b.windows.get(*id).is_some_and(|w| {
                !w.incognito
                    && !w.is_small()
                    && b.engine_profile_ref(&w.space_id) == profile
                    && wanted(w)
            })
        })
        .cloned()
}

/// Whether Settings sends links from other apps to a window of their own.
fn links_open_windows(b: &Browser) -> bool {
    b.settings
        .value("externalLinkDefault")
        .and_then(normalize_link_destination)
        == Some(LinkDestination::NewWindow)
}

/// Accepts the token into the exact source context, or a new matching window. False: the page isn't wanted.
pub fn accept(b: &mut Browser, offer: Offer<'_>) -> bool {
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
        .or_else(|| {
            let first = offer.source_offer?;
            b.windows
                .values()
                .find(|w| w.first_offer.as_deref() == Some(first))
        })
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
                    // Without an opener, inserting each page at the top reverses the strip.
                    index: (source.is_none() && offer.source_offer.is_some())
                        .then(|| b.list_ids(&b.window_list_key(window)).len()),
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
    let frame = offer
        .frame
        .filter(|f| f.iter().all(|v| v.is_finite()) && f[2] > 0. && f[3] > 0.)
        .map(|f| f.map(JsNumber));
    let size = offer
        .size
        .filter(|s| s.iter().all(|v| v.is_finite()) && s[0] > 0. && s[1] > 0.)
        .map(|s| s.map(JsNumber));
    // Started without an address, Chrome opens a window with its new tab page. As Bay starts, Bay has opened its own
    // windows already; saved as a tab, the page would come back at each launch beside another. Started again while
    // running, Bay opens a window of its own.
    let blank = offer.disposition == "window" && is_new_tab_page(offer.url);
    if blank && offer.launch && !offer.private {
        // HoldShow still names this released page as the source of every sibling. Reuse a
        // matching Bay window once. Without one, the first sibling opens the destination.
        if let Some(id) = main_window(b, offer.profile, |w| w.first_offer.is_none()) {
            b.windows[&id].first_offer = Some(offer.id.into());
        }
        return false;
    }
    // A link that starts Bay opens as a tab in the window Bay brought back. In a window of its own, it would be saved
    // and come back beside one more at each launch.
    if offer.launch
        && offer.disposition == "window"
        && !offer.private
        && !links_open_windows(b)
        && let Some(id) = main_window(b, offer.profile, |_| true)
    {
        let tab = NewTab {
            url: Some(offer.url.into()),
            adopt_id: Some(offer.id.into()),
            ..Default::default()
        };
        let accepted = b.new_tab(&id, tab).is_some();
        b.set_focused_window(&id);
        return accepted;
    }
    let id = b.create_window(CreateWindow {
        space_id: space,
        incognito: offer.private,
        private_context: window
            .as_ref()
            .filter(|_| offer.private)
            .map(|w| w.space_id.clone()),
        url: (!blank).then(|| offer.url.into()),
        adopt_id: (!blank).then(|| offer.id.into()),
        frame,
        size,
        background: offer.disposition == "background",
        ..Default::default()
    });
    b.windows[&id].first_offer = Some(offer.source_offer.unwrap_or(offer.id).into());
    !blank
}

/// A private tab whose live page still belongs to its previous window.
#[derive(Clone, Debug)]
pub struct PrivateMove {
    pub tab: String,
    pub source: String,
    pub has_page: bool,
}

/// Destination creation failed before any page mounted. Restore the source
/// placement; the broker still owns the original contents and transfer key.
pub fn restore(b: &mut Browser, target: &str, moves: &[PrivateMove]) {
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
pub struct PendingOffers(std::collections::HashMap<String, String>);

impl PendingOffers {
    pub fn track(&mut self, b: &Browser, offer: &str) {
        if let Some(tab) = b
            .tabs
            .values()
            .find(|t| t.adopt_id.as_deref() == Some(offer))
        {
            self.0.insert(tab.id.clone(), offer.into());
        }
    }

    pub fn contains(&self, tab: &str) -> bool {
        self.0.contains_key(tab)
    }

    pub fn mounted(&mut self, tab: &str) {
        self.0.remove(tab);
    }

    pub fn reject(&mut self, b: &mut Browser, tab: &str) -> Option<String> {
        let token = self.0.remove(tab)?;
        // An offer that never mounted is not a recently closed navigation.
        b.discard_tab(tab);
        Some(token)
    }

    pub fn failed_window(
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
        // Every failed opening must leave the planner and store settled, including
        // ordinary windows without offers. Closing keeps regular tabs unloaded.
        windows.closed(b, window, false);
        tokens
    }

    /// A user can close a provisional tab before its queued mount reply arrives.
    pub fn removed(&mut self, b: &Browser) -> Vec<String> {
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

/// Bounded per-window recovery budget after GPU or compositor detach.
#[derive(Default)]
pub struct RendererRecovery {
    attempts: HashMap<String, (Instant, u8)>,
}

impl RendererRecovery {
    const WINDOW: Duration = Duration::from_secs(30);
    const MAX_ATTEMPTS: u8 = 3;

    pub fn allow(&mut self, window_id: &str, now: Instant) -> bool {
        let entry = self
            .attempts
            .entry(window_id.to_owned())
            .or_insert((now, 0));
        if now.saturating_duration_since(entry.0) >= Self::WINDOW {
            *entry = (now, 1);
            return true;
        }
        if entry.1 >= Self::MAX_ATTEMPTS {
            return false;
        }
        entry.1 += 1;
        true
    }

    pub fn forget(&mut self, window_id: &str) {
        self.attempts.remove(window_id);
    }
}
