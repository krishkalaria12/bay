//! What sits on a site's page and its address (components/site): Site Controls, the zoom bubble, the link preview
//! and the selection popover, and each tab's part in them (`SiteTabs`): which popover is open, what the engine said
//! of the site, and the page's selection and held link, dropped when the tab goes to another page.

pub mod address;
pub mod avatar;
pub mod controls;
pub mod developer;
pub mod hover_card;
pub mod link_preview;
pub mod selection;
pub mod zoom;

use std::collections::HashMap;

use serde_json::Value;

use bay_engine_api::calls::SiteSettings;
use controls::{Blocker, SecurityInfo};
use selection::{LinkHeld, PageSelection, SHOW_DELAY_MS, parse};

/// The popover a tab's address opens (pageState's popover).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Popover {
    SiteControls,
    Zoom,
}

/// A held link's preview: the link and, once its page answered, its summary.
#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    pub link: LinkHeld,
    pub summary: Option<link_preview::Summary>,
    /// Which request it is: an answer for an older one is dropped.
    pub generation: u64,
}

/// One tab's site chrome.
#[derive(Clone, Debug, Default)]
pub struct TabSite {
    pub popover: Option<Popover>,
    /// Site Controls shows its details (Zoom and Site Settings).
    pub details_open: bool,
    pub repair_open: bool,
    /// Engine response for this opening of Site Controls. None until supported.
    pub blocking_repair: Option<bool>,
    /// A temporary Boost pause belongs to one tab and follows it only on the same site.
    pub paused_boost_host: Option<String>,
    pub certificate_open: bool,
    /// Copy Clean Link was pressed: its tile says so until this time (ms).
    pub copied_until: f64,
    /// What Clear Cookies and Data did.
    pub cleared: Option<String>,
    pub security: Option<SecurityInfo>,
    /// The site's settings, and the origin they're of.
    pub settings: Option<(String, SiteSettings)>,
    pub blocker: Option<Blocker>,
    /// The page's selection, and since when (ms); it shows after a moment.
    selection: Option<(PageSelection, f64)>,
    shown_selection: Option<PageSelection>,
    /// Share Quote is making the selection's card: its button waits.
    pub quoting: bool,
    pub preview: Option<Preview>,
    /// The page it's about (its address without the fragment).
    page: Option<String>,
}

impl TabSite {
    /// A pause can always be ended. Starting one requires both the engine's
    /// support and active site protection.
    pub fn blocking_repair_action(&self) -> Option<bool> {
        self.blocking_repair
            .filter(|paused| *paused || self.blocker.is_some_and(|b| b.enabled && !b.allowed))
    }

    /// The selection the popover shows now.
    pub fn shown_selection(&self) -> Option<&PageSelection> {
        self.shown_selection.as_ref()
    }

    /// The site's settings, when they're of `origin`.
    pub fn settings_of(&self, origin: &str) -> Option<&SiteSettings> {
        self.settings
            .as_ref()
            .filter(|(o, _)| o == origin)
            .map(|(_, s)| s)
    }

    /// Whether Copy Clean Link's tile says Copied.
    pub fn copied(&self, now: f64) -> bool {
        now < self.copied_until
    }
}

/// What a page event asks of the app, past what `SiteTabs` keeps.
#[derive(Clone, Debug, PartialEq)]
pub enum Reaction {
    None,
    /// The tab's state changed: redraw.
    Redraw,
    /// A selection waits to show: redraw after this long (ms).
    RedrawAfter(f64),
    /// A link is held: fetch its preview (the generation to answer with).
    FetchPreview {
        url: String,
        generation: u64,
    },
}

/// Every tab's site chrome.
#[derive(Default)]
pub struct SiteTabs {
    tabs: HashMap<String, TabSite>,
    generation: u64,
}

fn page_key(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}

impl SiteTabs {
    pub fn get(&self, tab_id: &str) -> Option<&TabSite> {
        self.tabs.get(tab_id)
    }

    pub fn tab(&mut self, tab_id: &str) -> &mut TabSite {
        self.tabs.entry(tab_id.to_owned()).or_default()
    }

    /// Opens `popover`, or closes it when it's the one open (setPopover's toggles); whether it's open now.
    pub fn toggle(&mut self, tab_id: &str, popover: Popover) -> bool {
        let tab = self.tab(tab_id);
        let open = tab.popover != Some(popover);
        tab.popover = open.then_some(popover);
        if open && popover == Popover::SiteControls {
            tab.details_open = false;
            tab.repair_open = false;
            tab.blocking_repair = None;
            tab.certificate_open = false;
            tab.cleared = None;
        }
        open
    }

    pub fn close(&mut self, tab_id: &str) -> bool {
        self.tabs
            .get_mut(tab_id)
            .is_some_and(|t| t.popover.take().is_some())
    }

    /// Forgets the tabs `keep` refuses (they closed).
    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        self.tabs.retain(|id, _| keep(id));
    }

    /// Promotes selections that have waited long enough; whether one did.
    pub fn tick(&mut self, now: f64) -> bool {
        let mut changed = false;
        for tab in self.tabs.values_mut() {
            if let Some((selection, since)) = &tab.selection
                && now - since >= SHOW_DELAY_MS
                && tab.shown_selection.as_ref() != Some(selection)
            {
                tab.shown_selection = Some(selection.clone());
                changed = true;
            }
        }
        changed
    }

    pub fn clear_selection(&mut self, tab_id: &str) {
        if let Some(t) = self.tabs.get_mut(tab_id) {
            t.selection = None;
            t.shown_selection = None;
        }
    }

    /// Share Quote is over: the bar goes once the card is copied, and stays to try again when it wasn't.
    pub fn quoted(&mut self, tab_id: &str, copied: bool) {
        if let Some(t) = self.tabs.get_mut(tab_id) {
            t.quoting = false;
        }
        if copied {
            self.clear_selection(tab_id);
        }
    }

    pub fn clear_preview(&mut self, tab_id: &str) {
        if let Some(t) = self.tabs.get_mut(tab_id) {
            t.preview = None;
        }
    }

    /// The preview's page answered: its summary, unless a newer preview or none is shown now.
    pub fn preview_answered(
        &mut self,
        tab_id: &str,
        generation: u64,
        summary: link_preview::Summary,
    ) -> bool {
        match self.tabs.get_mut(tab_id).and_then(|t| t.preview.as_mut()) {
            Some(p) if p.generation == generation => {
                p.summary = Some(summary);
                true
            }
            _ => false,
        }
    }

    /// A page event of the tab's (its name and payload), at `now` (ms).
    pub fn page_event(&mut self, tab_id: &str, name: &str, payload: &Value, now: f64) -> Reaction {
        match name {
            "navigation" => {
                let url = payload
                    .get("url")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let tab = self.tab(tab_id);
                let key = page_key(url).to_owned();
                if tab.page.as_deref() == Some(key.as_str()) {
                    return Reaction::None;
                }
                if tab.page.is_none() {
                    tab.page = Some(key);
                    return Reaction::None;
                }
                // Another page: what was about the last one goes (TabPageCard's navigated).
                *tab = TabSite {
                    page: Some(key),
                    paused_boost_host: tab
                        .paused_boost_host
                        .take()
                        .filter(|host| controls::boost_site(url).as_ref() == Some(host)),
                    security: tab.security.take(),
                    ..Default::default()
                };
                Reaction::Redraw
            }
            "peekLink" => {
                self.clear_preview(tab_id);
                Reaction::Redraw
            }
            "security" => {
                self.tab(tab_id).security = SecurityInfo::parse(payload);
                Reaction::Redraw
            }
            "pageMessage" => {
                let data = payload.get("data").unwrap_or(&Value::Null);
                match payload.get("kind").and_then(Value::as_str) {
                    Some("selection") => self.selection(tab_id, parse(data), now),
                    Some("linkPreview") => self.held_link(tab_id, parse(data)),
                    _ => Reaction::None,
                }
            }
            _ => Reaction::None,
        }
    }

    fn selection(&mut self, tab_id: &str, selection: Option<PageSelection>, now: f64) -> Reaction {
        let tab = self.tab(tab_id);
        match selection {
            Some(s) => {
                tab.selection = Some((s, now));
                Reaction::RedrawAfter(SHOW_DELAY_MS)
            }
            None => {
                let had = tab.selection.take().is_some() | tab.shown_selection.take().is_some();
                if had {
                    Reaction::Redraw
                } else {
                    Reaction::None
                }
            }
        }
    }

    fn held_link(&mut self, tab_id: &str, link: Option<LinkHeld>) -> Reaction {
        let Some(link) = link else {
            self.clear_preview(tab_id);
            return Reaction::Redraw;
        };
        self.generation += 1;
        let generation = self.generation;
        let url = link.url.clone();
        self.tab(tab_id).preview = Some(Preview {
            link,
            summary: None,
            generation,
        });
        Reaction::FetchPreview { url, generation }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn selection(text: &str) -> Value {
        json!({"kind": "selection", "data": {"text": text, "rect": {"x": 10, "y": 100, "width": 50, "height": 14}}})
    }

    #[test]
    fn blocking_repair_needs_engine_support_and_active_protection() {
        let mut site = TabSite {
            blocker: Some(Blocker {
                enabled: true,
                allowed: false,
            }),
            ..Default::default()
        };
        assert_eq!(site.blocking_repair_action(), None);
        site.blocking_repair = Some(false);
        assert_eq!(site.blocking_repair_action(), Some(false));
        for blocker in [
            None,
            Some(Blocker {
                enabled: false,
                allowed: false,
            }),
            Some(Blocker {
                enabled: true,
                allowed: true,
            }),
        ] {
            site.blocker = blocker;
            assert_eq!(site.blocking_repair_action(), None);
        }
        site.blocking_repair = Some(true);
        assert_eq!(site.blocking_repair_action(), Some(true));
    }

    #[test]
    fn blocking_repair_status_is_read_again_for_each_tab_and_document() {
        let mut tabs = SiteTabs::default();
        let visit = |tabs: &mut SiteTabs, id: &str, url: &str| {
            tabs.page_event(id, "navigation", &json!({"url": url}), 0.);
        };
        let url = "https://example.com/";
        visit(&mut tabs, "one", url);
        tabs.tab("one").blocking_repair = Some(true);
        for id in ["two", "other-space", "private"] {
            visit(&mut tabs, id, url);
            assert_eq!(tabs.tab(id).blocking_repair, None);
        }
        assert_eq!(tabs.tab("one").blocking_repair, Some(true));
        visit(&mut tabs, "one", "https://elsewhere.test/");
        visit(&mut tabs, "one", url);
        assert_eq!(tabs.tab("one").blocking_repair, None);
        tabs.tab("one").blocking_repair = Some(true);
        tabs.toggle("one", Popover::SiteControls);
        assert_eq!(tabs.tab("one").blocking_repair, None);
        tabs.tab("one").blocking_repair = Some(true);
        tabs.retain(|id| id != "one");
        assert_eq!(tabs.tab("one").blocking_repair, None);
        assert_eq!(SiteTabs::default().tab("one").blocking_repair, None);
    }

    #[test]
    fn repair_pause_follows_only_its_site_and_tab() {
        let mut tabs = SiteTabs::default();
        let visit = |tabs: &mut SiteTabs, url: &str| {
            tabs.page_event("one", "navigation", &json!({"url": url}), 0.);
        };
        visit(&mut tabs, "https://www.example.com/");
        tabs.tab("one").paused_boost_host = Some("example.com".into());
        tabs.tab("one").repair_open = true;
        visit(&mut tabs, "https://example.com/next");
        assert!(!tabs.tab("one").repair_open);
        assert_eq!(
            tabs.tab("one").paused_boost_host.as_deref(),
            Some("example.com")
        );
        assert!(tabs.tab("two").paused_boost_host.is_none());
        visit(&mut tabs, "https://example.com.other.test/");
        visit(&mut tabs, "https://example.com/");
        assert!(tabs.tab("one").paused_boost_host.is_none());
    }

    #[test]
    fn popovers_toggle_one_at_a_time() {
        let mut s = SiteTabs::default();
        assert!(s.toggle("t", Popover::SiteControls));
        s.tab("t").details_open = true;
        assert!(!s.toggle("t", Popover::SiteControls));
        assert!(s.toggle("t", Popover::SiteControls));
        assert!(
            !s.get("t").unwrap().details_open,
            "it opens on its first view"
        );
        assert!(s.toggle("t", Popover::Zoom));
        assert_eq!(s.get("t").and_then(|t| t.popover), Some(Popover::Zoom));
        assert!(s.close("t"));
        assert!(!s.close("t"));
        assert_eq!(s.get("t").and_then(|t| t.popover), None);
    }

    #[test]
    fn a_selection_shows_after_a_moment_and_goes_at_once() {
        let mut s = SiteTabs::default();
        assert_eq!(
            s.page_event("t", "pageMessage", &selection("hello"), 1000.),
            Reaction::RedrawAfter(SHOW_DELAY_MS)
        );
        assert!(!s.tick(1100.));
        assert_eq!(s.get("t").unwrap().shown_selection(), None);
        assert!(s.tick(1150.));
        assert_eq!(s.get("t").unwrap().shown_selection().unwrap().text, "hello");
        // A new selection keeps the old bar until it has waited too.
        s.page_event("t", "pageMessage", &selection("world"), 2000.);
        assert_eq!(s.get("t").unwrap().shown_selection().unwrap().text, "hello");
        s.tick(2200.);
        assert_eq!(s.get("t").unwrap().shown_selection().unwrap().text, "world");
        let cleared = json!({"kind": "selection", "data": null});
        assert_eq!(
            s.page_event("t", "pageMessage", &cleared, 2300.),
            Reaction::Redraw
        );
        assert_eq!(s.get("t").unwrap().shown_selection(), None);
    }

    #[test]
    fn the_bar_goes_once_its_quote_is_copied() {
        let mut s = SiteTabs::default();
        s.page_event("t", "pageMessage", &selection("hello"), 0.);
        s.tick(200.);
        s.tab("t").quoting = true;
        s.quoted("t", false);
        assert!(!s.get("t").unwrap().quoting);
        assert!(s.get("t").unwrap().shown_selection().is_some());
        s.quoted("t", true);
        assert_eq!(s.get("t").unwrap().shown_selection(), None);
        s.quoted("gone", true);
    }

    #[test]
    fn a_held_link_is_previewed_and_old_answers_are_dropped() {
        let mut s = SiteTabs::default();
        let held = |url: &str| json!({"kind": "linkPreview", "data": {"url": url, "rect": {"x": 0, "y": 0, "width": 10, "height": 10}}});
        let Reaction::FetchPreview {
            generation: first, ..
        } = s.page_event("t", "pageMessage", &held("https://a.test/"), 0.)
        else {
            panic!("no fetch");
        };
        let Reaction::FetchPreview {
            url,
            generation: second,
        } = s.page_event("t", "pageMessage", &held("https://b.test/"), 0.)
        else {
            panic!("no fetch");
        };
        assert_eq!(url, "https://b.test/");
        let summary = link_preview::Summary::note;
        assert!(!s.preview_answered("t", first, summary("old")));
        assert!(s.preview_answered("t", second, summary("new")));
        let preview = s.get("t").unwrap().preview.clone().unwrap();
        assert_eq!(preview.summary, Some(summary("new")));
        s.clear_preview("t");
        assert!(!s.preview_answered("t", second, summary("late")));
    }

    #[test]
    fn another_page_drops_what_was_about_the_last() {
        let mut s = SiteTabs::default();
        let nav = |url: &str| json!({"url": url});
        assert_eq!(
            s.page_event("t", "navigation", &nav("https://a.test/x"), 0.),
            Reaction::None
        );
        s.page_event("t", "pageMessage", &selection("hi"), 0.);
        s.tick(500.);
        s.toggle("t", Popover::SiteControls);
        s.page_event("t", "security", &json!({"level": "secure"}), 0.);
        // The same page (a fragment) keeps it all.
        assert_eq!(
            s.page_event("t", "navigation", &nav("https://a.test/x#y"), 0.),
            Reaction::None
        );
        assert_eq!(
            s.get("t").and_then(|t| t.popover),
            Some(Popover::SiteControls)
        );
        assert_eq!(
            s.page_event("t", "navigation", &nav("https://b.test/"), 0.),
            Reaction::Redraw
        );
        let t = s.get("t").unwrap();
        assert_eq!(t.popover, None);
        assert_eq!(t.shown_selection(), None);
        assert!(t.security.is_some(), "the engine reports each page's own");
    }

    #[test]
    fn settings_belong_to_their_origin() {
        let mut s = SiteTabs::default();
        s.tab("t").settings = Some(("https://a.test".into(), SiteSettings::default()));
        assert!(s.get("t").unwrap().settings_of("https://a.test").is_some());
        assert!(s.get("t").unwrap().settings_of("https://b.test").is_none());
        s.tab("t").copied_until = 100.;
        assert!(s.get("t").unwrap().copied(50.));
        assert!(!s.get("t").unwrap().copied(100.));
    }
}
