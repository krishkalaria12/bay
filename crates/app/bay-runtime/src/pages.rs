//! The tabs' web pages (components/window/TabPageCard.tsx, lib/tabNavigation.ts). A tab that wants a page has one
//! view of it, in the window that shows the tab; this side keeps which views exist and plans what changes them. A view
//! that goes while its tab keeps the page (the tab moved to another window, or its space to another of the same
//! profile) hands the page off: the engine parks it under the tab's id until the tab's next view takes it.
//!
//! Addresses cross here: the store names the app's pages `bay://`, the engine `chrome://` (bay-core's app URLs).

use std::collections::{HashMap, HashSet};

use bay_core::input::app_urls::{to_app_url, to_engine_url};
use bay_state::Browser;
use bay_state::store::{CreateWindow, LivePatch, NewTab, OpenPane, TabPatch};
use serde::Deserialize;
use serde_json::Value;

/// A page view to make.
#[derive(Clone, Debug, PartialEq)]
pub struct PageSpec {
    pub tab_id: String,
    pub window_id: String,
    pub profile: String,
    /// "chromium" or "webkit": the engine whose view it is.
    pub engine: String,
    /// What it loads first, as the engine names it.
    pub url: Option<String>,
    /// A page the engine already made, to adopt (a link opened in a new tab, a restored tab's).
    pub adopt_id: Option<String>,
    /// A link to another site comes back as a peek instead of navigating (store/peeks.ts).
    pub peek_links: bool,
    pub muted: bool,
    /// A neighbouring space's shown tab, kept painting only during a horizontal swipe.
    pub warm: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PageOp {
    /// The view goes. `hand_off`: its tab keeps the page, parked for its next view (prepareTransfer first).
    Remove {
        tab_id: String,
        window_id: String,
        hand_off: bool,
    },
    Create(PageSpec),
    Load {
        tab_id: String,
        url: String,
        user_initiated: bool,
    },
    SetMuted {
        tab_id: String,
        muted: bool,
    },
    SetPeekLinks {
        tab_id: String,
        peek_links: bool,
    },
    SetWarm {
        tab_id: String,
        warm: bool,
    },
    /// The tab no longer wants the page it handed off: the parked page closes (releaseTransfer).
    Release {
        tab_id: String,
    },
}

/// One inline recovery action for a single document. A later error (including a
/// certificate failure) invalidates even an in-flight operating system answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NetworkSignIn {
    #[default]
    None,
    Checking,
    Required,
}

/// What a page says of itself that the store doesn't keep (components/window/pageState.ts): shown by its pane.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageFacts {
    /// The link under the pointer.
    pub status: String,
    /// The page's own full screen (a video's).
    pub fullscreen: bool,
    pub crashed: bool,
    pub browser_id: i64,
    /// Chrome's own id of its tab, for the bay command (crate::cli); 0 until its page exists, and while it sleeps.
    pub chrome_tab: i64,
    /// It was a new tab's when it was first shown: a download it starts leaves it blank, not closed.
    pub was_new_tab: bool,
    /// The page stopped answering: "Page Unresponsive" shows over it.
    pub unresponsive: bool,
    /// The content blocker stopped this page (its address): "Bay blocked this page" shows over it.
    pub blocked_page: Option<String>,
    pub network_sign_in: NetworkSignIn,
    /// A committed HTTP 403. Only the person can choose to retry it or change engines.
    pub forbidden_url: Option<String>,
    /// Requests the content blocker stopped on the page.
    pub blocked_count: u32,
    /// It was opened from a New Tab page: Back past its first page shows that New Tab page again (historyMenu.ts).
    pub back_to_new_tab: bool,
    /// A link moved the tab to its site's engine: Back reopens this page (its engine, its address) in that one.
    pub engine_back: Option<(String, String)>,
    /// "Play <host> in WebKit?": the page's protected video stalled in Chromium.
    pub engine_offer: Option<String>,
}

impl PageFacts {
    /// An answer can arrive after retry, a blocked load or a certificate error.
    /// Returns true when the pane needs to reveal the action.
    pub fn network_status(&mut self, captive: bool) -> bool {
        if self.network_sign_in != NetworkSignIn::Checking {
            return false;
        }
        self.network_sign_in = if captive {
            NetworkSignIn::Required
        } else {
            NetworkSignIn::None
        };
        captive
    }

    /// Whether Back goes somewhere past the page's own history.
    pub fn leads_back(&self) -> bool {
        self.back_to_new_tab || self.engine_back.is_some()
    }
}

/// How far a page's report reached, least to most: the app redraws the tab's pane, or follows the store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Change {
    /// Nothing: the report said what was known.
    Nothing,
    /// The page's facts, which only its pane draws.
    Facts,
    /// The load's progress: in the store, drawn only by the tab's pane.
    Progress,
    /// The store, and whatever follows it.
    Store,
}

struct Mounted {
    window_id: String,
    space_id: String,
    profile: String,
    engine: String,
    /// The last navigation this view was sent.
    seq: Option<u64>,
    muted: bool,
    peek_links: bool,
    /// The address it was sent and hasn't reported yet: a fresh view reports about:blank first.
    pending: Option<String>,
    warm: bool,
}

/// The tabs' page views, across every window.
#[derive(Default)]
pub struct Pages {
    mounted: HashMap<String, Mounted>,
    /// Initial navigations admitted in the background, by tab and timeout.
    /// Waiting work stays in the store so a close, redirect or move cannot leave a stale request.
    background: HashMap<String, f64>,
    waiting: bool,
    pub system: crate::lifecycle::System,
    swiping: HashSet<String>,
    /// Whether Chromium is currently throttling pages, independent of the saved preference.
    pub battery_saver_active: bool,
    /// Pages handed off, by tab, with the profile and engine they're of.
    handed_off: HashMap<String, (String, String)>,
    facts: HashMap<String, PageFacts>,
}

struct Wanted<'a> {
    window_id: &'a str,
    space_id: &'a str,
    profile: &'a str,
    warm: bool,
}

impl Pages {
    /// A hung page cannot hold up a batch indefinitely, even when the engine goes quiet.
    pub fn background_due(&self) -> Option<f64> {
        if self.waiting {
            self.background.values().copied().min_by(f64::total_cmp)
        } else {
            None
        }
    }

    pub fn loading_in_background(&self, id: &str) -> bool {
        self.background.contains_key(id)
    }

    /// Only windows tracking a horizontal space swipe need their neighbours to paint.
    pub fn set_space_swiping(&mut self, window_id: &str, active: bool) -> bool {
        if active {
            self.swiping.insert(window_id.to_owned())
        } else {
            self.swiping.remove(window_id)
        }
    }

    pub fn warming_neighbours(&self, window_id: &str) -> bool {
        !self.battery_saver_active && self.swiping.contains(window_id)
    }

    /// Roll back a planned creation when the host couldn't attach the view.
    pub fn mount_failed(&mut self, tab: &str) {
        self.mounted.remove(tab);
        self.background.remove(tab);
    }

    /// The window a tab's view is in.
    pub fn window_of(&self, tab_id: &str) -> Option<&str> {
        self.mounted.get(tab_id).map(|m| m.window_id.as_str())
    }

    pub fn facts(&self, tab_id: &str) -> &PageFacts {
        static EMPTY: std::sync::LazyLock<PageFacts> = std::sync::LazyLock::new(PageFacts::default);
        self.facts.get(tab_id).unwrap_or(&EMPTY)
    }

    pub fn facts_mut(&mut self, tab_id: &str) -> &mut PageFacts {
        self.facts.entry(tab_id.to_owned()).or_default()
    }

    /// The pages the store wants, by tab: each window's tabs that want a page, and their live preview children. Only windows that
    /// are `ready` (on screen) get pages; a tab bound for one that isn't yet waits, its page parked.
    fn wanted<'a>(
        &self,
        b: &'a Browser,
        ready: &dyn Fn(&str) -> bool,
        shown: &HashSet<String>,
    ) -> HashMap<&'a str, Wanted<'a>> {
        let mut wanted: HashMap<&'a str, Wanted<'a>> = HashMap::with_capacity(b.tabs.len());
        // Resolve a space's profile once, borrowing it until a new view needs its own copy.
        let mut space_profile = HashMap::with_capacity(b.spaces.len());
        let mut profile_of = |space: &'a str| {
            *space_profile
                .entry(space)
                .or_insert_with(|| b.engine_profile_ref(space))
        };
        let on_screen: HashSet<&'a str> = b
            .windows
            .keys()
            .map(String::as_str)
            .filter(|id| ready(id))
            .collect();
        // Every list once: a tab's window is its own, and only its window's tabs are in its lists.
        // Keep the view mounted when the opener leaves the foreground. A second navigation
        // could lose a POST, form state, or a scrolled position. Lifecycle controls visibility.
        let peeks = b.peeks.values().filter_map(|peek| {
            let window = b.tabs.get(&peek.from_id)?.window_id.as_str();
            on_screen
                .contains(window)
                .then_some((peek.tab_id.as_str(), window))
        });
        let listed = b.tab_lists.values().flatten().filter_map(|id| {
            let window = b.tabs.get(id)?.window_id.as_str();
            on_screen.contains(window).then_some((id.as_str(), window))
        });
        for (tab_id, window_id) in listed.chain(peeks) {
            let Some(t) = b.tabs.get(tab_id).filter(|t| t.wants_page()) else {
                continue;
            };
            // A blank tab costs a process and shows nothing: no page until it's shown or has an address.
            if t.opens_blank()
                && !shown.contains(tab_id)
                && !self.mounted.contains_key(tab_id)
                && !self.handed_off.contains_key(tab_id)
            {
                continue;
            }
            wanted.insert(
                tab_id,
                Wanted {
                    window_id,
                    space_id: t.space_id.as_str(),
                    profile: profile_of(t.space_id.as_str()),
                    warm: false,
                },
            );
        }
        if self.swiping.is_empty() || self.battery_saver_active || b.space_order.len() < 2 {
            return wanted;
        }
        // Keep both directions ready for a reversal, only in the window receiving the gesture.
        for (window_id, w) in b.windows.iter().filter(|(id, w)| {
            self.swiping.contains(*id)
                && on_screen.contains(id.as_str())
                && !w.incognito
                && !w.is_small()
        }) {
            let spaces = b.window_spaces(window_id);
            let Some(at) = spaces.iter().position(|id| *id == w.space_id) else {
                continue;
            };
            let neighbours = [at.checked_sub(1), Some(at + 1)]
                .into_iter()
                .flatten()
                .filter_map(|i| spaces.get(i));
            for space in neighbours {
                let Some(tab_id) = w.active_tab_ids.get(space) else {
                    continue;
                };
                let Some(t) = b.tabs.get(tab_id).filter(|t| t.wants_page()) else {
                    continue;
                };
                // The window holds the tab's view already (its own tabs all have one): it just keeps painting.
                if let Some(entry) = wanted.get_mut(tab_id.as_str()) {
                    if entry.window_id == window_id.as_str() {
                        entry.warm = true;
                    }
                    continue;
                }
                if t.window_id != *window_id && b.windows.contains_key(&t.window_id) {
                    continue;
                }
                wanted.insert(
                    tab_id.as_str(),
                    Wanted {
                        window_id: window_id.as_str(),
                        space_id: t.space_id.as_str(),
                        profile: profile_of(t.space_id.as_str()),
                        warm: true,
                    },
                );
            }
        }
        wanted
    }

    /// What the engine must do so the page views are the store's: views that go first (handing their pages off),
    /// then new ones, then navigations, then the parked pages no tab wants now. `quitting`: views go with the app, and
    /// none hands its page off. `ready` says which windows can hold pages now.
    pub fn plan(
        &mut self,
        b: &Browser,
        quitting: bool,
        ready: &dyn Fn(&str) -> bool,
    ) -> Vec<PageOp> {
        // Closing a window mid-gesture can drop its view before the lift arrives.
        self.swiping.retain(|id| b.windows.contains_key(id));
        let shown = crate::lifecycle::shown_tabs(b);
        let wanted = self.wanted(b, ready, &shown);
        let mut ops = Vec::new();
        // A tab shown while it's a New Tab page: the page it opens leads back to it (TabPageCard's wasNewTab).
        for window_id in b.windows.keys() {
            if let Some(id) = b.active_tab_id_ref(window_id, None)
                && b.tabs.get(id).is_some_and(|t| {
                    t.url.is_empty() && t.adopt_id.is_none() && t.new_tab_history.is_none()
                })
                && !self.mounted.contains_key(id)
            {
                self.facts_mut(id).was_new_tab = true;
            }
        }

        // A view whose window, space, profile or engine changed is another view (TabPageCard's keys).
        let mut gone: Vec<String> = Vec::new();
        for (id, m) in &self.mounted {
            let stale = wanted.get(id.as_str()).is_none_or(|w| {
                w.window_id != m.window_id || w.space_id != m.space_id || w.profile != m.profile
            }) || b.tab_engine_str(id) != m.engine;
            if stale {
                gone.push(id.clone());
            }
        }
        gone.sort();
        for tab_id in gone {
            let Some(m) = self.mounted.remove(&tab_id) else {
                continue;
            };
            let keeps = !quitting && keeps_page(b, &tab_id, &m.profile, &m.engine);
            if keeps {
                self.handed_off
                    .insert(tab_id.clone(), (m.profile, m.engine));
            }
            ops.push(PageOp::Remove {
                tab_id,
                window_id: m.window_id,
                hand_off: keeps,
            });
        }

        let now = b.now();
        self.waiting = false;
        self.background.retain(|id, deadline| {
            *deadline > now && self.mounted.contains_key(id) && !shown.contains(id)
        });
        let limit = self.system.background_limit();
        let mut admit = |id: &str| {
            if shown.contains(id) {
                return true;
            }
            if self.background.len() >= limit && !self.background.contains_key(id) {
                self.waiting = true;
                return false;
            }
            self.background.insert(id.to_owned(), now + 20_000.);
            true
        };

        let mut new: Vec<(&str, &Wanted<'_>)> = wanted
            .iter()
            .filter(|(id, _)| !self.mounted.contains_key(**id))
            .map(|(&id, w)| (id, w))
            .collect();
        // Start shown panes first, then admit the oldest waiting background tabs in stable order.
        new.sort_by(|a, b2| {
            let at = |id: &str| b.tabs.get(id).map_or(0.0, |t| t.created_at.0);
            shown
                .contains(b2.0)
                .cmp(&shown.contains(a.0))
                .then_with(|| at(a.0).total_cmp(&at(b2.0)))
                .then_with(|| a.0.cmp(b2.0))
        });
        for (tab_id, w) in new {
            let t = &b.tabs[tab_id];
            // Adopted and transferred pages are already running and can carry a live POST.
            if t.adopt_id.is_none() && !self.handed_off.contains_key(tab_id) && !admit(tab_id) {
                continue;
            }
            let url = t
                .navigation
                .as_ref()
                .map(|n| n.url.clone())
                .or_else(|| t.adopt_id.as_ref().map(|_| t.url.clone()))
                .filter(|u| !u.is_empty());
            let peek_links = b.peeks_links(tab_id);
            let engine = b.tab_engine(tab_id);
            let profile = w.profile.to_owned();
            self.mounted.insert(
                tab_id.to_owned(),
                Mounted {
                    window_id: w.window_id.to_owned(),
                    space_id: w.space_id.to_owned(),
                    profile: profile.clone(),
                    engine: engine.clone(),
                    seq: t.navigation.as_ref().map(|n| n.seq),
                    muted: t.muted,
                    peek_links,
                    pending: url.clone(),
                    warm: w.warm,
                },
            );
            ops.push(PageOp::Create(PageSpec {
                tab_id: tab_id.to_owned(),
                window_id: w.window_id.to_owned(),
                profile,
                engine,
                url: url.map(|u| to_engine_url(&u)),
                adopt_id: t.adopt_id.clone(),
                peek_links,
                muted: t.muted,
                warm: w.warm,
            }));
        }

        let update_start = ops.len();
        let peek_setting = b
            .settings
            .value("peekLinksFromPinnedTabs")
            .and_then(Value::as_bool)
            == Some(true);
        for (tab_id, m) in &mut self.mounted {
            let Some(t) = b.tabs.get(tab_id.as_str()) else {
                continue;
            };
            if let Some(n) = t.navigation.as_ref().filter(|n| Some(n.seq) != m.seq)
                && admit(tab_id)
            {
                m.seq = Some(n.seq);
                m.pending = Some(n.url.clone());
                ops.push(PageOp::Load {
                    tab_id: tab_id.clone(),
                    url: to_engine_url(&n.url),
                    user_initiated: n.user_initiated,
                });
            }
            if t.muted != m.muted {
                m.muted = t.muted;
                ops.push(PageOp::SetMuted {
                    tab_id: tab_id.clone(),
                    muted: t.muted,
                });
            }
            let warm = wanted.get(tab_id.as_str()).is_some_and(|w| w.warm);
            if warm != m.warm {
                m.warm = warm;
                ops.push(PageOp::SetWarm {
                    tab_id: tab_id.clone(),
                    warm,
                });
            }
            let peek_links = peek_setting && t.pinned_page() && b.peeks_links(tab_id);
            if peek_links != m.peek_links {
                m.peek_links = peek_links;
                ops.push(PageOp::SetPeekLinks {
                    tab_id: tab_id.clone(),
                    peek_links,
                });
            }
        }
        fn op_key(op: &PageOp) -> (&str, u8) {
            match op {
                PageOp::Load { tab_id, .. } => (tab_id.as_str(), 0),
                PageOp::SetMuted { tab_id, .. } => (tab_id.as_str(), 1),
                PageOp::SetWarm { tab_id, .. } => (tab_id.as_str(), 2),
                PageOp::SetPeekLinks { tab_id, .. } => (tab_id.as_str(), 3),
                _ => ("", 4),
            }
        }
        ops[update_start..].sort_by(|a, b2| op_key(a).cmp(&op_key(b2)));

        let mut released: Vec<String> = self
            .handed_off
            .iter()
            .filter(|(id, (profile, engine))| !keeps_page(b, id, profile, engine))
            .map(|(id, _)| id.clone())
            .collect();
        released.sort();
        for tab_id in released {
            self.handed_off.remove(&tab_id);
            ops.push(PageOp::Release { tab_id });
        }
        self.facts.retain(|id, _| b.tabs.contains_key(id));
        ops
    }

    /// What the page's report changes in the store (TabPageCard's handlers), and how far the change reaches.
    /// `quitting`: the engine closes pages as the app quits, and the session keeps their tabs.
    pub fn apply(
        &mut self,
        b: &mut Browser,
        tab_id: &str,
        event: PageEvent,
        quitting: bool,
    ) -> Change {
        if !b.tabs.contains_key(tab_id) {
            return Change::Nothing;
        }
        if matches!(
            event,
            PageEvent::LoadError { .. }
                | PageEvent::DownloadNavigation { .. }
                | PageEvent::Crashed
                | PageEvent::Discarded { .. }
        ) {
            self.background.remove(tab_id);
        }
        match event {
            PageEvent::Navigation(n) => self.navigated(b, tab_id, n),
            // The reports a page sends most say only what its pane draws, and often what was known.
            PageEvent::Progress(progress) => {
                let Some(live) = b.live.get_mut(tab_id).filter(|l| l.progress != progress) else {
                    return Change::Nothing;
                };
                live.progress = progress;
                return Change::Progress;
            }
            PageEvent::Status(text) => return self.set_fact(tab_id, |f| &mut f.status, text),
            PageEvent::HttpForbidden(url) => {
                if url != b.shown_address(tab_id)
                    || !b
                        .engine_switch_for(tab_id)
                        .is_some_and(|s| s.other == bay_state::store::WEBKIT)
                {
                    return Change::Nothing;
                }
                return self.set_fact(tab_id, |f| &mut f.forbidden_url, Some(url));
            }
            PageEvent::ContentBlocked { count } => {
                return self.set_fact(tab_id, |f| &mut f.blocked_count, count);
            }
            PageEvent::Unresponsive(unresponsive) => {
                return self.set_fact(tab_id, |f| &mut f.unresponsive, unresponsive);
            }
            PageEvent::Fullscreen(fullscreen) => {
                return self.set_fact(tab_id, |f| &mut f.fullscreen, fullscreen);
            }
            PageEvent::Favicon(url) => {
                b.favicon_changed(tab_id, &url);
            }
            PageEvent::Media { playing, .. } => {
                b.update_live(
                    tab_id,
                    LivePatch {
                        playing_audio: Some(playing),
                        ..Default::default()
                    },
                );
            }
            PageEvent::Zoom(zoom) => b.update_tab(
                tab_id,
                TabPatch {
                    zoom: Some(zoom),
                    ..Default::default()
                },
                None,
            ),
            PageEvent::Find { count, active } => {
                if !b.parked_peek(tab_id)
                    && let Some(find) = b.find.get_mut(tab_id)
                    && find.open
                    && !find.query.is_empty()
                {
                    find.count = Some(count);
                    find.active = active;
                }
            }
            PageEvent::OpenWindow(request) => open_from_page(b, tab_id, request),
            PageEvent::WindowClose => {
                if !quitting {
                    b.close_tab(tab_id);
                }
            }
            PageEvent::LoadError {
                url,
                blocked_page,
                network_failure,
            } => {
                self.clear_pending(tab_id);
                self.facts_mut(tab_id).network_sign_in = if network_failure {
                    NetworkSignIn::Checking
                } else {
                    NetworkSignIn::None
                };
                if blocked_page {
                    self.facts_mut(tab_id).blocked_page = Some(url);
                }
            }
            PageEvent::DownloadNavigation {
                committed_url,
                skipped,
            } => self.download_navigation(b, tab_id, &committed_url, skipped),
            PageEvent::Discarded { url } => {
                if let Some(m) = self.mounted.get_mut(tab_id) {
                    m.pending = Some(url);
                }
                let facts = self.facts_mut(tab_id);
                facts.status.clear();
                facts.network_sign_in = NetworkSignIn::None;
                facts.chrome_tab = 0;
                facts.was_new_tab = false;
                b.update_live(
                    tab_id,
                    LivePatch {
                        is_loading: Some(false),
                        progress: Some(0.0),
                        can_go_back: Some(false),
                        can_go_forward: Some(false),
                        playing_audio: Some(false),
                        ..Default::default()
                    },
                );
            }
            PageEvent::Ready {
                browser_id,
                chrome_tab,
            } => {
                let facts = self.facts_mut(tab_id);
                facts.browser_id = i64::from(browser_id);
                facts.chrome_tab = chrome_tab.map_or(0, i64::from);
            }
            PageEvent::Crashed => {
                if !quitting {
                    let facts = self.facts_mut(tab_id);
                    facts.crashed = true;
                    facts.network_sign_in = NetworkSignIn::None;
                    facts.fullscreen = false;
                    facts.status.clear();
                }
            }
            PageEvent::Focus => {
                // A click into a split's other pane makes it the shown one.
                let t = &b.tabs[tab_id];
                let shown = b
                    .windows
                    .get(&t.window_id)
                    .and_then(|w| w.active_tab_ids.get(&t.space_id));
                if b.split_of(tab_id).is_some() && shown.map(String::as_str) != Some(tab_id) {
                    b.activate(tab_id, None);
                }
            }
            PageEvent::ActivateRequest => {
                let window_id = b.tabs[tab_id].window_id.clone();
                b.activate(tab_id, None);
                b.set_focused_window(&window_id);
            }
            PageEvent::PeekLink {
                url,
                point,
                explicit,
            } => {
                if !url::Url::parse(&url)
                    .is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.has_host())
                {
                    return Change::Nothing;
                }
                if explicit {
                    let from = &b.tabs[tab_id];
                    let Some(window) = b.windows.get(&from.window_id) else {
                        return Change::Nothing;
                    };
                    // Never replace the opener with its own Peek, or cross a private window boundary.
                    // Keep Shift-click's usual new-window behavior where Peek is unavailable.
                    if from.peek_of.is_some() || window.incognito || window.is_small() {
                        open_from_page(
                            b,
                            tab_id,
                            OpenRequest {
                                url,
                                disposition: "window".into(),
                                ..Default::default()
                            },
                        );
                    } else {
                        b.open_peek(tab_id, &url, None, point);
                    }
                } else if b.peeks_links(tab_id) {
                    b.open_peek(tab_id, &url, None, point);
                } else {
                    b.navigate(tab_id, &url, false);
                }
            }
            // With Settings › Links' ⌥⇧-click option off, the click opens a new window, as Shift-click does in Chrome.
            PageEvent::SplitLink(url) => {
                let split = b.settings.flag("optShiftClickOpensInGroup") != Some(false);
                open_from_page(
                    b,
                    tab_id,
                    OpenRequest {
                        url,
                        disposition: if split { "split" } else { "window" }.into(),
                        ..Default::default()
                    },
                );
            }
            // The app's own keys pressed in the page (Esc), a Tab out of it and its swipes: the app runs them (crate
            // users, bay-app's commands).
            PageEvent::FullscreenPip { .. }
            | PageEvent::FullscreenReturn { .. }
            | PageEvent::Command { .. }
            | PageEvent::TabOut { .. }
            | PageEvent::Swipe { .. }
            | PageEvent::Other => {
                return Change::Nothing;
            }
        }
        Change::Store
    }

    /// One of the page's facts is set: a change only if it was something else.
    fn set_fact<T: PartialEq>(
        &mut self,
        tab_id: &str,
        field: impl FnOnce(&mut PageFacts) -> &mut T,
        to: T,
    ) -> Change {
        let slot = field(self.facts_mut(tab_id));
        if *slot == to {
            return Change::Nothing;
        }
        *slot = to;
        Change::Facts
    }

    fn clear_pending(&mut self, tab_id: &str) {
        if let Some(m) = self.mounted.get_mut(tab_id) {
            m.pending = None;
        }
    }

    fn navigated(&mut self, b: &mut Browser, tab_id: &str, n: Navigation) {
        let url = to_app_url(&n.url);
        let pending = self.mounted.get(tab_id).and_then(|m| m.pending.clone());
        // A fresh view reports about:blank before the navigation it was sent commits.
        if let Some(target) = pending
            && is_blank(&url)
            && !target.starts_with("about:")
        {
            b.update_live(
                tab_id,
                LivePatch {
                    is_loading: Some(true),
                    ..Default::default()
                },
            );
            return;
        }
        if !n.is_loading {
            self.background.remove(tab_id);
        }
        self.clear_pending(tab_id);
        let live = LivePatch {
            is_loading: Some(n.is_loading),
            pending_site_change: Some(n.pending_site_change),
            can_go_back: Some(n.can_go_back),
            can_go_forward: Some(n.can_go_forward),
            theme_color: Some(n.theme_color),
            ..Default::default()
        };
        let behind_new_tab = b
            .tabs
            .get(tab_id)
            .and_then(|t| t.new_tab_history.as_ref())
            .is_some_and(|kept| kept.url == url);
        let started = n.is_loading && !b.live.get(tab_id).is_some_and(|l| l.is_loading);
        let new_load = started || b.tabs.get(tab_id).is_some_and(|tab| tab.url != url);
        b.navigated(tab_id, &url, &n.title, live);
        let facts = self.facts_mut(tab_id);
        if started || facts.forbidden_url.as_ref().is_some_and(|u| *u != url) {
            facts.forbidden_url = None;
        }
        if facts.was_new_tab && !behind_new_tab && !url.is_empty() && !is_blank(&url) {
            facts.back_to_new_tab = true;
        }
        if new_load {
            facts.network_sign_in = NetworkSignIn::None;
        }
        if !n.is_loading
            && n.network_authentication
            && bay_core::browser::network_sign_in(&url, "HTTP_511", false)
        {
            facts.network_sign_in = NetworkSignIn::Required;
        }
        // A page that loads somewhere else is no longer the blocked one.
        if facts
            .blocked_page
            .as_ref()
            .is_some_and(|blocked| *blocked != url)
            && !n.is_loading
        {
            facts.blocked_page = None;
        }
        if facts.crashed && n.is_loading && !is_blank(&url) {
            facts.crashed = false;
        }
    }

    /// The page's navigation became a download (TabPageCard's onDownloadNavigation): the tab keeps the page it had; one
    /// opened just for the download, with others beside it, closes; a blank one stays a new tab.
    fn download_navigation(
        &mut self,
        b: &mut Browser,
        tab_id: &str,
        committed_url: &str,
        skipped: bool,
    ) {
        self.clear_pending(tab_id);
        b.update_live(
            tab_id,
            LivePatch {
                is_loading: Some(false),
                ..Default::default()
            },
        );
        let t = b.tabs[tab_id].clone();
        if !committed_url.is_empty() {
            let committed = to_app_url(committed_url);
            if t.url != committed {
                b.update_tab(
                    tab_id,
                    TabPatch {
                        url: Some(committed),
                        ..Default::default()
                    },
                    None,
                );
            }
            return;
        }
        let others = b
            .view_tab_ids(&t.window_id, Some(&t.space_id))
            .iter()
            .any(|id| id != tab_id);
        let opened =
            (t.opener_id.is_some() || t.adopt_id.is_some()) && !self.facts(tab_id).was_new_tab;
        let could_go_back = b.live.get(tab_id).is_some_and(|l| l.can_go_back);
        if !skipped && opened && !could_go_back && others {
            b.close_tab(tab_id);
            return;
        }
        b.update_tab(
            tab_id,
            TabPatch {
                url: Some(String::new()),
                title: Some(String::new()),
                favicon: Some(None),
                new_tab_history: Some(None),
                ..Default::default()
            },
            None,
        );
    }
}

/// Whether the tab still wants the page it had, of this profile and engine.
fn keeps_page(b: &Browser, tab_id: &str, profile: &str, engine: &str) -> bool {
    b.tabs
        .get(tab_id)
        .is_some_and(|t| t.wants_page() && b.engine_profile_ref(&t.space_id) == profile)
        && b.tab_engine_str(tab_id) == engine
}

fn is_blank(url: &str) -> bool {
    url.is_empty() || url == "about:blank"
}

/// The engine's report of the page (NNCoreWebView's "navigation").
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Navigation {
    pub url: String,
    pub title: String,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub is_loading: bool,
    /// Chromium keeps the current URL visible during some cross-site requests.
    #[serde(default)]
    pub pending_site_change: bool,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub theme_color: Option<String>,
    /// The page the view has committed to (WebKit's only): not `url` while a navigation is pending.
    #[serde(default)]
    pub committed_url: String,
    /// Native document starts, when supported. Title/theme reports keep this unchanged.
    pub document_epoch: Option<u64>,
    /// A main-frame HTTP 511, reported by hosts with access to the response.
    pub network_authentication: bool,
}

/// Distinguishes documents without treating every navigation-state report as a new document.
#[derive(Default)]
pub struct DocumentEpoch {
    epoch: u64,
    native: Option<u64>,
    url: String,
    loading: bool,
}

impl DocumentEpoch {
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// A requested load invalidates work before the engine starts navigating.
    pub fn requested(&mut self) {
        self.epoch += 1;
    }

    pub fn observe(&mut self, report: &Navigation) {
        // SPA route changes can switch account context without replacing the DOM.
        let changed_url = !self.url.is_empty()
            && !report.url.is_empty()
            && crate::capture::page_key(&self.url) != crate::capture::page_key(&report.url);
        let changed = changed_url
            || match report.document_epoch {
                Some(next) => self.native.is_some_and(|previous| previous != next),
                None => report.is_loading && !self.loading,
            };
        if changed {
            self.epoch += 1;
        }
        self.native = report.document_epoch;
        self.url.clone_from(&report.url);
        self.loading = report.is_loading;
    }
}

/// A page's request for a new tab or window (NNCoreWebView's "openWindow").
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct OpenRequest {
    pub url: String,
    /// "foreground", "background", "window", "popup", "incognito", "current" or "split".
    pub disposition: String,
    pub adopt_id: Option<String>,
    pub point: Option<Point>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

pub use bay_engine_api::{BrowserId, ChromeTabId};

/// What a page view reports, by NNCoreWebView's event names (CefModule.swift turns them into the TS handlers).
#[derive(Clone, Debug, PartialEq)]
pub enum PageEvent {
    Navigation(Navigation),
    Progress(f64),
    Favicon(String),
    Media {
        playing: bool,
        muted: bool,
    },
    Zoom(f64),
    Find {
        count: u32,
        active: u32,
    },
    OpenWindow(OpenRequest),
    WindowClose,
    HttpForbidden(String),
    LoadError {
        url: String,
        blocked_page: bool,
        network_failure: bool,
    },
    DownloadNavigation {
        committed_url: String,
        skipped: bool,
    },
    Discarded {
        url: String,
    },
    Ready {
        browser_id: BrowserId,
        chrome_tab: Option<ChromeTabId>,
    },
    Status(String),
    Fullscreen(bool),
    /// Automatic PiP interrupted page full screen. Was a frame available during the handoff?
    FullscreenPip {
        frame: bool,
    },
    /// The user came back to a page Picture in Picture took out of full screen: whether it went back in, and whether
    /// its live video showed on the way (else a frame from before they left).
    FullscreenReturn {
        restored: bool,
        live: bool,
    },
    Crashed,
    /// A click into the page.
    Focus,
    /// Tab went past the page's last control, or Shift-Tab past its first: the window's own come next.
    TabOut {
        backwards: bool,
    },
    /// The page asked to be shown (its picture in picture's "back to tab").
    ActivateRequest,
    PeekLink {
        /// A Shift-click or menu command, independent of automatic pinned-tab previews.
        explicit: bool,
        url: String,
        point: Option<(f64, f64)>,
    },
    /// An Alt+Shift-click on a web link (page_script.js): a split beside the tab.
    SplitLink(String),
    Unresponsive(bool),
    ContentBlocked {
        count: u32,
    },
    /// A key the page left that the app acts on: "escape", or "search" with the selection.
    Command {
        command: String,
        text: String,
    },
    /// Two fingers across the page (NNSwipe): Back or Forward, for the app's overlay. `phase` is began, changed,
    /// ended, cancelled, or swipe (a quick flick, done at once); `distance` runs along the direction.
    Swipe {
        phase: String,
        back: bool,
        distance: f64,
        /// Vertical travel since it began: it picks a row once the history list shows.
        dy: f64,
    },
    /// One the app doesn't act on yet.
    Other,
}

impl PageEvent {
    pub fn parse(name: &str, payload: &Value) -> Option<Self> {
        let text = |key: &str| {
            payload
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let flag = |key: &str| {
            payload
                .get(key)
                .and_then(Value::as_bool)
                .unwrap_or_default()
        };
        let number = |key: &str| payload.get(key).and_then(Value::as_f64).unwrap_or_default();
        Some(match name {
            "navigation" => {
                payload.as_object()?;
                Self::Navigation(Navigation::deserialize(payload).ok()?)
            }
            "progress" => Self::Progress(number("progress")),
            "favicon" => Self::Favicon(text("url")),
            "media" => Self::Media {
                playing: flag("playing"),
                muted: flag("muted"),
            },
            "zoom" => Self::Zoom(number("zoom")),
            "find" => Self::Find {
                count: number("count") as u32,
                active: number("active") as u32,
            },
            "openWindow" => {
                let mut request: OpenRequest =
                    serde_json::from_value(payload.clone()).unwrap_or_default();
                request.url = to_app_url(&request.url);
                Self::OpenWindow(request)
            }
            "windowClose" => Self::WindowClose,
            "httpForbidden" => Self::HttpForbidden(text("url")),
            "loadError" => Self::LoadError {
                url: to_app_url(&text("url")),
                blocked_page: flag("blockedPage"),
                network_failure: !flag("blockedPage")
                    && bay_core::browser::network_sign_in(&text("url"), &text("text"), true),
            },
            "downloadNavigation" => Self::DownloadNavigation {
                committed_url: text("committedUrl"),
                skipped: flag("skipped"),
            },
            "discarded" => Self::Discarded {
                url: to_app_url(&text("url")),
            },
            "ready" => {
                let (browser_id, chrome_tab) = bay_engine_api::ready_ids(payload)?;
                Self::Ready {
                    browser_id,
                    chrome_tab,
                }
            }
            "status" => Self::Status(text("text")),
            "fullscreen" => Self::Fullscreen(flag("fullscreen")),
            "fullscreenPip" => Self::FullscreenPip {
                frame: flag("frame"),
            },
            "fullscreenReturn" => Self::FullscreenReturn {
                restored: flag("restored"),
                live: flag("live"),
            },
            "crashed" => Self::Crashed,
            "unresponsive" => Self::Unresponsive(true),
            "responsive" => Self::Unresponsive(false),
            "contentBlocked" => Self::ContentBlocked {
                count: number("count") as u32,
            },
            "swipe" => Self::Swipe {
                phase: text("phase"),
                back: text("direction") == "back",
                distance: number("distance"),
                dy: number("dy"),
            },
            "command" => Self::Command {
                command: text("command"),
                text: text("text"),
            },
            "focus" => Self::Focus,
            "tabOut" => Self::TabOut {
                backwards: flag("backwards"),
            },
            "activateRequest" => Self::ActivateRequest,
            "peekLink" => Self::PeekLink {
                explicit: flag("explicit"),
                url: to_app_url(&text("url")),
                point: payload
                    .get("point")
                    .and_then(|p| Some((p.get("x")?.as_f64()?, p.get("y")?.as_f64()?))),
            },
            "splitLink" => Self::SplitLink(to_app_url(&text("url"))),
            _ => Self::Other,
        })
    }
}

/// Where a page's new tab, window or split goes (components/window/openFromPage.ts).
pub fn open_from_page(b: &mut Browser, tab_id: &str, request: OpenRequest) {
    let OpenRequest {
        url,
        disposition,
        adopt_id,
        point,
    } = request;
    let from = b.tabs[tab_id].clone();
    let Some(w) = b.windows.get(&from.window_id).cloned() else {
        return;
    };
    // An explicit Space rule wins over implicit Peek. Never transfer an opener relationship or
    // adopt a live page across Spaces. Popup login flows retain their original session.
    if matches!(disposition.as_str(), "foreground" | "background")
        && let Some(space_id) = crate::little_bay::new_tab_space(b, &w.id, &url)
        && space_id != from.space_id
    {
        b.new_tab(
            &w.id,
            NewTab {
                space_id: Some(space_id),
                background: disposition == "background",
                url: Some(url),
                ..Default::default()
            },
        );
        return;
    }
    let new_tab = |background: bool| NewTab {
        url: Some(url.clone()),
        adopt_id: adopt_id.clone(),
        opener_id: Some(tab_id.to_owned()),
        space_id: Some(from.space_id.clone()),
        background,
        ..Default::default()
    };
    match disposition.as_str() {
        "current" => b.navigate(tab_id, &url, false),
        // Links stay in Little Bay; its new tabs open behind, in a main window.
        _ if w.is_small() && disposition != "window" && disposition != "incognito" => {
            b.new_tab(&w.id, new_tab(true));
        }
        "split" => {
            let pane = OpenPane {
                url: Some(url.clone()),
                anchor_tab_id: Some(tab_id.to_owned()),
                adopt_id: adopt_id.clone(),
                ..Default::default()
            };
            let _ = b.open_split_pane(&w.id, pane);
        }
        // A private tab Chrome already made moves in live; anything else loads afresh in the private window.
        "incognito" => {
            let adopt = adopt_id.filter(|a| a.starts_with("tab:"));
            b.create_window(CreateWindow {
                incognito: true,
                url: Some(url),
                adopt_id: adopt,
                ..Default::default()
            });
        }
        // A private window's new window is private too, and loads afresh.
        "window" => {
            let options = if w.incognito {
                CreateWindow {
                    incognito: true,
                    url: Some(url),
                    ..Default::default()
                }
            } else {
                CreateWindow {
                    space_id: Some(from.space_id.clone()),
                    url: Some(url),
                    adopt_id,
                    ..Default::default()
                }
            };
            b.create_window(options);
        }
        // A pinned tab's or a favourite's link to another site opens in front as a peek over it.
        "foreground" if b.opens_in_peek(tab_id, &url) => {
            b.open_peek(tab_id, &url, adopt_id.as_deref(), point.map(|p| (p.x, p.y)));
        }
        _ => {
            let background = disposition == "background";
            // A site that asks for the other engine loads afresh there, not in the page this engine made for it.
            let engine = (disposition != "popup")
                .then(|| b.chosen_engine(&url))
                .flatten();
            if let Some(engine) = engine.filter(|e| *e != b.tab_engine(tab_id)) {
                let options = NewTab {
                    adopt_id: None,
                    ..new_tab(background)
                };
                if let Some(id) = b.new_tab(&w.id, options) {
                    b.update_tab(
                        &id,
                        TabPatch {
                            engine: Some(Some(engine)),
                            ..Default::default()
                        },
                        None,
                    );
                }
                return;
            }
            b.new_tab(&w.id, new_tab(background));
        }
    }
}

/// Where `bay://downloads` goes: the Library's Downloads.
const DOWNLOADS_PAGE: &str = "bay://library?q=downloads";

/// A tab going to one of the app's pages takes its address and title, with nothing loading and no Back or Forward
/// (tabCommands.ts syncInternalPage). False when it already had them, or isn't going to one. An Easel keeps the page's
/// own title until the Library comes.
pub fn sync_internal_page(b: &mut Browser, tab_id: &str) -> bool {
    let Some(tab) = b.tabs.get(tab_id) else {
        return false;
    };
    let url = tab.destination();
    let Some(page) = bay_state::model::internal_page_of(url) else {
        return false;
    };
    if page == "downloads" {
        b.navigate(tab_id, DOWNLOADS_PAGE, false);
        return sync_internal_page(b, tab_id);
    }
    let title = bay_state::model::INTERNAL_PAGES
        .iter()
        .find(|(id, _)| *id == page)
        .map_or(page, |(_, title)| *title);
    let live = b.live.get(tab_id);
    let settled = live
        .is_none_or(|l| !l.is_loading && !l.can_go_back && !l.can_go_forward && l.progress == 0.);
    if tab.url == url && tab.title == title && tab.favicon.is_none() && settled {
        return false;
    }
    b.update_tab(
        tab_id,
        TabPatch {
            url: Some(url.to_owned()),
            title: Some(title.to_owned()),
            favicon: Some(None),
            ..Default::default()
        },
        Some(LivePatch {
            is_loading: Some(false),
            progress: Some(0.),
            can_go_back: Some(false),
            can_go_forward: Some(false),
            ..Default::default()
        }),
    );
    true
}

/// One of the app's own pages in the window: the tab already showing it, else a new one (pages/pageUrls.ts).
pub fn open_internal_page(b: &mut Browser, window_id: &str, page: &str) {
    if page == "downloads" {
        return crate::library::actions::open_library_page(b, window_id, Some("downloads"));
    }
    let existing = b.view_tab_ids(window_id, None).into_iter().find(|id| {
        b.tabs
            .get(id)
            .is_some_and(|t| bay_state::model::internal_page_of(t.destination()) == Some(page))
    });
    match existing {
        Some(id) => b.activate(&id, Some(window_id)),
        None => {
            b.new_tab(
                window_id,
                NewTab {
                    url: Some(format!("bay://{page}")),
                    ..Default::default()
                },
            );
        }
    }
}
