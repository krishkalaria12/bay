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
    let mut shown = HashSet::new();
    for id in b.windows.keys() {
        let Some(active) = b.active_tab_id(id, None) else {
            continue;
        };
        if let Some(split) = b.split_of(&active) {
            shown.extend(split.tab_ids.iter().cloned());
        }
        shown.insert(active);
        if let Some(peek) = b.shown_peek(id) {
            shown.insert(peek.tab_id.clone());
        }
    }
    shown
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

/// Whether the site is kept awake (Settings › awake sites): its host, or one it's under.
pub fn site_kept_awake(b: &Browser, url: &str) -> bool {
    let host = bay_core::input::url::host_of(url);
    if host.is_empty() {
        return false;
    }
    b.settings
        .value("awakeSites")
        .and_then(|v| v.as_array())
        .is_some_and(|sites| {
            sites
                .iter()
                .filter_map(|s| s.as_str())
                .any(|s| host == s || host.ends_with(&format!(".{s}")))
        })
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
                    .position(|(_, prev)| at > *prev)
                    .unwrap_or(top.len());
                top.insert(pos, (t.id.as_str(), at));
            } else if at > top[count - 1].1 {
                let pos = top
                    .iter()
                    .position(|(_, prev)| at > *prev)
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
    ) -> bool {
        let Some(t) = b.tabs.get(id) else {
            return false;
        };
        if shown.contains(id)
            || self.discarded.contains(id)
            || self.kept_awake.contains(id)
            || self.frozen.contains(id)
            || recent.contains(id)
            || site_kept_awake(b, &t.url)
        {
            return false;
        }
        keep_alive_reason(b, id).is_none() && media.keep_alive_reason(id).is_none()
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
        loaded
            .iter()
            .filter(|id| {
                self.freeze_eligible(b, media, id, &recent, &shown)
                    && self
                        .hidden_wall_at
                        .get(*id)
                        .is_some_and(|at| now - at >= FREEZE_AFTER_MS)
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
        loaded
            .iter()
            .filter(|id| self.freeze_eligible(b, media, id, &recent, &shown))
            .filter_map(|id| {
                self.hidden_wall_at
                    .get(id)
                    .map(|at| (at + FREEZE_AFTER_MS).max(now))
            })
            .reduce(f64::min)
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
        let mut by_recent: Vec<&bay_state::model::Tab> =
            b.tabs.values().filter(|t| !t.url.is_empty()).collect();
        by_recent.sort_by(|a, c| c.last_active_at.0.total_cmp(&a.last_active_at.0));
        let recent: HashSet<&str> = by_recent
            .iter()
            .take(recent)
            .map(|t| t.id.as_str())
            .collect();
        let shown = shown_tabs(b);
        let clock = self.active_clock(now);
        let mut out: Vec<String> = loaded
            .iter()
            .filter(|id| {
                let Some(t) = b.tabs.get(*id) else {
                    return false;
                };
                if t.kept == Some(true)
                    || b.in_pinned_container(id)
                    || shown.contains(*id)
                    || self.discarded.contains(*id)
                {
                    return false;
                }
                if self.kept_awake.contains(*id) || site_kept_awake(b, &t.url) {
                    return false;
                }
                let idle = clock - self.hidden_at.get(*id).copied().unwrap_or(clock);
                if recent.contains(id.as_str()) || idle < idle_ms {
                    return false;
                }
                keep_alive_reason(b, id).is_none()
            })
            .cloned()
            .collect();
        out.sort_by(|a, c| {
            self.hidden_at
                .get(a)
                .copied()
                .unwrap_or(clock)
                .total_cmp(&self.hidden_at.get(c).copied().unwrap_or(clock))
        });
        out.truncate(PER_SWEEP);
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
