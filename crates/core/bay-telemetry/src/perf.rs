//! Bounded, per-period counters. All timestamps are elapsed milliseconds from
//! the same host-provided monotonic clock. No page identifiers are serialized.
mod activation;
pub use activation::Activation;
use serde_json::{Map, Value};
use std::collections::BTreeMap;

pub const FREEZE_MS: u64 = 400;
pub const MAX_FREEZES: u8 = 5;
pub fn stall_bucket(ms: u64) -> Option<&'static str> {
    Some(match ms {
        0..250 => return None,
        250..500 => "250_500",
        500..1000 => "500_1000",
        1000..2000 => "1000_2000",
        2000..5000 => "2000_5000",
        5000..10000 => "5000_10000",
        _ => "over_10000",
    })
}

#[derive(Default)]
pub struct Counts(BTreeMap<&'static str, u64>);
impl Counts {
    pub fn hit(&mut self, field: &'static str) {
        self.add(field, 1);
    }
    pub fn add(&mut self, field: &'static str, count: u64) {
        if count == 0 {
            return;
        }
        let n = self.0.entry(field).or_default();
        *n = n.saturating_add(count);
    }
    pub fn command(&mut self, command: &str) {
        // Never retain arguments, page names, arbitrary plugin command IDs or text.
        let field = match command {
            "closeTab" | "closeOtherTabs" | "closeAllTabs" => "tabs_closed",
            "togglePin" | "togglePinRow" => "tabs_pinned",
            "moveTabDown" | "moveTabUp" | "moveTabToSpace" | "moveTabToWindow" => "tabs_moved",
            "duplicateTab" => "tabs_duplicated",
            "toggleSidebar" => "sidebar_toggled",
            "switchSpace" | "nextSpace" | "previousSpace" => "spaces_switched",
            "openSplitPane" => "splits_opened",
            "focusCommandBar" | "searchTabs" => "command_bar_opened",
            "newLittleBay" => "little_windows_opened",
            "newEasel" => "easels_created",
            "openLibrary" => "library_opened",
            "importBrowserData" => "import_opened",
            "openExtension" | "manageExtensions" => "extensions_opened",
            "downloads" => "downloads_opened",
            "toggleMute" => "media_toggled",
            "bookmarkPage" | "bookmarkAllTabs" | "addBookmarkToFolder" => "bookmarks_added",
            "toggleBookmarksBar" | "setBookmarksBar" => "bookmarks_bar_toggled",
            "newGroupWithTabs" => "groups_created",
            "openSettings" => "settings_opened",
            "devTools" | "toggleDevTools" | "javaScriptConsole" => "tools_opened",
            "reopenClosedTab" | "restoreClosed" => "tabs_reopened",
            "reload" | "forceReload" => "pages_reloaded",
            "keyboardShortcuts" => "shortcuts_opened",
            "capture" | "captureFullPage" | "capturePortrait" => "screenshots_taken",
            _ => return,
        };
        self.hit(field);
    }
    pub fn take(&mut self) -> Value {
        Value::Object(
            std::mem::take(&mut self.0)
                .into_iter()
                .map(|(k, n)| (k.to_owned(), n.into()))
                .collect(),
        )
    }
}

#[derive(Default)]
struct Histogram {
    n: u64,
    // Millisecond precision up to 100 ms, then geometric steps. This keeps
    // memory fixed regardless of the number of completed journeys.
    quantiles: BTreeMap<u64, u64>,
}
impl Histogram {
    fn record(&mut self, ms: u64) {
        self.n += 1;
        let resolution = (ms / 100)
            .max(1)
            .checked_next_power_of_two()
            .unwrap_or(1 << 63);
        *self
            .quantiles
            .entry(ms / resolution * resolution)
            .or_default() += 1;
    }
    fn p95(&self) -> u64 {
        let mut rank = (self.n * 95).div_ceil(100);
        for (&ms, &count) in &self.quantiles {
            if rank <= count {
                return ms;
            }
            rank -= count;
        }
        unreachable!("the quantile counts sum to the sample count")
    }
    fn append(&self, prefix: &str, out: &mut Map<String, Value>) {
        out.insert(format!("{prefix}_n"), self.n.into());
        out.insert(format!("{prefix}_p95_ms"), self.p95().into());
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Journey {
    Switch,
    NewTab,
    Navigate,
    Omnibox,
}
impl Journey {
    fn label(self) -> &'static str {
        match self {
            Self::Switch => "journey_switch",
            Self::NewTab => "journey_new_tab",
            Self::Navigate => "journey_navigate",
            Self::Omnibox => "journey_omnibox",
        }
    }
    fn timeout(self) -> u64 {
        match self {
            Self::Switch => 20_000,
            Self::NewTab => 60_000,
            Self::Navigate => 30_000,
            Self::Omnibox => 5000,
        }
    }
}
#[derive(Default)]
pub struct Performance {
    stalls: BTreeMap<&'static str, u64>,
    longest: u64,
    frames: u64,
    frame_max_ms: u64,
    late: u64,
    dropped: u64,
    scrolls: u64,
    scroll_stalls: u64,
    pending: BTreeMap<Journey, u64>,
    journeys: BTreeMap<Journey, Histogram>,
}

impl Performance {
    pub fn begin(&mut self, kind: Journey, at: u64) {
        self.pending.insert(kind, at);
    }
    pub fn finish(&mut self, kind: Journey, at: u64) {
        if let Some(start) = self.pending.remove(&kind)
            && let Some(ms) = at.checked_sub(start)
            && ms <= kind.timeout()
        {
            self.journeys.entry(kind).or_default().record(ms);
        }
    }
    pub fn frame(&mut self, ms: u64, late: bool) {
        self.frames += 1;
        self.frame_max_ms = self.frame_max_ms.max(ms);
        self.late += u64::from(late);
    }
    pub fn dropped(&mut self) {
        self.dropped += 1;
    }
    pub fn scroll(&mut self, ms: u64) {
        self.scrolls += 1;
        self.scroll_stalls += u64::from(stall_bucket(ms).is_some());
    }
    pub fn stall(&mut self, ms: u64) {
        if let Some(bucket) = stall_bucket(ms) {
            *self.stalls.entry(bucket).or_default() += 1;
            self.longest = self.longest.max(ms);
        }
    }
    pub fn take(&mut self) -> Value {
        let mut out = Map::new();
        for (k, n) in std::mem::take(&mut self.stalls) {
            out.insert(format!("stall_{k}"), n.into());
        }
        if self.longest > 0 {
            out.insert(
                "stall_longest_ms".into(),
                std::mem::take(&mut self.longest).into(),
            );
        }
        if self.frames > 0 {
            out.insert("frame_n".into(), std::mem::take(&mut self.frames).into());
            out.insert(
                "frame_max_ms".into(),
                std::mem::take(&mut self.frame_max_ms).into(),
            );
        }
        for (key, count) in [
            ("frame_late", &mut self.late),
            ("frame_dropped", &mut self.dropped),
            ("frame_scrolls", &mut self.scrolls),
            ("frame_scroll_stalls", &mut self.scroll_stalls),
        ] {
            if *count > 0 {
                out.insert(key.into(), std::mem::take(count).into());
            }
        }
        for (kind, hist) in std::mem::take(&mut self.journeys) {
            hist.append(kind.label(), &mut out);
        }
        Value::Object(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn frames_and_scrolls_reset() {
        let mut p = Performance::default();
        p.frame(20, true);
        p.frame(5, false);
        p.dropped();
        p.scroll(249);
        p.scroll(250);
        p.scroll(1050);
        let summary = p.take();
        assert_eq!(
            summary,
            json!({"frame_n":2,"frame_max_ms":20,"frame_late":1,
            "frame_dropped":1,"frame_scrolls":3,"frame_scroll_stalls":2})
        );
        assert_eq!(
            crate::sanitize::clean_properties("perf_summary", &summary),
            Some(summary)
        );
        assert_eq!(p.take(), json!({}));
    }
    #[test]
    fn bucket_edges_and_reset() {
        let mut p = Performance::default();
        for ms in [249, 250, 499, 500, 1000, 2000, 5000, 10000] {
            p.stall(ms);
        }
        assert_eq!(
            p.take(),
            json!({"stall_250_500":2,"stall_500_1000":1,"stall_1000_2000":1,"stall_2000_5000":1,"stall_5000_10000":1,"stall_over_10000":1,"stall_longest_ms":10000})
        );
        assert_eq!(p.take(), json!({}));
    }
    #[test]
    fn journeys_expire_and_end_only_once() {
        let mut p = Performance::default();
        for ms in 1..=100 {
            p.begin(Journey::Switch, 100);
            p.finish(Journey::Switch, 100 + ms);
            p.finish(Journey::Switch, 100 + ms);
        }
        p.begin(Journey::Switch, 0);
        p.finish(Journey::Switch, 20001);
        let out = p.take();
        assert_eq!(out["journey_switch_n"], 100);
        assert_eq!(out["journey_switch_p95_ms"], 95);
    }
    #[test]
    fn command_counts_have_no_open_ended_keys() {
        let mut c = Counts::default();
        c.command("https://example.org");
        c.command("newTab|secret");
        c.command("openLibrary");
        assert_eq!(c.take(), json!({"library_opened":1}));
        assert_eq!(c.take(), json!({}));
    }
    #[test]
    fn add_accumulates_nonzero_counts_only() {
        let mut c = Counts::default();
        c.add("open_tabs_menu_tabs", 0);
        c.add("open_tabs_menu_tabs", 4);
        c.add("open_tabs_menu_favicons", 3);
        c.hit("open_tabs_menu_selected");
        assert_eq!(
            c.take(),
            json!({
                "open_tabs_menu_tabs": 4,
                "open_tabs_menu_favicons": 3,
                "open_tabs_menu_selected": 1
            })
        );
    }
}
