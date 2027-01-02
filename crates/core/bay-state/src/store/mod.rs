//! The app's state while it runs and the commands that change it, specified by its tests (tests/store_*.rs).
//!
//! The TypeScript store returns a new state from each command; here a command changes the state in place. Where the
//! TypeScript reads the state from before a change (a closed tab's successor, say), the port reads it before changing
//! anything. Maps keep their insertion order, as a JavaScript object's string keys do, and removing keeps the rest in
//! order, so every "the first group holding this tab" finds the same group.

pub mod adaptive_dark;
mod archive;
mod bookmarks;
mod downloads;
mod engines;
mod folders;
mod groups;
mod history;
mod hydrate;
mod launch;
mod link_rules;
mod local_files;
mod model;
mod moves;
mod names;
mod openers;
mod organize;
mod pages;
mod peeks;
mod placing;
mod portable;
mod settings;
mod shared;
mod sidebar;
mod sidebar_undo;
mod space_copy;
mod spaces;
mod splits;
mod synced;
mod tabs;
mod tracked_map;
mod window_per_space;
mod window_ui;
mod windows;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use serde_json::{Map, Value};

use crate::downloads::RemovedDownload;
use crate::model::{
    BrowserWindow, ClosedGroup, ClosedTab, ClosedWindow, Download, Extra, LocalFilePin, Navigation,
    PinnedFolder, Space, SplitView, Tab, TabGroup,
};
use crate::session::Session;

pub use archive::{Archive, ArchiveSlot};
pub use bay_core::portable_space::MAX_SPLIT_PANES;
pub use bookmarks::{
    BookmarkDraft, BookmarkNode, BookmarkUndo, Bookmarks, RemovedBookmarks, Roots,
    bookmark_uuid_for, is_bookmark_uuid, root_ids_for,
};
pub use engines::{
    CHROMIUM, EngineSwitch, PROTECTED_VIDEO_SITES, WEBKIT, engine_name, engine_symbol,
    other_engine, protected_video_site, registrable_domain, site_domain_of, site_of, tab_pick,
};
pub use folders::{FolderMove, MAX_FOLDER_DEPTH, PinState, folder_depth, normalize_pinned_folders};
pub use groups::GroupPatch;
pub use history::{
    HistoryChange, HistoryEntry, HistoryRow, MAX_HISTORY, MAX_VISIT_TIMES, shown_in_history,
    without_visits_since,
};
pub use hydrate::{HydrateData, PageLabels, default_space};
pub use link_rules::{
    ExternalLinkRule, LinkDestination, LinkMatchType, matching_link_rule,
    normalize_external_link_rules, normalize_link_destination, validate_link_pattern,
};
pub use local_files::{FileDescriptor, local_file_path, normalize_local_files};
pub use model::{TabList, incognito_space_id, is_incognito_space, pinned_first, snapshot_tab};
pub use names::auto_group_name;
pub use names::host_of;
pub use names::tidy_tab_title;
pub use organize::{
    CLEAN_UP_AFTER_MS, GroupPlacement, MAX_CLEANED, PrivateSiteMutes, RECENT_TABS, TabTidyPlan,
    away_from_pin,
};
pub use pages::{LivePatch, TabPatch};
pub use peeks::{ClosedPeek, Peek};
pub use placing::TabPlacement;
pub use settings::{
    EngineInput, SYNCED_SETTINGS, SettingDescriptor, normalize_awake_site, site_from_input,
};
pub use shared::{ShareRefused, SharedItem, SharedLinkChanges};
pub use sidebar::{Entry, FolderLayoutIndex, SidebarEntries, StripEntry};
pub use sidebar_undo::{
    ActiveChange, Change, ListDelta, RemovedRun, SidebarEdit, TabDelta, TabFieldChange,
};
pub use space_copy::SpaceCopyUndo;
pub use spaces::{
    CleanupPolicy, Isolated, PositiveHours, SPACE_EMOJI, SpacePatch, engine_id_of,
    isolate_saved_spaces, profile_id_of, theme_of_color, unused_space_color, unused_space_look,
};
pub use splits::{OpenPane, PaneRefused, Slot, SplitSide, slots_of};
pub use synced::{SyncedPin, SyncedPinGroup, SyncedPins};
pub use tabs::{BATCH_LOADS, NewTab};
pub use tracked_map::TrackedMap;
pub use window_ui::{ClearedDownloads, FindState, MAX_DOWNLOADS, download_visible_in};
pub use windows::CreateWindow;

pub const DEFAULT_SPACE_ID: &str = "default";
pub const MAX_CLOSED_TABS: usize = 50;
pub const MAX_CLOSED_WINDOWS: usize = 10;
pub const MAX_CLOSED_GROUPS: usize = 20;
/// How long a deleted group can be brought back.
pub const DELETED_GROUP_MS: f64 = 7.0 * 86_400_000.0;

/// What typed text means as an address, with the settings' search engine (`resolve_typed`, the app's), or a test's.
pub type ResolveInput = fn(raw: &str, settings: &Settings) -> String;

/// @bay/core's `resolveInput` with the settings' search engine: an address as typed, fixed up, else a search.
pub fn resolve_typed(raw: &str, settings: &Settings) -> String {
    bay_core::input::url::resolve_input(raw, &settings.search_url_prefix())
}

/// Where the store's time comes from: the host's clock, in whole milliseconds as `Date.now()`, or a test's.
#[derive(Clone, Debug)]
pub enum Clock {
    Host(fn() -> f64),
    Manual(Cell<f64>),
}

impl Clock {
    fn now(&self) -> f64 {
        match self {
            Self::Host(now) => now(),
            Self::Manual(at) => at.get(),
        }
    }
}

/// A tab's page as the engine last reported it. Never saved.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabLive {
    pub is_loading: bool,
    /// The visible address still belongs to the site the tab is leaving.
    pub pending_site_change: bool,
    pub progress: f64,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub playing_audio: bool,
    pub theme_color: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ui {
    pub focused_window_id: Option<String>,
    /// Main and other windows, the most recently focused first.
    pub focus_order: Vec<String>,
}

/// The command bar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Panel {
    pub open: bool,
    pub initial_text: String,
    /// "newTab" or "navigate".
    pub mode: Option<String>,
    pub session_id: Option<String>,
    /// The group a new tab from it joins.
    pub group_id: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WindowUi {
    // Session-only, scoped to this window. Disappears with a private window.
    tab_trails: HashMap<String, bay_core::tab_trail::TabTrail>,
    pub panel: Panel,
    pub downloads_open: bool,
    /// A transfer explicitly revealed by a duplicate request, scoped to this panel opening.
    pub download_focus: Option<String>,
    /// The most recent live start in the focused window. List restoration never changes it.
    pub download_cue: Option<String>,
}

/// What the store asks of the engine: the app sends each to it (the engine ABI) and the engine reports back.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    DeleteHistoryUrls {
        profile: String,
        urls: Vec<String>,
    },
    ImportHistory {
        profile: String,
        rows: Vec<HistoryRow>,
    },
    /// An address the app opens itself (settings, the new tab panel), from this window.
    OpenAppUrl {
        url: String,
        window_id: String,
    },
    /// A private window closed while this download ran: it stops.
    CancelDownload {
        id: String,
        profile: String,
    },
    /// A private window closed: its WebKit pages' cookies and site data, kept in memory, go.
    EndPrivateSession {
        space_id: String,
    },
}

/// The app's settings, kept as the session wrote them: a setting reads its default when it isn't there, and every
/// setting this build doesn't read is written back unchanged.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings(pub Map<String, Value>);

impl Settings {
    /// The app's default settings. A window on macOS is glass, where the desktop can show through it.
    pub fn defaults() -> &'static Map<String, Value> {
        static DEFAULTS: std::sync::OnceLock<Map<String, Value>> = std::sync::OnceLock::new();
        DEFAULTS.get_or_init(|| {
            let mut defaults: Map<String, Value> =
                serde_json::from_str(include_str!("default_settings.json")).unwrap_or_default();
            if cfg!(target_os = "macos") {
                defaults.insert("windowMaterial".to_owned(), "glass".into());
            }
            defaults
        })
    }

    /// A setting as saved, else its default.
    pub fn value(&self, key: &str) -> Option<&Value> {
        self.0.get(key).or_else(|| Self::defaults().get(key))
    }

    pub fn str(&self, key: &str) -> Option<&str> {
        self.value(key).and_then(Value::as_str)
    }

    pub fn flag(&self, key: &str) -> Option<bool> {
        self.value(key).and_then(Value::as_bool)
    }

    pub fn set(&mut self, key: &str, value: impl Into<Value>) {
        self.0.insert(key.to_owned(), value.into());
    }

    pub fn default_space_id(&self) -> &str {
        self.str("defaultSpaceId").unwrap_or(DEFAULT_SPACE_ID)
    }

    /// New tabs go at the top of the list (the default) or the bottom.
    pub fn new_tabs_at_top(&self) -> bool {
        self.str("newTabPosition") != Some("bottom")
    }

    /// Controls only the tab indicator. Remembering the page position is independent.
    pub fn show_sidebar_reading_progress(&self) -> bool {
        self.flag("showSidebarReadingProgress") == Some(true)
    }

    /// ⌘-clicking a link opens it in a group with its opener.
    pub fn cmd_click_creates_tab_group(&self) -> bool {
        self.flag("cmdClickCreatesTabGroup").unwrap_or(false)
    }

    /// A launch shows a new tab (the default) rather than the last one.
    pub fn launch_shows_new_tab(&self) -> bool {
        self.str("launchTab") != Some("lastTab")
    }

    /// A deleted space's mentions go: it's no longer the default, a link rule's or a translation exception's.
    pub fn forget_space(&mut self, id: &str, fallback: &str) {
        if self.default_space_id() == id {
            self.set("defaultSpaceId", fallback);
        }
        for key in ["neverTranslateSites", "translationPairs"] {
            if let Some(Value::Object(sites)) = self.0.get_mut(key) {
                sites.shift_remove(id);
            }
        }
        let to_space = |v: &Value, space: &str| {
            v.get("kind").and_then(Value::as_str) == Some("space")
                && v.get("spaceId").and_then(Value::as_str) == Some(space)
        };
        if let Some(Value::Array(rules)) = self.0.get_mut("externalLinkRules") {
            rules.retain(|rule| !rule.get("destination").is_some_and(|d| to_space(d, id)));
        }
        if self
            .0
            .get("externalLinkDefault")
            .is_some_and(|d| to_space(d, id))
        {
            self.set(
                "externalLinkDefault",
                serde_json::json!({ "kind": "space", "spaceId": fallback }),
            );
        }
    }

    /// Every search engine (store/settings.ts searchEngines): the built-in ones, the custom ones, the old custom
    /// address, then extensions'.
    pub fn search_engines(&self) -> Vec<bay_core::input::engines::SearchEngine> {
        use bay_core::input::engines::SearchEngine;
        let list = |key: &str| {
            self.value(key)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        let field = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_owned);
        let mut engines = bay_core::input::engines::built_in_engines();
        engines.extend(list("customSearchEngines").iter().filter_map(|e| {
            Some(SearchEngine {
                id: field(e, "id")?,
                name: field(e, "name").unwrap_or_default(),
                keyword: field(e, "keyword").unwrap_or_default(),
                url: field(e, "url")?,
                suggest_url: field(e, "suggestUrl"),
                custom: true,
            })
        }));
        if let Some(legacy) = self.str("customSearchUrl").filter(|u| u.contains("%s")) {
            engines.push(SearchEngine {
                id: "custom".into(),
                name: "Custom".into(),
                keyword: "custom".into(),
                url: legacy.to_owned(),
                suggest_url: None,
                custom: true,
            });
        }
        let mut seen = HashSet::new();
        for e in &list("extensionSearchEngines") {
            if let (Some(id), Some(url)) = (field(e, "extensionId"), field(e, "url"))
                && seen.insert(id.clone())
            {
                engines.push(SearchEngine {
                    id: format!("extension:{id}"),
                    name: field(e, "name").unwrap_or_default(),
                    keyword: field(e, "keyword").unwrap_or_default(),
                    url,
                    suggest_url: field(e, "suggestUrl"),
                    custom: false,
                });
            }
        }
        engines
    }

    /// The default search engine: an extension's that controls it, else the chosen one, else the first (Google).
    pub fn search_engine(&self) -> bay_core::input::engines::SearchEngine {
        static BUILTIN: std::sync::OnceLock<Vec<bay_core::input::engines::SearchEngine>> =
            std::sync::OnceLock::new();
        let builtin = BUILTIN.get_or_init(bay_core::input::engines::built_in_engines);
        let controlling = self
            .value("extensionSearchEngines")
            .and_then(Value::as_array)
            .and_then(|list| {
                list.iter()
                    .find(|e| e.get("isDefault").and_then(Value::as_bool) == Some(true))
            })
            .and_then(|e| e.get("extensionId").and_then(Value::as_str));
        if let Some(ext_id) = controlling {
            let target = format!("extension:{ext_id}");
            let engines = self.search_engines();
            return engines
                .into_iter()
                .find(|e| e.id == target)
                .unwrap_or_else(|| builtin[0].clone());
        }
        let chosen = self.str("searchEngine");
        if let Some(chosen) = chosen {
            if let Some(found) = builtin.iter().find(|e| e.id == chosen) {
                return found.clone();
            }
            let engines = self.search_engines();
            if let Some(found) = engines.into_iter().find(|e| e.id == chosen) {
                return found;
            }
        }
        builtin[0].clone()
    }

    /// The default search engine's address (`%s` for the query).
    pub fn search_url_prefix(&self) -> String {
        self.search_engine().url
    }

    pub fn site_muted(&self, host: &str) -> bool {
        self.value("mutedSites")
            .and_then(Value::as_array)
            .is_some_and(|sites| sites.iter().any(|site| site.as_str() == Some(host)))
    }
}

#[derive(Clone)]
struct Env {
    clock: Clock,
    launch: String,
    ids: Cell<u64>,
    /// xorshift64*: emoji and bookmark ids, seeded from the clock.
    random: Cell<u64>,
    navigations: Cell<u64>,
    resolve: ResolveInput,
}

impl Env {
    pub(super) fn navigation_to(&self, url: &str, user_initiated: bool) -> Navigation {
        let seq = self.navigations.get() + 1;
        self.navigations.set(seq);
        Navigation {
            url: url.to_owned(),
            seq,
            user_initiated,
        }
    }
}

/// A number of regular tabs, windows and spaces, for usage counts: never private ones or peeks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub tabs: usize,
    pub windows: usize,
    pub spaces: usize,
}

/// The browser's state: spaces, windows, tabs and what was closed, as the TypeScript `BrowserState` holds them.
#[derive(Clone)]
pub struct Browser {
    pub spaces: TrackedMap<Space>,
    pub space_order: Vec<String>,
    pub orphaned_profile_data: Vec<String>,
    pub settings: Settings,
    pub windows: IndexMap<String, BrowserWindow>,
    pub window_order: Vec<String>,
    pub tabs: TrackedMap<Tab>,
    /// Each list's tabs in sidebar order: a space's (by its id), a Little Bay's (by its window's).
    pub tab_lists: TrackedMap<Vec<String>>,
    pub live: HashMap<String, TabLive>,
    pub groups: TrackedMap<TabGroup>,
    pub pinned_folders: TrackedMap<PinnedFolder>,
    pub local_files: TrackedMap<LocalFilePin>,
    pub splits: TrackedMap<SplitView>,
    pub closed_tabs: Vec<ClosedTab>,
    pub closed_windows: Vec<ClosedWindow>,
    pub closed_groups: Vec<ClosedGroup>,
    pub deleted_groups: Vec<ClosedGroup>,
    pub cleaned_tabs: Archive,
    /// The engine's history, as the app shows it, by engine profile. Never saved.
    history: HashMap<String, history::ProfileHistory>,
    pub bookmarks: Bookmarks,
    pub bookmarks_ready: HashSet<String>,
    /// Recent bookmark removals Undo can put back, newest last. Not saved.
    pub bookmark_undo: Vec<BookmarkUndo>,
    /// WebKit is in this build and Bay hasn't switched it off (macOS); every page is Chromium's without it.
    webkit_on: bool,
    app_urls: Option<fn(&str) -> bool>,
    /// What the store asks of the engine, in order, until the app takes it (`take_effects`).
    pub effects: Vec<Effect>,
    /// Private windows' cleaned-up tabs and site mutes, by window: memory only, gone with the window.
    pub private_cleaned_tabs: HashMap<String, Vec<ClosedTab>>,
    pub private_site_mutes: PrivateSiteMutes,
    /// Folder moves and placements Undo can put back, newest last. Not saved.
    pub folder_move_undo: Vec<FolderMove>,
    /// Each window's sidebar edits Undo can reverse, newest last. Not saved.
    pub sidebar_undo: HashMap<String, Vec<SidebarEdit>>,
    undo_depth: u32,
    /// Each window's selected tabs.
    pub selection: HashMap<String, Vec<String>>,
    pub ui: Ui,
    pub window_ui: HashMap<String, WindowUi>,
    /// Live peeks by parent tab ID. Reopen history stays per window.
    pub peeks: HashMap<String, Peek>,
    pub closed_peeks: HashMap<String, ClosedPeek>,
    /// Find in each tab's page, by tab.
    pub find: HashMap<String, FindState>,
    /// The Downloads list, newest first.
    pub downloads: Vec<Download>,
    /// Older downloads the engine has a record of, past the list's end.
    pub(super) unlisted_downloads: Vec<Download>,
    /// Downloads taken off the list that the engine may still report.
    pub(super) removed_downloads: Vec<RemovedDownload>,
    /// Whether the app shows dark (the system's appearance or the person's choice).
    pub app_dark: bool,
    /// The session's fields this build doesn't model.
    pub extra: Extra,
    /// Opened by use since launch; only grows. Never saved.
    opened: usize,
    env: Env,
}

impl Browser {
    /// A browser with one space and no windows, as the app is before it reads its session. `now` is the host's clock,
    /// in whole milliseconds since 1970.
    pub fn new(resolve: ResolveInput, now: fn() -> f64) -> Self {
        Self::with_clock(resolve, Clock::Host(now))
    }

    pub fn with_clock(resolve: ResolveInput, clock: Clock) -> Self {
        let launch = format!(
            "{}{}",
            base36(clock.now() as u64),
            base36(u64::from(std::process::id()) % 1_679_616)
        );
        let seed = match &clock {
            Clock::Host(now) => now().to_bits() ^ u64::from(std::process::id()),
            Clock::Manual(at) => at.get().to_bits(),
        };
        let mut browser = Self {
            spaces: TrackedMap::new(),
            space_order: Vec::new(),
            orphaned_profile_data: Vec::new(),
            settings: Settings::default(),
            windows: IndexMap::new(),
            window_order: Vec::new(),
            tabs: TrackedMap::new(),
            tab_lists: TrackedMap::new(),
            live: HashMap::new(),
            groups: TrackedMap::new(),
            pinned_folders: TrackedMap::new(),
            local_files: TrackedMap::new(),
            splits: TrackedMap::new(),
            closed_tabs: Vec::new(),
            closed_windows: Vec::new(),
            closed_groups: Vec::new(),
            deleted_groups: Vec::new(),
            cleaned_tabs: Archive::default(),
            history: HashMap::new(),
            bookmarks: Bookmarks::default(),
            bookmarks_ready: HashSet::new(),
            bookmark_undo: Vec::new(),
            webkit_on: cfg!(target_os = "macos"),
            app_urls: None,
            effects: Vec::new(),
            private_cleaned_tabs: HashMap::new(),
            private_site_mutes: HashMap::new(),
            folder_move_undo: Vec::new(),
            sidebar_undo: HashMap::new(),
            undo_depth: 0,
            selection: HashMap::new(),
            ui: Ui::default(),
            window_ui: HashMap::new(),
            peeks: HashMap::new(),
            closed_peeks: HashMap::new(),
            find: HashMap::new(),
            downloads: Vec::new(),
            unlisted_downloads: Vec::new(),
            removed_downloads: Vec::new(),
            app_dark: true,
            extra: Extra::new(),
            opened: 0,
            env: Env {
                clock,
                launch,
                ids: Cell::new(0),
                random: Cell::new(seed | 1),
                navigations: Cell::new(0),
                resolve,
            },
        };
        browser.hydrate(Session::default(), false);
        browser
    }

    /// The regular tabs opened by use since launch. A restored session, synced and imported tabs, moves
    /// and the blank tab Bay puts in an emptied window aren't in it.
    pub fn opened_tabs(&self) -> usize {
        self.opened
    }

    /// The tabs, windows and spaces there are now.
    pub fn regular_counts(&self) -> Tally {
        Tally {
            tabs: self
                .tabs
                .values()
                .filter(|t| t.peek_of.is_none() && !is_incognito_space(&t.space_id))
                .count(),
            windows: self.windows.values().filter(|w| !w.incognito).count(),
            spaces: self.spaces.len(),
        }
    }

    /// Makes a change whose new tabs aren't in `opened`.
    pub fn uncounted<R>(&mut self, change: impl FnOnce(&mut Self) -> R) -> R {
        let opened = self.opened;
        let result = change(self);
        self.opened = opened;
        result
    }

    /// The time, in milliseconds since 1970.
    pub fn now(&self) -> f64 {
        self.env.clock.now()
    }

    /// Moves a test's clock on. The host's clock moves itself.
    pub fn advance(&self, ms: f64) {
        if let Clock::Manual(at) = &self.env.clock {
            at.set(at.get() + ms);
        }
    }

    /// An id no other record of this launch has: `<prefix>-<launch>-<n>`.
    pub fn new_id(&self, prefix: &str) -> String {
        let n = self.env.ids.get() + 1;
        self.env.ids.set(n);
        format!("{prefix}-{}-{}", self.env.launch, base36(n))
    }

    pub(crate) fn navigation_to(&self, url: &str, user_initiated: bool) -> Navigation {
        self.env.navigation_to(url, user_initiated)
    }

    /// What the store asked of the engine since the last call.
    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    pub(crate) fn random_u32(&self) -> u32 {
        let mut x = self.env.random.get();
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.env.random.set(x);
        (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as u32
    }

    pub(crate) fn random_below(&self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            self.random_u32() as usize % n
        }
    }

    pub fn resolve_input(&self, raw: &str) -> String {
        (self.env.resolve)(raw, &self.settings)
    }

    /// Changes settings, as `updateSettings` does with the fields it's given.
    pub fn update_settings(&mut self, patch: impl IntoIterator<Item = (String, Value)>) {
        let mut adaptive_dark = false;
        let was_split = self.one_window_per_space();
        for (key, value) in patch {
            let value = if let Some(setting) = Settings::descriptor(&key) {
                let Some(decoded) = setting.decode(&value) else {
                    continue;
                };
                decoded
            } else {
                value
            };
            adaptive_dark |= adaptive_dark::KEYS.contains(&key.as_str());
            self.settings.0.insert(key, value);
        }
        if adaptive_dark {
            adaptive_dark::normalize(&mut self.settings);
        }
        if !was_split {
            self.split_mixed_windows();
        }
    }

    /// Streams the session JSON into `writer` with the provided previous `(title, favicon)`
    /// labels substituted on open saved tabs, returning `Ok(false)` when no saved tab label
    /// changed or the saved tab count no longer matches.
    pub fn write_session_with_previous_labels<W: std::io::Write>(
        &self,
        labels: &[(String, Option<String>)],
        writer: W,
    ) -> Result<bool, crate::DocumentError> {
        let mut count = 0usize;
        let mut any_changed = false;
        for tab in self.saved_tabs_iter() {
            if let Some((title, icon)) = labels.get(count)
                && (tab.title != *title || tab.favicon != *icon)
            {
                any_changed = true;
            }
            count += 1;
        }
        if count != labels.len() || !any_changed {
            return Ok(false);
        }

        #[derive(serde::Serialize)]
        #[serde(rename_all = "camelCase")]
        struct SessionView<'a> {
            version: u32,
            spaces: &'a IndexMap<String, Space>,
            space_order: &'a [String],
            orphaned_profile_data: &'a [String],
            settings: &'a Map<String, Value>,
            windows: Vec<&'a BrowserWindow>,
            window_order: Vec<&'a str>,
            focused_window_id: Option<&'a str>,
            tabs: Vec<std::borrow::Cow<'a, Tab>>,
            tab_lists: IndexMap<&'a str, Vec<&'a str>>,
            groups: Vec<&'a TabGroup>,
            pinned_folders: Vec<&'a PinnedFolder>,
            local_files: Vec<LocalFilePin>,
            splits: Vec<&'a SplitView>,
            closed_tabs: Vec<&'a ClosedTab>,
            closed_windows: Vec<&'a ClosedWindow>,
            closed_groups: Vec<&'a ClosedGroup>,
            deleted_groups: Vec<&'a ClosedGroup>,
            #[serde(skip_serializing_if = "Option::is_none")]
            archive_slot: Option<ArchiveSlot>,
            #[serde(flatten)]
            extra: &'a Extra,
        }

        let windows: Vec<&BrowserWindow> = self
            .windows
            .values()
            .filter(|w| !w.incognito && !w.is_small())
            .collect();
        let kept: HashSet<&str> = windows.iter().map(|w| w.id.as_str()).collect();
        let tabs: Vec<std::borrow::Cow<'_, Tab>> = self
            .saved_tabs_iter()
            .zip(labels)
            .map(|(t, (title, icon))| {
                let drop_window = !kept.contains(t.window_id.as_str());
                let label_changed = t.title != *title || t.favicon != *icon;
                if !drop_window && !label_changed {
                    std::borrow::Cow::Borrowed(t)
                } else {
                    let mut owned = t.clone();
                    if drop_window {
                        owned.window_id = String::new();
                    }
                    if label_changed {
                        owned.title.clone_from(title);
                        owned.favicon.clone_from(icon);
                    }
                    std::borrow::Cow::Owned(owned)
                }
            })
            .collect();
        let saved: HashSet<&str> = tabs.iter().map(|t| t.id.as_str()).collect();
        let public = |space: &str| !is_incognito_space(space);
        let local_files: Vec<LocalFilePin> = if self.local_files.is_empty() {
            Vec::new()
        } else {
            normalize_local_files(self.local_files.values(), Some(&self.spaces))
                .into_values()
                .collect()
        };
        let view = SessionView {
            version: crate::session::SESSION_VERSION,
            spaces: &self.spaces,
            space_order: &self.space_order,
            orphaned_profile_data: &self.orphaned_profile_data,
            settings: &self.settings.0,
            window_order: self
                .window_order
                .iter()
                .filter(|id| kept.contains(id.as_str()))
                .map(String::as_str)
                .collect(),
            focused_window_id: self
                .ui
                .focus_order
                .iter()
                .find(|id| kept.contains(id.as_str()))
                .map(String::as_str),
            tab_lists: self
                .tab_lists
                .iter()
                .filter_map(|(key, ids)| {
                    let filtered: Vec<&str> = ids
                        .iter()
                        .filter(|id| saved.contains(id.as_str()))
                        .map(String::as_str)
                        .collect();
                    (!filtered.is_empty()).then_some((key.as_str(), filtered))
                })
                .collect(),
            groups: self
                .groups
                .values()
                .filter(|g| public(&g.space_id))
                .collect(),
            pinned_folders: self
                .pinned_folders
                .values()
                .filter(|f| public(&f.space_id))
                .collect(),
            local_files,
            splits: self
                .splits
                .values()
                .filter(|v| v.tab_ids.iter().all(|id| saved.contains(id.as_str())))
                .collect(),
            closed_tabs: self
                .closed_tabs
                .iter()
                .filter(|c| public(&c.tab.space_id))
                .collect(),
            closed_windows: self
                .closed_windows
                .iter()
                .filter(|c| c.tabs.iter().all(|t| public(&t.tab.space_id)))
                .collect(),
            closed_groups: self
                .closed_groups
                .iter()
                .filter(|c| c.tabs.iter().all(|t| public(&t.space_id)))
                .collect(),
            deleted_groups: self
                .deleted_groups
                .iter()
                .filter(|c| c.tabs.iter().all(|t| public(&t.space_id)))
                .collect(),
            archive_slot: self.cleaned_tabs.next_slot(),
            windows,
            tabs,
            extra: &self.extra,
        };
        serde_json::to_writer(writer, &view)
            .map_err(|source| crate::DocumentError::unreadable(crate::session::SESSION, source))?;
        Ok(true)
    }

    fn saved_tabs_iter(&self) -> impl Iterator<Item = &Tab> {
        self.tabs.values().filter(|t| {
            !is_incognito_space(&t.space_id)
                && !self
                    .windows
                    .get(&t.window_id)
                    .is_some_and(BrowserWindow::is_small)
                && t.peek_of.is_none()
        })
    }

    /// Creates a staged copy for atomic control-socket `apply` batches without deep-cloning
    /// unmutated heavy collections (`history`, `downloads`, undo stacks, and optionally
    /// `bookmarks`). Dropping the returned guard without calling `commit` restores `self` untouched.
    pub fn stage_apply(&mut self, include_bookmarks: bool) -> StagedApply<'_> {
        let parked = ParkedApplyState {
            history: std::mem::take(&mut self.history),
            downloads: std::mem::take(&mut self.downloads),
            unlisted_downloads: std::mem::take(&mut self.unlisted_downloads),
            removed_downloads: std::mem::take(&mut self.removed_downloads),
            sidebar_undo: std::mem::take(&mut self.sidebar_undo),
            bookmark_undo: std::mem::take(&mut self.bookmark_undo),
            folder_move_undo: std::mem::take(&mut self.folder_move_undo),
            bookmarks: (!include_bookmarks).then(|| std::mem::take(&mut self.bookmarks)),
        };
        let staged = self.clone();
        StagedApply {
            target: self,
            staged: Some(staged),
            parked: Some(parked),
        }
    }
}

struct ParkedApplyState {
    history: HashMap<String, history::ProfileHistory>,
    downloads: Vec<Download>,
    unlisted_downloads: Vec<Download>,
    removed_downloads: Vec<RemovedDownload>,
    sidebar_undo: HashMap<String, Vec<SidebarEdit>>,
    bookmark_undo: Vec<BookmarkUndo>,
    folder_move_undo: Vec<FolderMove>,
    bookmarks: Option<Bookmarks>,
}

/// RAII staging guard for atomic `apply` execution on [`Browser`].
pub struct StagedApply<'a> {
    target: &'a mut Browser,
    staged: Option<Browser>,
    parked: Option<ParkedApplyState>,
}

impl std::ops::Deref for StagedApply<'_> {
    type Target = Browser;

    fn deref(&self) -> &Self::Target {
        self.staged.as_ref().expect("staged browser present")
    }
}

impl std::ops::DerefMut for StagedApply<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.staged.as_mut().expect("staged browser present")
    }
}

impl StagedApply<'_> {
    /// Commits staged workspace mutations back onto the target [`Browser`], reattaching the
    /// parked heavy collections and merging any undo entries recorded during the batch.
    pub fn commit(mut self) {
        const MAX_BOOKMARK_UNDO: usize = 10;
        if let (Some(mut staged), Some(mut parked)) = (self.staged.take(), self.parked.take()) {
            staged.history = parked.history;
            staged.downloads = parked.downloads;
            staged.unlisted_downloads = parked.unlisted_downloads;
            staged.removed_downloads = parked.removed_downloads;
            parked
                .sidebar_undo
                .retain(|wid, _| staged.windows.contains_key(wid));
            staged.sidebar_undo = parked.sidebar_undo;
            if !staged.bookmark_undo.is_empty() {
                parked.bookmark_undo.append(&mut staged.bookmark_undo);
                keep_last(&mut parked.bookmark_undo, MAX_BOOKMARK_UNDO);
            }
            staged.bookmark_undo = parked.bookmark_undo;
            if !staged.folder_move_undo.is_empty() {
                parked.folder_move_undo.append(&mut staged.folder_move_undo);
                keep_last(&mut parked.folder_move_undo, folders::MAX_FOLDER_UNDO);
            }
            staged.folder_move_undo = parked.folder_move_undo;
            if let Some(bookmarks) = parked.bookmarks {
                staged.bookmarks = bookmarks;
            }
            *self.target = staged;
        }
    }
}

impl Drop for StagedApply<'_> {
    fn drop(&mut self) {
        if let Some(parked) = self.parked.take() {
            self.target.history = parked.history;
            self.target.downloads = parked.downloads;
            self.target.unlisted_downloads = parked.unlisted_downloads;
            self.target.removed_downloads = parked.removed_downloads;
            self.target.sidebar_undo = parked.sidebar_undo;
            self.target.bookmark_undo = parked.bookmark_undo;
            self.target.folder_move_undo = parked.folder_move_undo;
            if let Some(bookmarks) = parked.bookmarks {
                self.target.bookmarks = bookmarks;
            }
        }
    }
}

/// The list's last `max` entries: the closed lists keep the most recent.
pub(crate) fn keep_last<T>(list: &mut Vec<T>, max: usize) {
    let over = list.len().saturating_sub(max);
    list.drain(..over);
}

fn base36(mut n: u64) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut out = Vec::new();
    loop {
        out.push(DIGITS[(n % 36) as usize]);
        n /= 36;
        if n == 0 {
            break;
        }
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}
