//! Screen share picker requests and shared tab bars.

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

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DisplayRequest {
    pub id: String,
    pub origin: String,
    pub audio: bool,
    pub sources: Vec<DisplaySource>,
    pub cancelled: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PendingRequest {
    pub request: DisplayRequest,
    pub page_url: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub tab_id: String,
    pub request_id: String,
    pub source_id: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabShare {
    pub captured_tab_id: String,
    pub origin: String,
    pub dismissed: HashSet<String>,
}

#[derive(Default)]
pub struct Shares {
    pub requests: HashMap<String, PendingRequest>,
    pub sources: HashMap<String, Vec<DisplaySource>>,
    pub selected: HashMap<String, String>,
    pub tab_shares: IndexMap<String, TabShare>,
}

pub const TAB_CHOICE: &str = "tab:";

impl Shares {
    pub fn request_of(&self, tab_id: &str) -> Option<&DisplayRequest> {
        self.requests.get(tab_id).map(|p| &p.request)
    }

    pub fn chosen(&self, tab_id: &str, offers_tab: impl FnOnce(&str) -> bool) -> Option<String> {
        let choice = self.selected.get(tab_id)?;
        let offered = match choice.strip_prefix(TAB_CHOICE) {
            Some(tab) => offers_tab(tab),
            None => self
                .sources
                .get(tab_id)
                .is_some_and(|s| s.iter().any(|src| src.id == *choice)),
        };
        offered.then(|| choice.clone())
    }

    pub fn take(&mut self, tab_id: &str, request_id: &str) -> bool {
        if self.request_of(tab_id).is_none_or(|r| r.id != request_id) {
            return false;
        }
        self.requests.remove(tab_id);
        self.sources.remove(tab_id);
        self.selected.remove(tab_id);
        true
    }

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
        self.sources
            .insert(tab_id.to_owned(), request.sources.clone());
        self.selected.remove(tab_id);
        self.requests
            .insert(
                tab_id.to_owned(),
                PendingRequest {
                    request,
                    page_url: page_url.to_owned(),
                },
            )
            .map(|old| Answer {
                tab_id: tab_id.to_owned(),
                request_id: old.request.id,
                source_id: None,
            })
    }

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

    pub fn share_tab(
        &mut self,
        tab_id: &str,
        request_id: &str,
        shared_tab_id: &str,
        source: Option<String>,
    ) -> Option<Answer> {
        let origin = self.request_of(tab_id)?.origin.clone();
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

    pub fn navigated(&mut self, tab_id: &str, url: &str) -> Option<Answer> {
        let pending = self.requests.get(tab_id)?;
        if page_key(url) == page_key(&pending.page_url) {
            return None;
        }
        let id = pending.request.id.clone();
        self.answer(tab_id, &id, None)
    }

    pub fn refreshed(&mut self, tab_id: &str, request_id: &str, sources: Vec<DisplaySource>) {
        if self.request_of(tab_id).is_some_and(|r| r.id == request_id) {
            self.sources.insert(tab_id.to_owned(), sources);
        }
    }

    pub fn shared_instead(&mut self, capturer: &str, tab_id: &str) {
        if let Some(share) = self.tab_shares.get_mut(capturer) {
            share.captured_tab_id = tab_id.to_owned();
            share.dismissed.clear();
        }
    }

    pub fn dismiss(&mut self, capturer: &str, tab_id: &str) {
        if let Some(share) = self.tab_shares.get_mut(capturer) {
            share.dismissed.insert(tab_id.to_owned());
        }
    }

    pub fn ended(&mut self, capturer: &str, still_capturing: bool) {
        if !still_capturing {
            self.tab_shares.shift_remove(capturer);
        }
    }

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
            .filter(|(id, _)| {
                capturing(id)
                    && b.tabs
                        .get(*id)
                        .is_some_and(|owner| b.engine_profile(&owner.space_id) == profile)
            })
            .find(|(_, share)| !share.dismissed.contains(tab_id))
            .map(|(id, share)| (id.clone(), share))
    }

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
                "id": p.request.id, "origin": p.request.origin, "audio": p.request.audio,
                "pageUrl": p.page_url, "sources": self.sources.get(tab).map_or(0, Vec::len),
                "selected": self.selected.get(tab),
            }))).collect::<serde_json::Map<_, _>>(),
            "tabShares": self.tab_shares.iter().map(|(c, s)| (c.clone(), json!({
                "capturedTabId": s.captured_tab_id, "origin": s.origin, "dismissed": s.dismissed,
            }))).collect::<serde_json::Map<_, _>>(),
        })
    }
}

pub fn shareable_url(url: &str) -> bool {
    url.starts_with("http:") || url.starts_with("https:") || url.starts_with("file:")
}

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

pub fn picker_note(audio: bool, tab_chosen: bool) -> &'static str {
    match (audio, tab_chosen) {
        (false, _) => "The site will see what you choose.",
        (true, true) => "The site will see and hear the tab you choose.",
        (true, false) => "The site will see what you choose. Only tabs share their audio.",
    }
}

pub fn origin_host(origin: &str) -> String {
    match url_host(origin) {
        h if h.is_empty() => origin.to_owned(),
        h => h,
    }
}

#[cfg(test)]
mod tests {
    use super::super::state::tests::{browser, tab};
    use super::*;

    fn req(id: &str) -> DisplayRequest {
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
    fn request_lifecycle_cancel_navigation_and_selection() {
        let mut s = Shares::default();
        assert_eq!(s.request("t", req("one"), "https://meet.example/a"), None);
        s.selected.insert("t".into(), "screen:1".into());
        assert_eq!(s.chosen("t", |_| false).as_deref(), Some("screen:1"));
        s.refreshed("t", "one", Vec::new());
        assert_eq!(s.chosen("t", |_| true), None);
        s.selected.insert("t".into(), "tab:docs".into());
        assert_eq!(
            s.chosen("t", |id| id == "docs").as_deref(),
            Some("tab:docs")
        );
        assert_eq!(s.chosen("t", |_| false), None);

        let replaced = s
            .request("t", req("two"), "https://meet.example/room#a")
            .unwrap();
        assert_eq!(
            (replaced.request_id.as_str(), replaced.source_id),
            ("one", None)
        );
        assert_eq!(s.answer("t", "one", Some("screen:1".into())), None);
        s.request(
            "t",
            DisplayRequest {
                cancelled: true,
                ..req("one")
            },
            "https://meet.example/",
        );
        assert_eq!(s.request_of("t").map(|r| r.id.as_str()), Some("two"));
        assert_eq!(s.navigated("t", "https://meet.example/room#b"), None);
        assert_eq!(
            s.navigated("t", "https://other.example/")
                .unwrap()
                .request_id,
            "two"
        );
        assert_eq!(s.answer("t", "two", None), None);
    }

    #[test]
    fn tab_share_bar_and_shareable_tabs() {
        let (mut b, w) = browser();
        let capturer = b.active_tab_id(&w, None).unwrap();
        let shared = tab(&mut b, &w, "https://docs.example/");
        let third = tab(&mut b, &w, "https://news.example/");
        let mut s = Shares::default();
        s.request(&capturer, req("one"), "https://a.com/");
        assert_eq!(
            s.share_tab(&capturer, "one", &shared, Some("capture:1".into()))
                .unwrap()
                .source_id
                .as_deref(),
            Some("capture:1")
        );
        let bar = |s: &Shares, t: &str| {
            s.share_for(&b, t, |id| id == capturer)
                .map(|(c, sh)| (c, sh.captured_tab_id.clone()))
        };
        assert_eq!(bar(&s, &shared), Some((capturer.clone(), shared.clone())));
        assert_eq!(bar(&s, &third), Some((capturer.clone(), shared.clone())));
        s.dismiss(&capturer, &third);
        assert_eq!(bar(&s, &third), None);
        s.shared_instead(&capturer, &third);
        assert_eq!(bar(&s, &third), Some((capturer.clone(), third.clone())));
        s.ended(&capturer, false);
        assert!(s.tab_shares.is_empty());

        b.tabs.get_mut(&shared).unwrap().last_active_at.0 = 1.;
        b.tabs.get_mut(&third).unwrap().last_active_at.0 = 2.;
        assert_eq!(
            shareable_tabs(&b, &capturer, |_| true),
            [third, shared, capturer]
        );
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
