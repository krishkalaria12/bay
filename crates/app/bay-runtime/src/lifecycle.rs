//! When tabs sleep (lib/tabLifecycle.ts): a page out of sight long enough (the app's active time) leaves memory, unless
//! it's busy, kept, pinned or among the most recent; memory pressure shortens the wait, or drops it. At launch the most
//! recent few tabs reopen in the background, on a Mac with the memory and power for them. The page's own last check
//! (unsaved input) and the discarding are the app's: this decides which tabs to try.

use std::collections::{HashMap, HashSet, VecDeque};

use bay_state::Browser;

use crate::PageEvent;
use crate::media::state::MediaState;

/// The sweep's interval, the clean-up's, and how long a page has to say whether it holds unsaved input.
pub const SWEEP_EVERY_MS: f64 = 30_000.;
pub const CLEAN_UP_EVERY_MS: f64 = 30. * 60. * 1000.;
/// Hidden tabs past the most recent few are frozen (lossless, instant-resume) after this wall-clock wait.
pub const FREEZE_AFTER_MS: f64 = 13_000.;
pub const FREEZE_RECENT: usize = 2;
/// How long after launch, and after each other, the recent tabs reopen.
pub const RELOAD_SPACING_MS: f64 = 2_000.;
const PER_SWEEP: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Pressure {
    #[default]
    Normal,
    Warning,
    Critical,
}

/// What the Mac has: its memory, and what it says of memory and power now.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct System {
    pub physical_memory: u64,
    pub pressure: Pressure,
    pub low_power: bool,
    pub on_battery: bool,
}

impl System {
    /// Leave headroom for foreground work on battery, small hosts and under pressure.
    pub fn background_limit(self) -> usize {
        if self.low_power
            || self.on_battery
            || self.pressure != Pressure::Normal
            || self.physical_memory <= 8 * (1 << 30)
        {
            1
        } else {
            2
        }
    }
}

/// The policy for a Mac's memory: less memory, sooner sleep (policyFor). (idle ms, recent tabs kept awake)
pub fn policy_for(physical_memory: u64) -> (f64, usize) {
    let gb = physical_memory as f64 / (1u64 << 30) as f64;
    if physical_memory == 0 || gb > 16. {
        (2. * 60. * 60_000., 10)
    } else if gb > 8. {
        (60. * 60_000., 8)
    } else {
        (30. * 60_000., 5)
    }
}

/// The tabs on screen: each window's shown tab, its split's panes, and the peek over it.
pub fn shown_tabs(b: &Browser) -> HashSet<String> {
    b.shown_tab_ids()
}

/// Why a tab's page stays awake whatever the policy, if it does (keepAliveReason).
pub fn keep_alive_reason(b: &Browser, id: &str) -> Option<&'static str> {
    let Some(tab) = b
        .tabs
        .get(id)
        .filter(|t| !t.url.is_empty() && bay_state::model::internal_page_of(&t.url).is_none())
    else {
        return Some("no page");
    };
    if tab.peek_of.is_some() {
        return Some("live preview");
    }
    let live = b.live.get(id);
    if live.is_some_and(|l| l.playing_audio) {
        return Some("playing audio");
    }
    if live.is_some_and(|l| l.is_loading) {
        return Some("loading");
    }
    if b.downloads.iter().any(|download| {
        download.state == "downloading" && download.tab_url.as_deref() == Some(tab.url.as_str())
    }) {
        return Some("downloading");
    }
    // WKWebView has no public discard operation that preserves session history.
    if b.tab_engine_str(id) == bay_state::store::WEBKIT {
        return Some("WebKit manages memory");
    }
    if tab.new_tab_history.is_some() {
        return Some("kept for Forward");
    }
    if b.split_of(id).is_some() {
        return Some("in a split");
    }
    None
}

/// Zero-allocation host match for `Settings › awake sites`: exact host or subdomain.
fn host_matches_awake_site(host: &str, site: &str) -> bool {
    host == site
        || (host.len() > site.len()
            && host.ends_with(site)
            && host.as_bytes()[host.len() - site.len() - 1] == b'.')
}

/// Fast-path borrowed host extraction for standard lowercase ASCII `http(s)://` URLs without
/// userinfo, port, IPv6 brackets, or whitespace; matches `bay_core::input::url::host_of` exactly
/// (including stripping a leading `www.`). Returns `None` to fall back to `host_of`.
fn borrowed_http_host(url: &str) -> Option<&str> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    if authority.is_empty()
        || authority.bytes().any(|b| {
            b == b'@'
                || b == b':'
                || b == b'['
                || b.is_ascii_uppercase()
                || b.is_ascii_whitespace()
                || !b.is_ascii()
        })
    {
        return None;
    }
    Some(authority.strip_prefix("www.").unwrap_or(authority))
}

enum AwakeSites<'a> {
    Empty,
    Small(Vec<&'a str>),
    Set(HashSet<&'a str>),
}

impl<'a> AwakeSites<'a> {
    fn from_browser(b: &'a Browser) -> Self {
        let Some(sites) = b.settings.value("awakeSites").and_then(|v| v.as_array()) else {
            return Self::Empty;
        };
        if sites.is_empty() {
            return Self::Empty;
        }
        if sites.len() <= 4 {
            let list: Vec<&str> = sites.iter().filter_map(|s| s.as_str()).collect();
            if list.is_empty() {
                Self::Empty
            } else {
                Self::Small(list)
            }
        } else {
            let set: HashSet<&str> = sites.iter().filter_map(|s| s.as_str()).collect();
            if set.is_empty() {
                Self::Empty
            } else {
                Self::Set(set)
            }
        }
    }

    fn matches_host(&self, host: &str) -> bool {
        if host.is_empty() {
            return false;
        }
        match self {
            Self::Empty => false,
            Self::Small(sites) => sites.iter().any(|s| host_matches_awake_site(host, s)),
            Self::Set(sites) => {
                if sites.contains(host) {
                    return true;
                }
                let bytes = host.as_bytes();
                for (i, &byte) in bytes.iter().enumerate() {
                    if byte == b'.' && sites.contains(&host[i + 1..]) {
                        return true;
                    }
                }
                false
            }
        }
    }

    fn matches_url(&self, url: &str) -> bool {
        if matches!(self, Self::Empty) {
            return false;
        }
        if let Some(host) = borrowed_http_host(url) {
            return self.matches_host(host);
        }
        let host = bay_core::input::url::host_of(url);
        self.matches_host(&host)
    }
}

/// Pre-indexed sweep lookup tables built once per `candidates` / `freeze_candidates` / `next_freeze_due`
/// call to avoid O(L × (G + S + D + A)) nested scans across loaded tabs.
struct SweepIndex<'a> {
    split_tabs: HashSet<&'a str>,
    active_download_urls: HashSet<&'a str>,
    pinned_group_tabs: HashSet<&'a str>,
    awake: AwakeSites<'a>,
}

impl<'a> SweepIndex<'a> {
    fn new(b: &'a Browser, include_pinned_groups: bool) -> Self {
        let split_tabs = if b.splits.is_empty() {
            HashSet::new()
        } else {
            b.splits
                .values()
                .flat_map(|s| s.tab_ids.iter().map(String::as_str))
                .collect()
        };
        let active_download_urls = if b.downloads.is_empty() {
            HashSet::new()
        } else {
            b.downloads
                .iter()
                .filter(|d| d.state == "downloading")
                .filter_map(|d| d.tab_url.as_deref())
                .collect()
        };
        let pinned_group_tabs = if !include_pinned_groups || b.groups.is_empty() {
            HashSet::new()
        } else {
            b.groups
                .values()
                .filter(|g| g.pinned)
                .flat_map(|g| g.tab_ids.iter().map(String::as_str))
                .collect()
        };
        let awake = AwakeSites::from_browser(b);
        Self {
            split_tabs,
            active_download_urls,
            pinned_group_tabs,
            awake,
        }
    }

    fn in_pinned_container(&self, tab: &bay_state::model::Tab) -> bool {
        tab.pinned_page() || self.pinned_group_tabs.contains(tab.id.as_str())
    }

    fn has_keep_alive_reason(&self, b: &Browser, id: &str, tab: &bay_state::model::Tab) -> bool {
        if tab.url.is_empty() || bay_state::model::internal_page_of(&tab.url).is_some() {
            return true;
        }
        if tab.peek_of.is_some() || tab.new_tab_history.is_some() {
            return true;
        }
        if let Some(live) = b.live.get(id)
            && (live.playing_audio || live.is_loading)
        {
            return true;
        }
        if !self.split_tabs.is_empty() && self.split_tabs.contains(id) {
            return true;
        }
        if !self.active_download_urls.is_empty()
            && self.active_download_urls.contains(tab.url.as_str())
        {
            return true;
        }
        if b.tab_engine_str(id) == bay_state::store::WEBKIT {
            return true;
        }
        false
    }
}

/// Whether the site is kept awake (Settings › awake sites): its host, or one it's under.
pub fn site_kept_awake(b: &Browser, url: &str) -> bool {
    let Some(sites) = b.settings.value("awakeSites").and_then(|v| v.as_array()) else {
        return false;
    };
    if sites.is_empty() {
        return false;
    }
    if let Some(host) = borrowed_http_host(url) {
        return !host.is_empty()
            && sites
                .iter()
                .filter_map(|s| s.as_str())
                .any(|s| host_matches_awake_site(host, s));
    }
    let host = bay_core::input::url::host_of(url);
    !host.is_empty()
        && sites
            .iter()
            .filter_map(|s| s.as_str())
            .any(|s| host_matches_awake_site(&host, s))
}

/// Rechecks the current protections after the page answers its unsaved-input check.
/// An explicit request may sleep kept or pinned tabs, but never a shown or busy page.
pub fn sleep_allowed(b: &Browser, id: &str, automatic: bool, _pressure: Pressure) -> bool {
    let Some(tab) = b.tabs.get(id) else {
        return false;
    };
    !shown_tabs(b).contains(id)
        && keep_alive_reason(b, id).is_none()
        && (!automatic
            || (tab.kept != Some(true)
                && !b.in_pinned_container(id)
                && !site_kept_awake(b, &tab.url)))
}

/// The lifecycle's clocks: the app's active time, and when each tab went out of sight on it.
#[derive(Default)]
pub struct Lifecycle {
    active: bool,
    active_since: f64,
    active_total: f64,
    hidden_at: HashMap<String, f64>,
    hidden_wall_at: HashMap<String, f64>,
    last_shown: HashSet<String>,
    /// Tabs whose page Chrome discarded (asleep), until it's ready again.
    pub discarded: HashSet<String>,
    /// Per-tab protection lasts until close, independent of archive and pin settings.
    pub kept_awake: HashSet<String>,
    /// Hidden tabs whose page is currently frozen (`WebContents::SetPageFrozen(true)`).
    pub frozen: HashSet<String>,
    pub system: System,
}

impl Lifecycle {
    pub fn new(now: f64) -> Self {
        Self {
            active: true,
            active_since: now,
            ..Default::default()
        }
    }

    /// A discarded view can replay an empty icon while it has no live document.
    /// Only a ready page can remove the tab's last known icon.
    pub fn accept_page_event(&mut self, id: &str, event: &PageEvent) -> bool {
        match event {
            PageEvent::Discarded { .. } => {
                self.discarded.insert(id.to_owned());
            }
            PageEvent::Ready { .. } => {
                self.discarded.remove(id);
            }
            PageEvent::Favicon(url) if url.is_empty() => return !self.discarded.contains(id),
            _ => {}
        }
        true
    }

    /// The app's active time: idle time counts only while Bay is in front.
    pub fn active_clock(&self, now: f64) -> f64 {
        self.active_total
            + if self.active {
                now - self.active_since
            } else {
                0.
            }
    }

    pub fn set_active(&mut self, active: bool, now: f64) {
        if active == self.active {
            return;
        }
        if self.active {
            self.active_total += now - self.active_since;
        } else {
            self.active_since = now;
        }
        self.active = active;
    }

    /// The tabs that went out of sight start their idle time; those in sight have none (trackShown).
    pub fn track_shown<'a>(
        &mut self,
        b: &Browser,
        loaded: impl IntoIterator<Item = &'a String>,
        now: f64,
    ) {
        let shown = shown_tabs(b);
        let clock = self.active_clock(now);
        for id in self.last_shown.difference(&shown) {
            self.hidden_at.insert(id.clone(), clock);
            self.hidden_wall_at.insert(id.clone(), now);
        }
        for id in &shown {
            self.hidden_at.remove(id);
            self.hidden_wall_at.remove(id);
            self.frozen.remove(id);
        }
        for id in loaded {
            if !shown.contains(id) && !self.discarded.contains(id) {
                self.hidden_at.entry(id.clone()).or_insert(clock);
                self.hidden_wall_at.entry(id.clone()).or_insert(now);
            }
        }
        self.hidden_at.retain(|id, _| b.tabs.contains_key(id));
        self.hidden_wall_at.retain(|id, _| b.tabs.contains_key(id));
        self.discarded.retain(|id| b.tabs.contains_key(id));
        self.kept_awake.retain(|id| b.tabs.contains_key(id));
        self.frozen.retain(|id| b.tabs.contains_key(id));
        self.last_shown = shown;
    }

    fn recent_ids(b: &Browser, count: usize) -> HashSet<&str> {
        if count == 0 {
            return HashSet::new();
        }
        // Keep the top `count` most recently active tabs in O(T * count) without sorting all tabs.
        let mut top: Vec<(&str, f64)> = Vec::with_capacity(count);
        for t in b.tabs.values().filter(|t| !t.url.is_empty()) {
            let at = t.last_active_at.0;
            if top.len() < count {
                let pos = top
                    .iter()
                    .position(|(_, prev)| at.total_cmp(prev).is_gt())
                    .unwrap_or(top.len());
                top.insert(pos, (t.id.as_str(), at));
            } else if at.total_cmp(&top[count - 1].1).is_gt() {
                let pos = top
                    .iter()
                    .position(|(_, prev)| at.total_cmp(prev).is_gt())
                    .unwrap_or(count - 1);
                top.pop();
                top.insert(pos, (t.id.as_str(), at));
            }
        }
        top.into_iter().map(|(id, _)| id).collect()
    }

    fn freeze_eligible(
        &self,
        b: &Browser,
        media: &MediaState,
        id: &str,
        recent: &HashSet<&str>,
        shown: &HashSet<String>,
        index: &SweepIndex<'_>,
    ) -> bool {
        if shown.contains(id)
            || self.discarded.contains(id)
            || self.kept_awake.contains(id)
            || self.frozen.contains(id)
            || recent.contains(id)
        {
            return false;
        }
        let Some(t) = b.tabs.get(id) else {
            return false;
        };
        if index.awake.matches_url(&t.url) || index.has_keep_alive_reason(b, id, t) {
            return false;
        }
        media.keep_alive_reason(id).is_none()
    }

    /// Hidden loaded tabs past the recent few that have been out of sight long enough to freeze.
    pub fn freeze_candidates(
        &self,
        b: &Browser,
        media: &MediaState,
        loaded: &[String],
        now: f64,
    ) -> Vec<String> {
        if loaded.is_empty() {
            return Vec::new();
        }
        let shown = shown_tabs(b);
        let recent = Self::recent_ids(b, FREEZE_RECENT);
        let index = SweepIndex::new(b, false);
        loaded
            .iter()
            .filter(|id| {
                self.hidden_wall_at
                    .get(*id)
                    .is_some_and(|at| now - at >= FREEZE_AFTER_MS)
                    && self.freeze_eligible(b, media, id, &recent, &shown, &index)
            })
            .cloned()
            .collect()
    }

    /// The earliest wall-clock timestamp when an unfrozen hidden tab becomes eligible to freeze. It counts exactly the
    /// tabs `freeze_candidates` would return then: one it never returns would stay due and keep the app awake.
    pub fn next_freeze_due(
        &self,
        b: &Browser,
        media: &MediaState,
        loaded: &[String],
        now: f64,
    ) -> Option<f64> {
        if loaded.is_empty() {
            return None;
        }
        let shown = shown_tabs(b);
        let recent = Self::recent_ids(b, FREEZE_RECENT);
        let index = SweepIndex::new(b, false);
        let mut best: Option<f64> = None;
        for id in loaded {
            let Some(&at) = self.hidden_wall_at.get(id) else {
                continue;
            };
            let due = (at + FREEZE_AFTER_MS).max(now);
            if best.is_some_and(|b_due| due >= b_due) {
                continue;
            }
            if self.freeze_eligible(b, media, id, &recent, &shown, &index) {
                best = Some(due);
                if due <= now {
                    break;
                }
            }
        }
        best
    }

    /// Visibility from the latest track_shown pass, including splits and peeks.
    pub fn is_shown(&self, id: &str) -> bool {
        self.last_shown.contains(id)
    }

    /// Number of currently tracked hidden loaded tabs.
    pub fn hidden_count(&self) -> usize {
        self.hidden_at.len()
    }

    /// The tabs to try putting to sleep now, oldest out of sight first, at most a sweep's worth (sweep).
    pub fn candidates(&self, b: &Browser, loaded: &[String], now: f64) -> Vec<String> {
        if loaded.is_empty() {
            return Vec::new();
        }
        let (mut idle_ms, mut recent) = policy_for(self.system.physical_memory);
        match self.system.pressure {
            Pressure::Critical => {
                idle_ms = 0.;
                recent = 0;
            }
            Pressure::Warning => {
                idle_ms /= 4.;
                recent = recent.min(2);
            }
            Pressure::Normal => {}
        }
        let recent = Self::recent_ids(b, recent);
        let shown = shown_tabs(b);
        let index = SweepIndex::new(b, true);
        let clock = self.active_clock(now);
        // Collect cheap-filtered candidates and sort oldest-first so we only run host/engine checks
        // until we have `PER_SWEEP` eligible tabs.
        let mut ranked: Vec<(f64, &str)> = loaded
            .iter()
            .filter_map(|id| {
                let id_str = id.as_str();
                if shown.contains(id_str)
                    || self.discarded.contains(id_str)
                    || self.kept_awake.contains(id_str)
                    || recent.contains(id_str)
                {
                    return None;
                }
                let at = self.hidden_at.get(id_str).copied().unwrap_or(clock);
                if clock - at < idle_ms {
                    return None;
                }
                Some((at, id_str))
            })
            .collect();
        ranked.sort_by(|a, c| a.0.total_cmp(&c.0));
        let mut out = Vec::with_capacity(PER_SWEEP.min(ranked.len()));
        for (_, id_str) in ranked {
            let Some(t) = b.tabs.get(id_str) else {
                continue;
            };
            if t.kept == Some(true)
                || index.in_pinned_container(t)
                || index.awake.matches_url(&t.url)
                || index.has_keep_alive_reason(b, id_str, t)
            {
                continue;
            }
            out.push(id_str.to_owned());
            if out.len() >= PER_SWEEP {
                break;
            }
        }
        out
    }

    /// The tabs to reopen in the background at launch: the most recent few of the last day, on a Mac with the memory
    /// and power for them (recentTabsToReload).
    pub fn recent_to_reload(&self, b: &Browser, now: f64) -> Vec<String> {
        let s = self.system;
        let gb = s.physical_memory as f64 / (1u64 << 30) as f64;
        let busy = s.on_battery || s.low_power || s.pressure != Pressure::Normal;
        let count = if busy {
            0
        } else if gb >= 32. {
            4
        } else if gb >= 16. {
            3
        } else if gb >= 8. {
            1
        } else {
            0
        };
        let shown = shown_tabs(b);
        let since = now - 24. * 60. * 60_000.;
        let mut tabs: Vec<&bay_state::model::Tab> = b
            .tabs
            .values()
            .filter(|t| {
                !t.url.is_empty()
                    && t.navigation.is_none()
                    && t.adopt_id.is_none()
                    && !t.is_unloaded()
                    && !shown.contains(&t.id)
                    && bay_state::model::internal_page_of(&t.url).is_none()
                    && t.last_active_at.0 >= since
                    && b.windows
                        .get(&t.window_id)
                        .is_some_and(|w| w.space_id == t.space_id)
            })
            .collect();
        tabs.sort_by(|a, c| c.last_active_at.0.total_cmp(&a.last_active_at.0));
        tabs.into_iter().take(count).map(|t| t.id.clone()).collect()
    }
}

/// Hold the slot through the engine's discarded event. A hung renderer or a refused
/// discard may never answer. A unique ticket prevents late callbacks affecting the next turn.
#[derive(Default)]
pub struct SleepQueue {
    waiting: VecDeque<(String, bool)>,
    active: Option<ActiveSleep>,
    ticket: u64,
}

struct ActiveSleep {
    id: String,
    ticket: u64,
    due: f64,
    phase: SleepPhase,
}

#[derive(PartialEq)]
enum SleepPhase {
    Checking,
    DiscardSent,
    WakeWhenDiscarded,
}

impl SleepQueue {
    pub fn push(&mut self, id: &str, automatic: bool) {
        if let Some(active) = self.active.as_mut().filter(|a| a.id == id) {
            if !automatic && active.phase == SleepPhase::WakeWhenDiscarded {
                active.phase = SleepPhase::DiscardSent;
            }
            return;
        }
        if let Some((_, queued)) = self.waiting.iter_mut().find(|(tab, _)| tab == id) {
            *queued &= automatic;
        } else {
            self.waiting.push_back((id.to_owned(), automatic));
        }
    }

    pub fn next(&mut self, now: f64) -> Option<(String, bool, u64)> {
        if self.due().is_some_and(|due| now <= due) {
            return None;
        }
        self.active = None;
        let (id, automatic) = self.waiting.pop_front()?;
        self.ticket += 1;
        self.active = Some(ActiveSleep {
            id: id.clone(),
            ticket: self.ticket,
            due: now + 5000.,
            phase: SleepPhase::Checking,
        });
        Some((id, automatic, self.ticket))
    }

    pub fn due(&self) -> Option<f64> {
        self.active.as_ref().map(|a| a.due)
    }

    pub fn current(&self, id: &str, ticket: u64) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| a.id == id && a.ticket == ticket && a.phase == SleepPhase::Checking)
    }

    pub fn discard_sent(&mut self, id: &str, ticket: u64) {
        if let Some(active) = self
            .active
            .as_mut()
            .filter(|a| a.id == id && a.ticket == ticket)
        {
            active.phase = SleepPhase::DiscardSent;
        }
    }

    /// A pending check can be cancelled. A discard already sent to Chromium
    /// must be allowed to finish before a reload can safely wake the page.
    pub fn wake(&mut self, id: &str) {
        if let Some(active) = self
            .active
            .as_mut()
            .filter(|a| a.id == id && a.phase != SleepPhase::Checking)
        {
            active.phase = SleepPhase::WakeWhenDiscarded;
        } else {
            self.cancel(id);
        }
    }

    /// Returns whether a wake superseded this discard.
    pub fn discarded(&mut self, id: &str) -> bool {
        let wake = self
            .active
            .as_ref()
            .is_some_and(|a| a.id == id && a.phase == SleepPhase::WakeWhenDiscarded);
        self.cancel(id);
        wake
    }

    pub fn cancel(&mut self, id: &str) {
        self.waiting.retain(|(tab, _)| tab != id);
        if self.active.as_ref().is_some_and(|a| a.id == id) {
            self.active = None;
        }
    }
}

/// Return only a reason code. No form content crosses the page boundary.
pub const UNSAVED_INPUT_CHECK: &str = r#"
const protection = (win) => {
  const doc = win.document;
  if (typeof win.onbeforeunload === "function") return "draft";
  const activity = win.__bayActivity?.read();
  if (activity) {
    if (activity.transfer) return "transfer";
    if (activity.call || activity.pip || activity.media) return "media";
    if (activity.draft) return "draft";
  } else {
    for (const field of doc.querySelectorAll("input,textarea,select,[contenteditable]")) {
      if (field.disabled || field.readOnly) continue;
      if (field.files?.length) return "transfer";
      if (field.isContentEditable && field.textContent.trim()) return "draft";
      if (field.matches("input[type=checkbox],input[type=radio]")) {
        if (field.checked !== field.defaultChecked) return "draft";
      } else if (field.matches("textarea,input:not([type=hidden])") && field.value !== field.defaultValue) {
        return "draft";
      } else if (field.matches("select") && Array.from(field.options).some(o => o.selected !== o.defaultSelected)) {
        return "draft";
      }
    }
  }
  if (doc.pictureInPictureElement || Array.from(doc.querySelectorAll("audio,video"))
      .some(el => el.srcObject?.active || (!el.paused && !el.ended))) return "media";
  for (let i = 0; i < win.frames.length; i++) {
    try {
      const reason = protection(win.frames[i]);
      if (reason) return reason;
    } catch (_) { /* Cross-origin frames are covered by the engine's media signals. */ }
  }
  return "";
};
post("result", JSON.stringify(protection(window) || "idle"));"#;

#[cfg(test)]
mod tests {
    use super::*;
    use bay_state::store::{Clock, CreateWindow, NewTab, resolve_typed};
    use serde_json::json;
    use std::cell::Cell;

    #[test]
    fn awake_sites_zero_alloc_and_set_match_subdomains_and_edge_cases() {
        let mut b =
            Browser::with_clock(resolve_typed, Clock::Manual(Cell::new(1_760_000_000_000.0)));
        // Small (<= 4 sites)
        b.update_settings([("awakeSites".into(), json!(["example.com", "docs.rs"]))]);
        let small = AwakeSites::from_browser(&b);
        for (url, expected) in [
            ("https://example.com/path", true),
            ("https://www.example.com/path", true),
            ("https://sub.a.example.com/", true),
            ("https://OTHER.COM:8443/x", false),
            ("https://SUB.EXAMPLE.COM:8443/x", true),
            ("https://notexample.com/", false),
            ("https://example.com.evil.org/", false),
            ("https://docs.rs/serde", true),
            ("https://api.docs.rs/", true),
            ("about:blank", false),
            ("", false),
        ] {
            assert_eq!(site_kept_awake(&b, url), expected, "site_kept_awake({url})");
            assert_eq!(small.matches_url(url), expected, "AwakeSites::Small({url})");
        }

        // Large (> 4 sites -> HashSet suffix walk)
        b.update_settings([(
            "awakeSites".into(),
            json!([
                "example.com",
                "docs.rs",
                "alpha.io",
                "beta.io",
                "gamma.io",
                "delta.io"
            ]),
        )]);
        let large = AwakeSites::from_browser(&b);
        for (url, expected) in [
            ("https://example.com/path", true),
            ("https://www.example.com/path", true),
            ("https://deep.sub.example.com/a/b", true),
            ("https://WWW.GAMMA.IO:443/x", true),
            ("https://notexample.com/", false),
            ("https://example.com.evil.org/", false),
            ("https://other.org/", false),
        ] {
            assert_eq!(site_kept_awake(&b, url), expected, "site_kept_awake({url})");
            assert_eq!(large.matches_url(url), expected, "AwakeSites::Set({url})");
        }
    }

    #[test]
    fn sweep_index_respects_pinned_groups_splits_downloads_and_freeze_due_order() {
        let mut b =
            Browser::with_clock(resolve_typed, Clock::Manual(Cell::new(1_760_000_000_000.0)));
        let w = b.create_window(CreateWindow {
            url: Some("https://shown.test".into()),
            ..Default::default()
        });
        let mut tabs = Vec::new();
        for i in 0..15usize {
            b.advance(10.0);
            tabs.push(
                b.new_tab(
                    &w,
                    NewTab {
                        url: Some(format!("https://t{i}.test/page")),
                        background: true,
                        ..Default::default()
                    },
                )
                .unwrap(),
            );
        }
        // Pinned group containing tabs[0], tabs[1]
        let gid = b
            .create_group(&tabs[0..2], Some("Pinned"), None, None)
            .unwrap();
        b.groups[&gid].pinned = true;
        // Split containing tabs[2], tabs[3]
        let _ = b.create_split(&tabs[2..4], "horizontal");
        // Active download on tabs[4]
        b.downloads.push(
            serde_json::from_value(json!({
                "id": "dl-1",
                "state": "downloading",
                "tabUrl": b.tabs[&tabs[4]].url,
            }))
            .unwrap(),
        );
        // Awake site on tabs[5] (with > 4 awake sites to exercise HashSet path)
        b.update_settings([(
            "awakeSites".into(),
            json!(["a.test", "b.test", "c.test", "d.test", "t5.test"]),
        )]);

        let mut life = Lifecycle::new(0.0);
        life.system.pressure = Pressure::Critical;
        // Stagger hidden times: tabs[10] hidden earliest (at 100), tabs[6..9] at 500
        life.track_shown(&b, std::slice::from_ref(&tabs[10]), 100.0);
        life.track_shown(&b, &tabs, 500.0);

        let sleepy = life.candidates(&b, &tabs, 1000.0);
        assert_eq!(sleepy.len(), PER_SWEEP);
        assert_eq!(sleepy[0], tabs[10], "oldest hidden tab must sleep first");
        for protected in &tabs[0..6] {
            assert!(
                !sleepy.contains(protected),
                "protected tab {protected} must not sleep"
            );
        }

        let media = MediaState::default();
        assert_eq!(
            life.next_freeze_due(&b, &media, &tabs, 200.0),
            Some(100.0 + FREEZE_AFTER_MS),
            "next_freeze_due finds earliest eligible tab"
        );
        assert_eq!(
            life.next_freeze_due(&b, &media, &tabs, 100.0 + FREEZE_AFTER_MS + 50.0),
            Some(100.0 + FREEZE_AFTER_MS + 50.0),
            "already-due tab clamps to now and short-circuits"
        );
    }
}
