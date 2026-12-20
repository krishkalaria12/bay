//! Bounded, per-period counters. All timestamps are elapsed milliseconds from
//! the same host-provided monotonic clock. No page identifiers are serialized.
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
        let n = self.0.entry(field).or_default();
        *n = n.saturating_add(1);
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

const BANDS: [&str; 5] = ["under_17", "under_33", "under_50", "under_100", "over_100"];
#[derive(Default)]
struct Histogram {
    n: u64,
    bands: [u64; 5],
    max: u64,
    // Millisecond precision up to 100 ms, then geometric steps. This keeps
    // memory fixed regardless of frame count and session duration.
    quantiles: BTreeMap<u64, u64>,
}
impl Histogram {
    fn record(&mut self, ms: u64) {
        self.n += 1;
        self.max = self.max.max(ms);
        let band = [17, 33, 50, 100].partition_point(|&n| ms >= n);
        self.bands[band] += 1;
        let resolution = (ms / 100)
            .max(1)
            .checked_next_power_of_two()
            .unwrap_or(1 << 63);
        *self
            .quantiles
            .entry(ms / resolution * resolution)
            .or_default() += 1;
    }
    fn percentile(&self, p: u64) -> u64 {
        let mut rank = (self.n * p).div_ceil(100);
        for (&ms, &count) in &self.quantiles {
            if rank <= count {
                return ms;
            }
            rank -= count;
        }
        self.max
    }
    fn append(&self, prefix: &str, out: &mut Map<String, Value>) {
        if self.n == 0 {
            return;
        }
        for (band, count) in BANDS.iter().zip(self.bands) {
            if count > 0 {
                out.insert(format!("{prefix}_{band}"), count.into());
            }
        }
        out.insert(format!("{prefix}_n"), self.n.into());
        out.insert(format!("{prefix}_max_ms"), self.max.into());
        if prefix.starts_with("journey_") {
            for p in [50, 95] {
                out.insert(format!("{prefix}_p{p}_ms"), self.percentile(p).into());
            }
        }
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
/// Peaks for submitted frames by window type. Stage timings use microseconds
/// because most frames spend less than a millisecond in individual stages.
#[derive(Default)]
struct Stages {
    n: u64,
    peaks: [u64; 4],
}

#[derive(Default)]
pub struct Performance {
    stalls: BTreeMap<&'static str, u64>,
    longest: u64,
    frames: Histogram,
    stages: BTreeMap<&'static str, Stages>,
    late: u64,
    dropped: u64,
    input: Histogram,
    scrolls: u64,
    scroll_stalls: u64,
    pinches: u64,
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
    pub fn frame(&mut self, kind: &'static str, ms: u64, stages_us: [u64; 4], late: bool) {
        self.frames.record(ms);
        let stages = self.stages.entry(kind).or_default();
        stages.n += 1;
        for (peak, value) in stages.peaks.iter_mut().zip(stages_us) {
            *peak = (*peak).max(value);
        }
        self.late += u64::from(late);
    }
    pub fn dropped(&mut self) {
        self.dropped += 1;
    }
    pub fn input(&mut self, ms: u64, pinch: bool) {
        self.input.record(ms);
        if pinch {
            self.pinches += 1;
        } else {
            self.scrolls += 1;
            self.scroll_stalls += u64::from(stall_bucket(ms).is_some());
        }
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
        std::mem::take(&mut self.frames).append("frame", &mut out);
        std::mem::take(&mut self.input).append("frame_input", &mut out);
        for (kind, stages) in std::mem::take(&mut self.stages) {
            out.insert(format!("frame_{kind}_n"), stages.n.into());
            for (phase, peak) in ["layout", "prepaint", "paint", "present"]
                .into_iter()
                .zip(stages.peaks)
            {
                out.insert(format!("frame_{kind}_{phase}_max_us"), peak.into());
            }
        }
        for (key, count) in [
            ("frame_late", &mut self.late),
            ("frame_dropped", &mut self.dropped),
            ("frame_scrolls", &mut self.scrolls),
            ("frame_scroll_stalls", &mut self.scroll_stalls),
            ("frame_pinches", &mut self.pinches),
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
    fn presentation_is_separate_from_input_latency() {
        let mut p = Performance::default();
        p.frame("browser", 20, [10, 11, 12, 13], true);
        p.frame("browser", 5, [15, 3, 6, 10], false);
        p.input(95, true);
        p.dropped();
        let summary = p.take();
        assert_eq!(summary["frame_late"], 1);
        assert_eq!(summary["frame_dropped"], 1);
        assert_eq!(summary["frame_browser_layout_max_us"], 15);
        assert_eq!(summary["frame_browser_paint_max_us"], 12);
        assert_eq!(summary["frame_input_under_100"], 1);
        assert_eq!(summary["frame_pinches"], 1);
        assert_eq!(summary["frame_n"], 2);
        assert_eq!(p.take(), json!({}));
    }
    #[test]
    fn slow_scroll_frames_exclude_pinches_and_reset() {
        let mut p = Performance::default();
        p.input(249, false);
        p.input(250, false);
        p.input(1050, false);
        p.input(1050, true);
        let summary = p.take();
        assert_eq!(summary["frame_scrolls"], 3);
        assert_eq!(summary["frame_scroll_stalls"], 2);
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
        assert_eq!(out["journey_switch_p50_ms"], 50);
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
}
