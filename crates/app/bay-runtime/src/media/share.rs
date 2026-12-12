//! A page's request to share a screen (service.ts requestDisplayMedia, SharePicker.tsx) and the tabs shared with a page
//! (ShareBar.tsx). A request is answered once: a replaced one is answered with nothing, one the page took back or
//! moved on from is never answered with a choice, and a choice made for an old request goes nowhere.

use std::collections::{HashMap, HashSet};

use bay_state::Browser;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::capture::{page_key, url_host};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    #[default]
    Screen,
    Window,
}

/// A screen or another app's window the picker offers (DisplayMediaSource).
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DisplaySource {
    pub id: String,
    pub kind: SourceKind,
    pub name: String,
    pub app: Option<String>,
    pub pid: Option<i64>,
    pub width: f64,
    pub height: f64,
}

/// The page's getDisplayMedia (DisplayMediaRequest): the engine's id, the page's origin and the screens on offer.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DisplayRequest {
    pub id: String,
    pub origin: String,
    pub audio: bool,
    pub sources: Vec<DisplaySource>,
    pub cancelled: bool,
}

/// A request waiting on the picker, and the page it was made on.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingRequest {
    pub request: DisplayRequest,
    pub page_url: String,
}

/// What the engine is told: the tab's request, and the source chosen (None: nothing shared).
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub tab_id: String,
    pub request_id: String,
    pub source_id: Option<String>,
}

/// A tab shared with the page of `capturer` (TabShare): the tabs that closed its bar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabShare {
    pub captured_tab_id: String,
    pub origin: String,
    pub dismissed: HashSet<String>,
}

#[derive(Default)]
pub struct Shares {
    /// The request each tab's picker shows.
    pub requests: HashMap<String, PendingRequest>,
    /// The sources each open picker lists, kept fresh while it shows.
    pub sources: HashMap<String, Vec<DisplaySource>>,
    /// The picker's choice, by tab ("tab:<id>" for a tab).
    pub selected: HashMap<String, String>,
    /// The tabs shared, by the tab whose page captures them, in the order they started.
    pub tab_shares: IndexMap<String, TabShare>,
}

/// A picker's choice of a tab, as its id ("tab:<id>").
pub const TAB_CHOICE: &str = "tab:";

impl Shares {
    pub fn request_of(&self, tab_id: &str) -> Option<&DisplayRequest> {
        self.requests.get(tab_id).map(|p| &p.request)
    }

    /// A picker selection remains valid only while its tab or display is still offered.
    pub fn chosen(&self, tab_id: &str, offers_tab: impl FnOnce(&str) -> bool) -> Option<String> {
        let choice = self.selected.get(tab_id)?;
        let offered = match choice.strip_prefix(TAB_CHOICE) {
            Some(tab) => offers_tab(tab),
            None => self
                .sources
                .get(tab_id)
                .is_some_and(|sources| sources.iter().any(|source| source.id == *choice)),
        };
        offered.then(|| choice.clone())
    }

    /// The request is taken off the list before it's answered: a second choice finds nothing to answer.
    pub fn take(&mut self, tab_id: &str, request_id: &str) -> bool {
        if self.request_of(tab_id).is_none_or(|r| r.id != request_id) {
            return false;
        }
        self.requests.remove(tab_id);
        self.sources.remove(tab_id);
        self.selected.remove(tab_id);
        true
    }

    /// A page asks to share a screen: the picker shows it. The request the tab was already waiting on is answered with
    /// nothing; a request the page took back closes the picker, unanswered.
    pub fn request(
        &mut self,
        tab_id: &str,
        request: DisplayRequest,
        page_url: &str,
    ) -> Option<Answer> {
        if request.cancelled {
            self.take(tab_id, &request.id);
            return None;
        }
        let sources = request.sources.clone();
        let replaced = self.requests.insert(
            tab_id.to_owned(),
            PendingRequest {
                request,
                page_url: page_url.to_owned(),
            },
        );
        self.sources.insert(tab_id.to_owned(), sources);
        self.selected.remove(tab_id);
        replaced.map(|old| Answer {
            tab_id: tab_id.to_owned(),
            request_id: old.request.id,
            source_id: None,
        })
    }

    /// Answers the tab's request with a source, or with nothing. A request that is gone or replaced isn't answered.
    pub fn answer(
        &mut self,
        tab_id: &str,
        request_id: &str,
        source_id: Option<String>,
    ) -> Option<Answer> {
        self.take(tab_id, request_id).then(|| Answer {
            tab_id: tab_id.to_owned(),
            request_id: request_id.to_owned(),
            source_id,
        })
    }

    /// Shares another tab: `source` is its capture id, read just before (a renderer change replaces it). The answer
    /// is for the request that asked and no other; a shared tab gets its bar.
    pub fn share_tab(
        &mut self,
        tab_id: &str,
        request_id: &str,
        shared_tab_id: &str,
        source: Option<String>,
    ) -> Option<Answer> {
        let origin = self.request_of(tab_id).map(|r| r.origin.clone())?;
        let answer = self.answer(tab_id, request_id, source.clone())?;
        if source.is_some() {
            self.tab_shares.insert(
                tab_id.to_owned(),
                TabShare {
                    captured_tab_id: shared_tab_id.to_owned(),
                    origin,
                    dismissed: HashSet::new(),
                },
            );
        }
        Some(answer)
    }

    /// The tab's page moved on: the picker was for the page that asked.
    pub fn navigated(&mut self, tab_id: &str, url: &str) -> Option<Answer> {
        let pending = self.requests.get(tab_id)?;
        if page_key(url) == page_key(&pending.page_url) {
            return None;
        }
        let id = pending.request.id.clone();
        self.answer(tab_id, &id, None)
    }

    /// The new sources for an open picker; a list for a request that was answered meanwhile is dropped.
    pub fn refreshed(&mut self, tab_id: &str, request_id: &str, sources: Vec<DisplaySource>) {
        if self.request_of(tab_id).is_some_and(|r| r.id == request_id) {
            self.sources.insert(tab_id.to_owned(), sources);
        }
    }

    // MARK: The share bar

    /// The share moved to `tab_id` (the engine said it did): every tab shows its bar again.
    pub fn shared_instead(&mut self, capturer: &str, tab_id: &str) {
        if let Some(share) = self.tab_shares.get_mut(capturer) {
            share.captured_tab_id = tab_id.to_owned();
            share.dismissed.clear();
        }
    }

    /// Dismiss: this tab stops showing the share's bar.
    pub fn dismiss(&mut self, capturer: &str, tab_id: &str) {
        if let Some(share) = self.tab_shares.get_mut(capturer) {
            share.dismissed.insert(tab_id.to_owned());
        }
    }

    /// The capture stayed off past SHARE_END_MS: the share is over.
    pub fn ended(&mut self, capturer: &str, still_capturing: bool) {
        if !still_capturing {
            self.tab_shares.shift_remove(capturer);
        }
    }

    /// The share a tab shows a bar for (useShareFor): the first, among the tabs capturing a screen in its profile,
    /// that this tab hasn't dismissed. Only a web page can be shared.
    pub fn share_for(
        &self,
        b: &Browser,
        tab_id: &str,
        capturing: impl Fn(&str) -> bool,
    ) -> Option<(String, &TabShare)> {
        let tab = b.tabs.get(tab_id).filter(|t| shareable_url(&t.url))?;
        let profile = b.engine_profile(&tab.space_id);
        self.tab_shares
            .iter()
            .filter(|(id, _)| capturing(id))
            .filter(|(id, _)| {
                b.tabs
                    .get(*id)
                    .is_some_and(|owner| b.engine_profile(&owner.space_id) == profile)
            })
            .find(|(_, share)| !share.dismissed.contains(tab_id))
            .map(|(id, share)| (id.clone(), share))
    }

    /// The tab's page went: its request and the share it captured go, unanswered.
    pub fn page_gone(&mut self, tab_id: &str) {
        self.forget_gone(&|id| id != tab_id);
    }

    pub fn forget_gone(&mut self, exists: &impl Fn(&str) -> bool) {
        self.requests.retain(|id, _| exists(id));
        self.sources.retain(|id, _| exists(id));
        self.selected.retain(|id, _| exists(id));
        self.tab_shares.retain(|id, _| exists(id));
    }

    pub fn describe(&self) -> Value {
        json!({
            "requests": self.requests.iter().map(|(tab, p)| (tab.clone(), json!({
                "id": p.request.id, "origin": p.request.origin, "audio": p.request.audio, "pageUrl": p.page_url,
                "sources": self.sources.get(tab).map_or(0, Vec::len), "selected": self.selected.get(tab),
            }))).collect::<serde_json::Map<_, _>>(),
            "tabShares": self.tab_shares.iter().map(|(c, s)| (c.clone(), json!({
                "capturedTabId": s.captured_tab_id, "origin": s.origin, "dismissed": s.dismissed,
            }))).collect::<serde_json::Map<_, _>>(),
        })
    }
}

/// A page a share can show: the web, or a file.
pub fn shareable_url(url: &str) -> bool {
    url.starts_with("http:") || url.starts_with("https:") || url.starts_with("file:")
}

/// The tabs the picker offers (shareableTabs): those with a page in the asking tab's profile, the most recent first
/// and the asking tab last.
pub fn shareable_tabs(b: &Browser, tab_id: &str, has_page: impl Fn(&str) -> bool) -> Vec<String> {
    let Some(tab) = b.tabs.get(tab_id) else {
        return Vec::new();
    };
    let profile = b.engine_profile(&tab.space_id);
    let mut tabs: Vec<_> = b
        .tabs
        .values()
        .filter(|t| {
            has_page(&t.id) && b.engine_profile(&t.space_id) == profile && shareable_url(&t.url)
        })
        .collect();
    tabs.sort_by(|a, c| {
        (a.id == tab_id)
            .cmp(&(c.id == tab_id))
            .then(c.last_active_at.0.total_cmp(&a.last_active_at.0))
    });
    tabs.into_iter().map(|t| t.id.clone()).collect()
}

/// The picker's line under its title.
pub fn picker_note(audio: bool, tab_chosen: bool) -> &'static str {
    if !audio {
        "The site will see what you choose."
    } else if tab_chosen {
        "The site will see and hear the tab you choose."
    } else {
        "The site will see what you choose. Only tabs share their audio."
    }
}

/// An origin's host and port for the picker's title ("Share your screen with meet.example:8443").
pub fn origin_host(origin: &str) -> String {
    match url_host(origin) {
        host if host.is_empty() => origin.to_owned(),
        host => host,
    }
}

#[cfg(test)]
mod tests {
    use super::super::state::tests::{browser, tab};
    use super::*;

    fn request(id: &str) -> DisplayRequest {
        DisplayRequest {
            id: id.into(),
            origin: "https://meet.example".into(),
            sources: vec![DisplaySource {
                id: "screen:1".into(),
                name: "Built-in Display".into(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn a_picker_cannot_confirm_a_source_no_longer_on_offer() {
        let mut shares = Shares::default();
        shares.request("t", request("one"), "https://meet.example/");
        shares.selected.insert("t".into(), "screen:1".into());
        assert_eq!(shares.chosen("t", |_| false).as_deref(), Some("screen:1"));
        shares.refreshed("t", "one", Vec::new());
        assert_eq!(shares.chosen("t", |_| true), None);

        shares.selected.insert("t".into(), "tab:docs".into());
        assert_eq!(
            shares.chosen("t", |id| id == "docs").as_deref(),
            Some("tab:docs")
        );
        assert_eq!(shares.chosen("t", |_| false), None);
        shares.request("t", request("two"), "https://meet.example/");
        assert_eq!(shares.chosen("t", |_| true), None);
    }

    #[test]
    fn a_request_is_answered_once_and_a_replaced_one_with_nothing() {
        let mut s = Shares::default();
        assert_eq!(
            s.request("t", request("one"), "https://meet.example/a"),
            None
        );
        let replaced = s.request("t", request("two"), "https://meet.example/a");
        assert_eq!(
            replaced.map(|a| (a.request_id, a.source_id)),
            Some(("one".into(), None))
        );
        assert_eq!(
            s.answer("t", "one", Some("screen:1".into())),
            None,
            "the old request is gone"
        );
        let answered = s.answer("t", "two", Some("screen:1".into())).unwrap();
        assert_eq!(answered.source_id.as_deref(), Some("screen:1"));
        assert_eq!(s.answer("t", "two", None), None, "answered once");
    }

    #[test]
    fn a_request_the_page_takes_back_closes_the_picker_unanswered() {
        let mut s = Shares::default();
        s.request("t", request("one"), "https://meet.example/");
        let cancel = DisplayRequest {
            cancelled: true,
            ..request("one")
        };
        assert_eq!(s.request("t", cancel, "https://meet.example/"), None);
        assert!(s.request_of("t").is_none());
        assert_eq!(
            s.share_tab("t", "one", "other", Some("capture".into())),
            None,
            "a tab chosen after cancel does not answer"
        );
        // A late cancellation of an older request leaves the newer one alone.
        s.request("t", request("two"), "https://meet.example/");
        s.request(
            "t",
            DisplayRequest {
                cancelled: true,
                ..request("one")
            },
            "https://meet.example/",
        );
        assert_eq!(s.request_of("t").map(|r| r.id.as_str()), Some("two"));
    }

    #[test]
    fn a_page_that_moves_on_cancels_its_request() {
        let mut s = Shares::default();
        s.request("t", request("one"), "https://meet.example/room#a");
        assert_eq!(
            s.navigated("t", "https://meet.example/room#b"),
            None,
            "the same page"
        );
        let answer = s.navigated("t", "https://other.example/").unwrap();
        assert_eq!(
            (answer.request_id.as_str(), answer.source_id),
            ("one", None)
        );
    }

    #[test]
    fn a_shared_tab_shows_its_bar_until_dismissed_and_moves_with_share_instead() {
        let (mut b, w) = browser();
        let capturer = b.active_tab_id(&w, None).unwrap();
        let shared = tab(&mut b, &w, "https://docs.example/");
        let third = tab(&mut b, &w, "https://news.example/");
        let mut s = Shares::default();
        s.request(&capturer, request("one"), "https://a.com/");
        let answer = s
            .share_tab(&capturer, "one", &shared, Some("capture:1".into()))
            .unwrap();
        assert_eq!(answer.source_id.as_deref(), Some("capture:1"));
        let capturing = |id: &str| id == capturer;
        let bar = |s: &Shares, t: &str| {
            s.share_for(&b, t, capturing)
                .map(|(c, sh)| (c, sh.captured_tab_id.clone()))
        };
        assert_eq!(bar(&s, &shared), Some((capturer.clone(), shared.clone())));
        assert_eq!(
            bar(&s, &third),
            Some((capturer.clone(), shared.clone())),
            "another tab offers Share This Tab Instead"
        );
        s.dismiss(&capturer, &third);
        assert_eq!(bar(&s, &third), None);
        s.shared_instead(&capturer, &third);
        assert_eq!(
            bar(&s, &third),
            Some((capturer.clone(), third.clone())),
            "a move shows every bar again"
        );
        assert!(
            s.share_for(&b, &third, |_| false).is_none(),
            "no capture, no bar"
        );
        s.ended(&capturer, false);
        assert!(s.tab_shares.is_empty());
    }

    #[test]
    fn the_picker_offers_the_profiles_pages_with_the_asking_tab_last() {
        let (mut b, w) = browser();
        let asking = b.active_tab_id(&w, None).unwrap();
        let older = tab(&mut b, &w, "https://older.example/");
        let newer = tab(&mut b, &w, "https://newer.example/");
        let asleep = tab(&mut b, &w, "https://asleep.example/");
        b.tabs.get_mut(&older).unwrap().last_active_at.0 = 1.;
        b.tabs.get_mut(&newer).unwrap().last_active_at.0 = 2.;
        let tabs = shareable_tabs(&b, &asking, |id| id != asleep);
        assert_eq!(tabs, [newer, older, asking]);
        assert_eq!(
            picker_note(true, true),
            "The site will see and hear the tab you choose."
        );
        assert_eq!(
            origin_host("https://meet.example:8443"),
            "meet.example:8443"
        );
    }
}
