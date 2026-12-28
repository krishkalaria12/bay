//! The browser store's reducer: every change to the browsing state is an `Action`, and `reduce` gives the next state.
//! Checked against what the former TypeScript reducer did in its own tests (`tests/store_fixtures.rs`). `reduce`
//! returns `None` when the action changes nothing, so the apps skip work for no-ops.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::bookmarks::{
    BOOKMARKS_ROOT, add_bookmarks_in_place, empty_bookmarks, folder_children, is_bookmarked,
    move_bookmark_in_place, remove_bookmark_in_place, remove_bookmarks_of_in_place,
    rename_bookmark_in_place, save_bookmark_in_place,
};
use super::parse::{
    parse_preferences, parse_reader_settings, parse_selectors, parse_site_setting_input,
    preferences_json, wallpaper_color,
};
use super::private;
use super::types::*;
use crate::js;

pub const TEXT_SIZE_MIN: i64 = 80;
pub const TEXT_SIZE_MAX: i64 = 200;
pub const TEXT_SIZE_STEP: i64 = 10;
pub const START_PAGE_HOURS: [Option<i64>; 4] = [None, Some(1), Some(4), Some(12)];

const DAY: f64 = 24.0 * 60.0 * 60.0 * 1000.0;

/// How many pages each space's history keeps.
pub const HISTORY_LIMIT: usize = 1000;
/// Room for every tab of a busy phone, so archiving a whole space keeps each one.
pub const ARCHIVE_LIMIT: usize = 1000;
pub const DOWNLOAD_LIMIT: usize = 100;
pub const FAVICON_LIMIT: usize = 500;
const NAME_LIMIT: usize = 40;

/// The emoji a space can wear, the desktop's set, in its order.
pub const SPACE_EMOJI: [&str; 35] = [
    "🏠", "✨", "📁", "🎯", "💡", "🧭", "🛍️", "🛒", "🎁", "🧪", "🔭", "💰", "🧾", "📈", "✈️", "🗺️",
    "🏝️", "📚", "🎧", "🎨", "🪴", "⌨️", "🤝", "🎓", "🏋️", "🍜", "☕️", "🎮", "🍿", "🚀", "💼", "🌱",
    "🧠", "📸", "🗃️",
];

/// The emoji a space can wear, in the space editor's order.
#[uniffi::export]
pub fn space_emoji() -> Vec<String> {
    SPACE_EMOJI.iter().map(|emoji| emoji.to_string()).collect()
}

/// The space colours, in the space editor's order.
#[uniffi::export]
pub fn space_colors() -> Vec<SpaceColor> {
    SPACE_COLORS.to_vec()
}

/// Room for one emoji, however many code points it takes.
pub const SPACE_ICON_LENGTH: usize = 16;

/// The one space every tab started in. Its history and bookmarks sync with the computer's default profile, so it
/// stays when other spaces are deleted.
pub const PERSONAL_SPACE_ID: &str = "personal";

/// The error a download keeps when Bay closed during it.
pub const INTERRUPTED_DOWNLOAD: &str = "Bay closed before it finished.";

pub fn personal_space() -> BrowserSpace {
    BrowserSpace {
        id: PERSONAL_SPACE_ID.into(),
        name: "Personal".into(),
        color: SpaceColor::Blue,
        icon: Some("🏠".into()),
    }
}

/// A new space's emoji: one no other space wears while any are left, past the house, which is the personal space's.
pub fn unused_space_icon(spaces: &[BrowserSpace]) -> String {
    let used: Vec<&str> = spaces
        .iter()
        .filter_map(|space| space.icon.as_deref())
        .collect();
    super::spaces::least_used(&SPACE_EMOJI[1..], &used).to_owned()
}

/// Every space shows an emoji: one saved without gets a free one. The personal space without one takes the house;
/// a space that took the house by default before it gets another.
pub fn with_space_emoji(spaces: Vec<BrowserSpace>) -> Vec<BrowserSpace> {
    let house = SPACE_EMOJI[0];
    let personal_bare = spaces.iter().any(|space| {
        space.id == PERSONAL_SPACE_ID && space.icon.as_deref().is_none_or(str::is_empty)
    });
    let mut next: Vec<BrowserSpace> = spaces
        .into_iter()
        .map(|mut space| {
            if personal_bare {
                if space.id == PERSONAL_SPACE_ID {
                    space.icon = Some(house.into());
                } else if space.icon.as_deref() == Some(house) {
                    space.icon = None;
                }
            }
            space
        })
        .collect();
    for index in 0..next.len() {
        if next[index].icon.as_deref().is_none_or(str::is_empty) {
            next[index].icon = Some(unused_space_icon(&next));
        }
    }
    next
}

pub fn create_tab(id: &str, now: i64, url: &str, private: bool, space_id: &str) -> BrowserTab {
    BrowserTab {
        id: id.into(),
        url: url.into(),
        title: String::new(),
        favicon: None,
        created_at: now,
        last_visit: now,
        snapshot: None,
        private,
        space_id: space_id.into(),
        folder_id: None,
    }
}

pub fn initial_browser_data(tab: BrowserTab, preferences: BrowserPreferences) -> BrowserData {
    BrowserData {
        active_tab_ids: BTreeMap::from([(PERSONAL_SPACE_ID.to_owned(), tab.id.clone())]),
        active_tab_id: tab.id.clone(),
        tabs: vec![tab],
        tab_groups: Vec::new(),
        tab_pairs: Vec::new(),
        pin_tabs: BTreeMap::new(),
        spaces: vec![personal_space()],
        active_space_id: PERSONAL_SPACE_ID.into(),
        folders: Vec::new(),
        history: Vec::new(),
        pinned_sites: Vec::new(),
        bookmarks: BTreeMap::from([(PERSONAL_SPACE_ID.to_owned(), empty_bookmarks())]),
        archive: Vec::new(),
        downloads: Vec::new(),
        favicons: Default::default(),
        left_at: None,
        private: Default::default(),
        link_routes: BTreeMap::new(),
        portable_details: BTreeMap::new(),
        preferences,
    }
}

/// A space's history, newest first.
pub fn space_history<'a>(
    data: &'a BrowserData,
    space_id: &str,
) -> impl Iterator<Item = &'a HistoryEntry> {
    let space_id = space_id.to_owned();
    data.history
        .iter()
        .filter(move |entry| entry.space_id == space_id)
}

/// Newest first (a stable sort, as JavaScript's), one entry per page in each space, at most HISTORY_LIMIT a space.
pub(crate) fn cap_history(mut entries: Vec<HistoryEntry>) -> Vec<HistoryEntry> {
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.last_visit));
    let mut seen = HashSet::new();
    let mut counts: HashMap<String, usize> = HashMap::new();
    entries.retain(|entry| {
        let count = counts.get(&entry.space_id).copied().unwrap_or(0);
        if count >= HISTORY_LIMIT || !seen.insert((entry.space_id.clone(), entry.url.clone())) {
            return false;
        }
        counts.insert(entry.space_id.clone(), count + 1);
        true
    });
    entries
}

/// Imported visits merged into the history: a page already there adds the imported visits to its own and keeps the
/// later of the two times and its own title (unless it has none). Newest first, up to the limit. `None` when no
/// entry was usable.
pub fn merge_history(
    history: &[HistoryEntry],
    entries: &[HistoryEntry],
) -> Option<Vec<HistoryEntry>> {
    let mut order: Vec<(String, String)> = Vec::new();
    let mut pages: HashMap<(String, String), HistoryEntry> = HashMap::new();
    for entry in history {
        let key = (entry.space_id.clone(), entry.url.clone());
        if !pages.contains_key(&key) {
            order.push(key.clone());
        }
        pages.insert(key, entry.clone());
    }
    let mut changed = false;
    for entry in entries {
        if !js::is_web_address(&entry.url) || entry.last_visit < 0 || entry.visits <= 0 {
            continue;
        }
        changed = true;
        let key = (entry.space_id.clone(), entry.url.clone());
        let merged = match pages.get(&key) {
            Some(previous) => HistoryEntry {
                title: if previous.title.is_empty() {
                    entry.title.clone()
                } else {
                    previous.title.clone()
                },
                favicon: previous.favicon.clone().or_else(|| entry.favicon.clone()),
                visits: previous.visits + entry.visits,
                last_visit: previous.last_visit.max(entry.last_visit),
                ..previous.clone()
            },
            None => {
                order.push(key.clone());
                entry.clone()
            }
        };
        pages.insert(key, merged);
    }
    changed.then(|| {
        cap_history(
            order
                .into_iter()
                .filter_map(|key| pages.remove(&key))
                .collect(),
        )
    })
}

fn unique_by<T, K: std::hash::Hash + Eq>(entries: Vec<T>, key: impl Fn(&T) -> K) -> Vec<T> {
    let mut seen = HashSet::new();
    entries
        .into_iter()
        .filter(|entry| seen.insert(key(entry)))
        .collect()
}

/// Newest first, one entry per address: archiving a page again replaces its older copy.
pub(super) fn archive_tabs(
    archive: &[ArchivedTab],
    tabs: &[BrowserTab],
    now: i64,
) -> Vec<ArchivedTab> {
    let urls: HashSet<&str> = tabs.iter().map(|tab| tab.url.as_str()).collect();
    let ids: HashSet<&str> = tabs.iter().map(|tab| tab.id.as_str()).collect();
    let mut next: Vec<ArchivedTab> = unique_by(tabs.to_vec(), |tab| tab.url.clone())
        .into_iter()
        .map(|tab| ArchivedTab {
            tab,
            closed_at: now,
        })
        .collect();
    next.extend(
        archive
            .iter()
            .filter(|entry| {
                !urls.contains(entry.tab.url.as_str()) && !ids.contains(entry.tab.id.as_str())
            })
            .cloned(),
    );
    next.truncate(ARCHIVE_LIMIT);
    next
}

/// What is saved: everything except private tabs and private downloads. When a private tab is current, the newest
/// saved tab is.
pub fn persisted_browser_data(data: &BrowserData) -> BrowserData {
    let mut saved = data.clone();
    saved.private = Default::default();
    saved.downloads.retain(|item| !item.private);
    if !data.tabs.iter().any(|tab| tab.private) {
        return saved;
    }
    saved.tabs.retain(|tab| !tab.private);
    if !saved.tabs.iter().any(|tab| tab.id == data.active_tab_id) {
        saved.active_tab_id = saved
            .tabs
            .last()
            .map(|tab| tab.id.clone())
            .unwrap_or_default();
    }
    let tabs = &saved.tabs;
    saved
        .active_tab_ids
        .retain(|_, tab_id| tabs.iter().any(|tab| &tab.id == tab_id));
    saved
}

/// A pin brought in from another browser: it becomes one of the current space's Essentials.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
pub struct PinDraft {
    pub id: String,
    pub url: String,
    pub title: String,
    pub favicon: Option<String>,
}

/// A page another device visited, for the personal space's history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct SyncedVisit {
    pub url: String,
    pub title: String,
    pub favicon: Option<String>,
    pub visits: i64,
    pub last_visit: i64,
}

/// A space the computer renamed, recoloured or gave another emoji.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
pub struct SpaceChange {
    pub id: String,
    pub name: String,
    pub color: SpaceColor,
    pub icon: Option<String>,
}

/// Reader settings as a control sends them: the size may be fractional and out of range until it is read.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, uniffi::Record)]
pub struct ReaderSettingsInput {
    pub theme: ReaderTheme,
    pub font: ReaderFont,
    pub size: f64,
}

/// A site's setting as Site Settings sends it, before it is snapped to the steps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct SiteSettingInput {
    pub text_size: Option<f64>,
    pub reader: bool,
    pub desktop_mode: bool,
    pub block_off: Vec<SiteBlockGroup>,
    pub swipe: Option<SwipeMode>,
    #[serde(default)]
    pub font: Option<SiteFont>,
    #[serde(default)]
    pub fullscreen: bool,
    #[serde(default)]
    pub force_dark: bool,
    #[serde(default = "on")]
    pub mini_player: bool,
    #[serde(default)]
    pub hide_unread: bool,
}

fn on() -> bool {
    true
}

/// When Bay opens on a fresh start page: never, or after this many hours away. Its own type rather than an optional
/// number inside the update's option, which Kotlin can't tell from "no change" (`Long??` is `Long?`). Stored as the
/// preference is: `null` for never, else the hours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum StartPageAfter {
    Never,
    Hours { hours: i64 },
}

impl From<Option<i64>> for StartPageAfter {
    fn from(hours: Option<i64>) -> Self {
        hours.map_or(Self::Never, |hours| Self::Hours { hours })
    }
}

impl Serialize for StartPageAfter {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Never => serializer.serialize_none(),
            Self::Hours { hours } => serializer.serialize_some(hours),
        }
    }
}

impl<'de> Deserialize<'de> for StartPageAfter {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Option::<i64>::deserialize(deserializer).map(Self::from)
    }
}

/// Preferences the settings screen changes in one step. An absent field stays.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct PreferencesUpdate {
    #[uniffi(default = None)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<ThemeChoice>,
    #[uniffi(default = None)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_size: Option<f64>,
    #[uniffi(default = None)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_suggestions: Option<bool>,
    #[uniffi(default = None)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip_amp: Option<bool>,
    #[uniffi(default = None)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_to_refresh: Option<bool>,
    #[uniffi(default = None)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_page_after_hours: Option<StartPageAfter>,
    #[uniffi(default = None)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub youtube: Option<YouTubeCleanup>,
    #[uniffi(default = None)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub welcomed: Option<bool>,
    #[uniffi(default = None)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_search_on_launch: Option<bool>,
    #[uniffi(default = None)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swipe_to_navigate: Option<SwipeMode>,
    #[uniffi(default = None)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_links: Option<AppLinks>,
    #[uniffi(default = None)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_font: Option<SiteFont>,
    #[uniffi(default = None)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_page: Option<StartPageParts>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "lowercase")]
pub enum DownloadEventState {
    Started,
    Progress,
    Finished,
    Failed,
    Cancelled,
}

/// A download update from the engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
pub struct DownloadEvent {
    pub id: String,
    pub url: String,
    pub filename: String,
    pub state: DownloadEventState,
    pub received: i64,
    pub total: i64,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub waiting: Option<String>,
    pub private: bool,
    /// Only set for repeatable requests, by the engine that owns the request.
    #[serde(default)]
    pub profile: Option<String>,
}

fn personal_id() -> String {
    PERSONAL_SPACE_ID.into()
}

/// Every change to the browsing state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Enum)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum Action {
    NewTab {
        tab: BrowserTab,
        background: bool,
    },
    ImportTabs {
        tabs: Vec<BrowserTab>,
    },
    ImportArchive {
        tabs: Vec<BrowserTab>,
        now: i64,
    },
    ImportHistory {
        entries: Vec<HistoryEntry>,
    },
    ImportPins {
        sites: Vec<PinDraft>,
    },
    AddBookmarks {
        space_id: String,
        nodes: Vec<BookmarkNode>,
    },
    /// Sync's tree, whole: built from every device's records. It is the personal space's.
    ReplaceBookmarks {
        bookmarks: Bookmarks,
    },
    /// Pages another device visited or removed, in the personal space's history.
    SyncHistory {
        entries: Vec<SyncedVisit>,
        removed: Vec<String>,
    },
    RemoveBookmark {
        space_id: String,
        id: String,
    },
    ToggleBookmark {
        space_id: String,
        bookmark: BookmarkNode,
    },
    /// A page saved into a folder of a space (`bookmark`'s parent): moved there and renamed if the space has it already.
    SaveBookmark {
        space_id: String,
        bookmark: BookmarkNode,
    },
    /// Edit a saved page in place, or transfer it to another space after accepting the destination.
    EditBookmark {
        source: String,
        space_id: String,
        id: String,
        parent_id: String,
        title: String,
        url: String,
    },
    /// A bookmark or folder moved into `parent_id`, at `index` among its children (at the end without one).
    MoveBookmark {
        space_id: String,
        id: String,
        parent_id: String,
        #[serde(default)]
        index: Option<i64>,
    },
    /// A bookmark's new title (and address), or a folder's new name.
    RenameBookmark {
        space_id: String,
        id: String,
        title: String,
        #[serde(default)]
        url: Option<String>,
    },
    PairTabs {
        left_id: String,
        right_id: String,
    },
    ChangeTabPair {
        left_id: String,
        right_id: String,
        ratio: Option<f64>,
    },
    ActivateTab {
        id: String,
        now: i64,
    },
    UpdateTab {
        id: String,
        update: TabUpdate,
    },
    Visit {
        space_id: String,
        url: String,
        title: String,
        favicon: Option<String>,
        now: i64,
    },
    PageTitle {
        #[serde(default = "personal_id")]
        space_id: String,
        url: String,
        title: String,
    },
    CloseTab {
        id: String,
        now: i64,
        fallback: BrowserTab,
    },
    RestoreTab {
        id: String,
        restored_id: String,
        now: i64,
    },
    CreateSpace {
        space: BrowserSpace,
        blank_tab: BrowserTab,
    },
    RenameSpace {
        id: String,
        name: String,
    },
    SetSpaceIcon {
        id: String,
        icon: Option<String>,
    },
    SetSpaceColor {
        id: String,
        color: SpaceColor,
    },
    ReorderSpace {
        id: String,
        to: i64,
    },
    /// Deletes a space with its tabs, pins, folders, history, bookmarks and archive; `blank_tab` opens if no tab is left.
    DeleteSpace {
        id: String,
        blank_tab: BrowserTab,
    },
    SelectSpace {
        id: String,
        #[serde(default)]
        blank_tab: Option<BrowserTab>,
    },
    NewFolder {
        folder: BrowserFolder,
    },
    RenameFolder {
        id: String,
        name: String,
    },
    DeleteFolder {
        id: String,
    },
    /// A pinned folder dragged onto another: put after it when `after`, else before it.
    MoveFolder {
        id: String,
        beside: String,
        #[serde(default)]
        after: bool,
    },
    /// Reorder a card without changing its Space or which page is selected.
    ReorderTab {
        id: String,
        beside: String,
        after: bool,
    },
    GroupTabs {
        ids: Vec<String>,
        group_id: String,
        title: String,
        color: SpaceColor,
        collapsed: bool,
    },
    UngroupTabs {
        ids: Vec<String>,
    },
    MoveTabs {
        ids: Vec<String>,
        space_id: String,
    },
    PinTabs {
        ids: Vec<String>,
        pin_ids: Vec<String>,
        kind: PinKind,
        folder_id: Option<String>,
        beside: Option<String>,
        after: bool,
    },
    BindPin {
        id: String,
        tab_id: String,
    },
    MoveTab {
        id: String,
        space_id: String,
        folder_id: Option<String>,
    },
    PinSite {
        tab_id: String,
        pin_id: String,
        kind: PinKind,
        #[serde(default)]
        folder_id: Option<String>,
    },
    /// A pin made an Essential or a pinned row, into a folder or out of one, and put beside the pin `beside` when given
    /// (a row dragged onto another): after it when `after`, else before it.
    MovePin {
        id: String,
        kind: PinKind,
        folder_id: Option<String>,
        #[serde(default)]
        beside: Option<String>,
        #[serde(default)]
        after: bool,
    },
    SyncSpacePins {
        space_id: String,
        pins: Vec<PinnedSite>,
        folders: Vec<BrowserFolder>,
    },
    SyncSpaces {
        added: Vec<BrowserSpace>,
        changed: Vec<SpaceChange>,
    },
    RemovePin {
        id: String,
    },
    AddPin {
        site: PinnedSite,
        index: i64,
    },
    /// One space's history, or every space's.
    ClearHistory {
        #[serde(default)]
        space_id: Option<String>,
    },
    Favicon {
        host: String,
        uri: Option<String>,
    },
    Wallpaper {
        id: WallpaperId,
        #[serde(default)]
        photo: Option<String>,
    },
    /// Shows the wallpaper in a colour picked on the wheel.
    WallpaperColor {
        hue: f64,
        saturation: f64,
    },
    /// The wallpaper's grain in percent.
    WallpaperGrain {
        level: i64,
    },
    /// Choosing the custom engine carries its address; one that isn't https with `%s` is refused.
    SearchEngine {
        id: String,
        #[serde(default)]
        custom_url: Option<String>,
    },
    ArchiveDays {
        days: Option<f64>,
    },
    ArchiveStale {
        now: i64,
    },
    BlockContent {
        enabled: bool,
    },
    PauseBlocking {
        host: String,
        paused: bool,
    },
    /// A first-run tip was shown and put away.
    TipSeen {
        id: TipId,
    },
    /// "Show the welcome again": the welcome and every tip come back.
    WelcomeAgain,
    LockPrivateTabs {
        enabled: bool,
    },
    Preferences {
        update: PreferencesUpdate,
    },
    Left {
        now: i64,
    },
    #[serde(rename = "reader-settings")]
    ReaderSettingsChange {
        settings: ReaderSettingsInput,
    },
    HiddenElements {
        host: String,
        selectors: Vec<String>,
    },
    SiteSettings {
        host: String,
        update: SiteSettingInput,
    },
    Download {
        update: DownloadEvent,
        now: i64,
    },
}

fn has_space(data: &BrowserData, id: &str) -> bool {
    data.spaces.iter().any(|space| space.id == id)
}

/// Mutates one space's bookmark tree in-place, creating it only if the operation changes it.
fn update_space_bookmarks(
    data: &mut BrowserData,
    space_id: &str,
    update: impl FnOnce(&mut Bookmarks) -> bool,
) -> bool {
    if let Some(tree) = data.bookmarks.get_mut(space_id) {
        return update(tree);
    }
    let mut tree = empty_bookmarks();
    if update(&mut tree) {
        data.bookmarks.insert(space_id.into(), tree);
        true
    } else {
        false
    }
}

/// Whether a bookmark's title is only its page's address (nothing, the address, or the address without its scheme or
/// `www.`), as when it was saved before the page had a title.
fn is_address_title(title: &str, url: &str) -> bool {
    let bare = url.split_once("://").map_or(url, |(_, rest)| rest);
    let bare = bare.strip_prefix("www.").unwrap_or(bare);
    let title = title.trim().trim_end_matches('/');
    title.is_empty()
        || title == url.trim_end_matches('/')
        || title == bare.trim_end_matches('/')
        || title.strip_prefix("www.") == Some(bare.trim_end_matches('/'))
}

/// Keeps the icons of the sites a tab, the archive, a pin or the history that is left still shows.
pub(super) fn forget_unseen_icons(data: &mut BrowserData) {
    let shown: HashSet<String> = data
        .tabs
        .iter()
        .map(|tab| &tab.url)
        .chain(data.archive.iter().map(|tab| &tab.tab.url))
        .chain(data.pinned_sites.iter().map(|site| &site.url))
        .chain(data.history.iter().map(|entry| &entry.url))
        .map(|url| js::site_host(url))
        .collect();
    data.favicons.retain(|host, _| shown.contains(host));
}

/// Applies an engine's news of a tab. Whether anything differed.
pub(super) fn update_tab(tab: &mut BrowserTab, update: &TabUpdate) -> bool {
    fn set<T: Clone + PartialEq>(field: &mut T, value: Option<&T>) -> bool {
        match value {
            Some(value) if value != field => {
                field.clone_from(value);
                true
            }
            _ => false,
        }
    }
    // Every field is set, so no `||` that stops at the first change.
    set(&mut tab.url, update.url.as_ref())
        | set(&mut tab.title, update.title.as_ref())
        | set(&mut tab.favicon, update.favicon.as_ref())
        | set(&mut tab.last_visit, update.last_visit.as_ref())
        | set(&mut tab.snapshot, update.snapshot.as_ref())
}

/// The next state after `action`, or `None` when it changes nothing. Private's tabs are reduced apart from the spaces'.
pub fn reduce(data: &BrowserData, action: &Action) -> Option<BrowserData> {
    let mut next = data.clone();
    apply_in_place(&mut next, action).then_some(next)
}

/// Applies `action` directly to `data`, returning whether anything changed.
/// When this returns `false`, `data` is guaranteed to be unmodified.
pub fn apply_in_place(data: &mut BrowserData, action: &Action) -> bool {
    if private::concerns(data, action) {
        return private::apply_in_place(data, action);
    }
    let changed = apply_spaces(data, action);
    if changed && private::leaves(action) {
        data.private.showing = false;
    }
    changed
}

fn apply_spaces(data: &mut BrowserData, action: &Action) -> bool {
    match action {
        Action::AddBookmarks { space_id, nodes } => {
            if !has_space(data, space_id) {
                return false;
            }
            return update_space_bookmarks(data, space_id, |tree| {
                add_bookmarks_in_place(tree, nodes)
            });
        }
        Action::RemoveBookmark { space_id, id } => {
            let Some(tree) = data.bookmarks.get_mut(space_id) else {
                return false;
            };
            return remove_bookmark_in_place(tree, id);
        }
        Action::SaveBookmark { space_id, bookmark } => {
            let BookmarkNode::Url { url, .. } = bookmark else {
                return false;
            };
            if !js::is_web_address(url) || !has_space(data, space_id) {
                return false;
            }
            return update_space_bookmarks(data, space_id, |tree| {
                save_bookmark_in_place(tree, bookmark)
            });
        }
        Action::EditBookmark {
            source,
            space_id,
            id,
            parent_id,
            title,
            url,
        } => {
            if !crate::input::address::is_web_url(url) || !has_space(data, space_id) {
                return false;
            }
            let Some(tree) = data.bookmarks.get_mut(source) else {
                return false;
            };
            let Some(BookmarkNode::Url {
                added_at,
                parent_id: old_parent,
                ..
            }) = tree.get(id)
            else {
                return false;
            };
            if source == space_id {
                let moved = old_parent != parent_id;
                if moved && !move_bookmark_in_place(tree, id, parent_id, None) {
                    return false;
                }
                return rename_bookmark_in_place(tree, id, title, Some(url)) || moved;
            }
            let node = BookmarkNode::Url {
                id: id.clone(),
                parent_id: parent_id.clone(),
                url: url.clone(),
                title: title.clone(),
                added_at: *added_at,
            };
            let accepted = update_space_bookmarks(data, space_id, |dest| {
                folder_children(dest, parent_id).is_some()
                    && !dest.contains_key(id)
                    && save_bookmark_in_place(dest, &node)
            });
            if !accepted {
                return false;
            }
            return remove_bookmark_in_place(data.bookmarks.get_mut(source).unwrap(), id);
        }
        Action::MoveBookmark {
            space_id,
            id,
            parent_id,
            index,
        } => {
            let index = index.and_then(|index| usize::try_from(index).ok());
            let Some(tree) = data.bookmarks.get_mut(space_id) else {
                return false;
            };
            return move_bookmark_in_place(tree, id, parent_id, index);
        }
        Action::RenameBookmark {
            space_id,
            id,
            title,
            url,
        } => {
            return update_space_bookmarks(data, space_id, |tree| {
                rename_bookmark_in_place(tree, id, title, url.as_deref())
            });
        }
        Action::ToggleBookmark { space_id, bookmark } => {
            // A page bookmarked anywhere in the space is unbookmarked there; otherwise it joins the top of its tree, last.
            let BookmarkNode::Url { url, .. } = bookmark else {
                return false;
            };
            if !js::is_web_address(url) || !has_space(data, space_id) {
                return false;
            }
            return update_space_bookmarks(data, space_id, |tree| {
                if is_bookmarked(tree, url) {
                    remove_bookmarks_of_in_place(tree, url);
                    true
                } else {
                    add_bookmarks_in_place(tree, std::slice::from_ref(bookmark))
                }
            });
        }
        Action::UpdateTab { id, update } => {
            let Some(tab) = data.tabs.iter_mut().find(|tab| &tab.id == id) else {
                return false;
            };
            if !update_tab(tab, update) {
                return false;
            }
            if update.url.as_deref() == Some("") {
                super::pairs::normalize(data);
            }
            return true;
        }
        Action::Visit {
            space_id,
            url,
            title,
            favicon,
            now,
        } => {
            if !js::is_web_address(url) || !has_space(data, space_id) {
                return false;
            }
            let existing_pos = data
                .history
                .iter()
                .position(|entry| &entry.space_id == space_id && &entry.url == url);
            let visit = match existing_pos {
                Some(idx) => {
                    let prev = data.history.remove(idx);
                    HistoryEntry {
                        space_id: prev.space_id,
                        url: prev.url,
                        title: title.clone(),
                        favicon: favicon.clone().or(prev.favicon),
                        visits: prev.visits + 1,
                        last_visit: *now,
                    }
                }
                None => HistoryEntry {
                    space_id: space_id.clone(),
                    url: url.clone(),
                    title: title.clone(),
                    favicon: favicon.clone(),
                    visits: 1,
                    last_visit: *now,
                },
            };
            // `data.history` is already maintained newest-first and capped per space; insert in
            // descending `last_visit` order and enforce `HISTORY_LIMIT` for `space_id` in O(N)
            // without sorting or allocating deduplication maps.
            let insert_at = data
                .history
                .iter()
                .position(|entry| entry.last_visit <= visit.last_visit)
                .unwrap_or(data.history.len());
            data.history.insert(insert_at, visit);
            let mut space_count = 0usize;
            data.history.retain(|entry| {
                if &entry.space_id == space_id {
                    if space_count >= HISTORY_LIMIT {
                        return false;
                    }
                    space_count += 1;
                }
                true
            });
            return true;
        }
        _ => {}
    }

    let prev_tabs_len = data.tabs.len();
    let prev_pins_len = data.pinned_sites.len();
    let prev_active = (!data.tab_pairs.is_empty()).then(|| data.active_tab_id.clone());

    match action {
        Action::NewTab { tab, background } => {
            if data.all_tabs().any(|entry| entry.id == tab.id) {
                return false;
            }
            // A normal tab opened from Private comes with no space of its own: it goes to the one underneath.
            let mut tab = tab.clone();
            if !has_space(data, &tab.space_id) {
                tab.space_id.clone_from(&data.active_space_id);
                tab.folder_id = None;
            }
            FolderLocation::repair(&data.folders, &mut tab);
            if !background {
                data.active_space_id.clone_from(&tab.space_id);
                data.active_tab_id.clone_from(&tab.id);
                data.active_tab_ids
                    .insert(tab.space_id.clone(), tab.id.clone());
            }
            data.tabs.push(tab);
        }

        Action::ImportTabs { tabs } => {
            // A link that is already open stays where it is; importing again shouldn't duplicate tabs.
            let open: HashSet<&str> = data.tabs.iter().map(|tab| tab.url.as_str()).collect();
            let fresh: Vec<BrowserTab> = tabs
                .iter()
                .filter(|tab| {
                    !tab.private && !tab.url.is_empty() && !open.contains(tab.url.as_str())
                })
                .cloned()
                .collect();
            if fresh.is_empty() {
                return false;
            }
            data.tabs.extend(fresh.into_iter().map(|mut tab| {
                FolderLocation::repair(&data.folders, &mut tab);
                tab
            }));
        }

        Action::ImportArchive { tabs, now } => {
            let tabs: Vec<BrowserTab> = tabs
                .iter()
                .filter(|tab| !tab.url.is_empty() && !tab.private)
                .cloned()
                .collect();
            if tabs.is_empty() {
                return false;
            }
            data.archive = archive_tabs(&data.archive, &tabs, *now);
        }

        Action::ImportHistory { entries } => {
            let Some(merged) = merge_history(&data.history, entries) else {
                return false;
            };
            data.history = merged;
        }

        Action::ImportPins { sites } => {
            // Pins come after the ones already there; a site pinned already keeps its place.
            let pinned: HashSet<&str> = data
                .pinned_sites
                .iter()
                .filter(|site| site.space_id == data.active_space_id)
                .map(|site| site.url.as_str())
                .collect();
            let sites = unique_by(
                sites
                    .iter()
                    .filter(|site| {
                        js::is_web_address(&site.url) && !pinned.contains(site.url.as_str())
                    })
                    .cloned()
                    .collect(),
                |site| site.url.clone(),
            );
            if sites.is_empty() {
                return false;
            }
            // Another browser's favourites become the current space's Essentials.
            let active_space_id = data.active_space_id.clone();
            data.pinned_sites
                .extend(sites.into_iter().map(|site| PinnedSite {
                    id: site.id,
                    url: site.url,
                    title: site.title,
                    favicon: site.favicon,
                    space_id: active_space_id.clone(),
                    kind: PinKind::Essential,
                    folder_id: None,
                }));
        }

        Action::AddBookmarks { .. }
        | Action::RemoveBookmark { .. }
        | Action::SaveBookmark { .. }
        | Action::EditBookmark { .. }
        | Action::MoveBookmark { .. }
        | Action::RenameBookmark { .. }
        | Action::ToggleBookmark { .. }
        | Action::UpdateTab { .. }
        | Action::Visit { .. } => unreachable!("handled above"),

        Action::ReplaceBookmarks { bookmarks } => {
            // A tree without its root isn't one: the store keeps what it has.
            if folder_children(bookmarks, BOOKMARKS_ROOT).is_none() {
                return false;
            }
            data.bookmarks
                .insert(PERSONAL_SPACE_ID.into(), bookmarks.clone());
        }

        Action::SyncHistory { entries, removed } => {
            let removed: HashSet<&str> = removed.iter().map(String::as_str).collect();
            let own = |entry: &HistoryEntry| entry.space_id == PERSONAL_SPACE_ID;
            let mut order: Vec<String> = Vec::new();
            let mut pages: HashMap<String, HistoryEntry> = HashMap::new();
            for entry in data
                .history
                .iter()
                .filter(|entry| own(entry) && !removed.contains(entry.url.as_str()))
            {
                if pages.insert(entry.url.clone(), entry.clone()).is_none() {
                    order.push(entry.url.clone());
                }
            }
            // Another device's record holds every visit it knows: it replaces the count and the time, never adds to them.
            for entry in entries {
                if js::is_web_address(&entry.url) && entry.last_visit >= 0 {
                    let visit = HistoryEntry {
                        space_id: PERSONAL_SPACE_ID.into(),
                        url: entry.url.clone(),
                        title: entry.title.clone(),
                        favicon: entry.favicon.clone(),
                        visits: entry.visits,
                        last_visit: entry.last_visit,
                    };
                    if pages.insert(entry.url.clone(), visit).is_none() {
                        order.push(entry.url.clone());
                    }
                }
            }
            let mut history: Vec<HistoryEntry> = data
                .history
                .iter()
                .filter(|entry| !own(entry))
                .cloned()
                .collect();
            history.extend(order.into_iter().filter_map(|url| pages.remove(&url)));
            data.history = cap_history(history);
        }

        Action::PairTabs { left_id, right_id } => {
            if super::pairs::create(data, left_id, right_id).is_none() {
                return false;
            }
        }
        Action::ChangeTabPair {
            left_id,
            right_id,
            ratio,
        } => {
            if super::pairs::change(data, left_id, right_id, *ratio).is_none() {
                return false;
            }
        }
        Action::ActivateTab { id, now } => {
            let Some(pos) = data.tabs.iter().position(|entry| &entry.id == id) else {
                return false;
            };
            let tab = &data.tabs[pos];
            let already_active = data.active_tab_id == *id
                && data.active_space_id == tab.space_id
                && data.active_tab_ids.get(&tab.space_id).map(String::as_str) == Some(id.as_str());
            if already_active && tab.last_visit == *now && !data.private.showing {
                return false;
            }
            data.tabs[pos].last_visit = *now;
            if !already_active {
                let space = data.tabs[pos].space_id.clone();
                // A tab picked from address search can be in a different space.
                data.active_space_id.clone_from(&space);
                data.active_tab_id.clone_from(id);
                data.active_tab_ids.insert(space, id.clone());
            }
        }

        Action::PageTitle {
            space_id,
            url,
            title,
        } => {
            // Titles often arrive after the load finishes and the visit is saved, or after the page is bookmarked; a
            // bookmark saved before then holds the address in place of a title, and takes the page's. A title someone
            // gave it stays.
            if title.is_empty() {
                return false;
            }
            let mut changed = false;
            for entry in &mut data.history {
                if &entry.space_id == space_id && &entry.url == url && &entry.title != title {
                    entry.title.clone_from(title);
                    changed = true;
                }
            }
            if let Some(tree) = data.bookmarks.get_mut(space_id) {
                for node in tree.values_mut() {
                    if let BookmarkNode::Url {
                        url: saved,
                        title: named,
                        ..
                    } = node
                        && saved == url
                        && named != title
                        && is_address_title(named, url)
                    {
                        named.clone_from(title);
                        changed = true;
                    }
                }
            }
            if !changed {
                return false;
            }
        }

        Action::CloseTab { id, now, fallback } => {
            let Some(index) = data.tabs.iter().position(|tab| &tab.id == id) else {
                return false;
            };
            let tab = data.tabs.remove(index);
            let space = &tab.space_id;
            // Its pair's other page is next in line, then its neighbor in the space, the one after it first.
            let (before, after) = data.tabs.split_at(index);
            let heir = data
                .tab_pairs
                .iter()
                .find_map(|pair| pair.other(id))
                .or_else(|| {
                    after
                        .iter()
                        .chain(before.iter().rev())
                        .find(|entry| &entry.space_id == space)
                        .map(|entry| &entry.id)
                })
                .cloned();
            let current = data.active_tab_ids.get(space) == Some(id);
            let on_screen = &data.active_tab_id == id;
            match heir {
                Some(heir) => {
                    if on_screen {
                        data.active_tab_id.clone_from(&heir);
                    }
                    if current {
                        data.active_tab_ids.insert(space.clone(), heir);
                    }
                }
                // The space on screen always has a tab.
                None if space == &data.active_space_id => {
                    let blank = BrowserTab {
                        space_id: space.clone(),
                        folder_id: None,
                        ..fallback.clone()
                    };
                    data.active_tab_id.clone_from(&blank.id);
                    data.active_tab_ids.insert(space.clone(), blank.id.clone());
                    data.tabs.push(blank);
                }
                None => {
                    data.active_tab_ids.remove(space);
                }
            }
            if !tab.url.is_empty() && !tab.private {
                data.archive = archive_tabs(&data.archive, std::slice::from_ref(&tab), *now);
            }
        }

        Action::RestoreTab {
            id,
            restored_id,
            now,
        } => {
            let Some(pos) = data.archive.iter().position(|tab| &tab.tab.id == id) else {
                return false;
            };
            let mut restored = data.archive.remove(pos).tab;
            data.archive.retain(|entry| &entry.tab.id != id);
            restored.id.clone_from(restored_id);
            if !has_space(data, &restored.space_id) {
                restored.space_id = PERSONAL_SPACE_ID.into();
            }
            FolderLocation::repair(&data.folders, &mut restored);
            restored.last_visit = *now;
            data.active_space_id.clone_from(&restored.space_id);
            data.active_tab_id.clone_from(&restored.id);
            data.active_tab_ids
                .insert(restored.space_id.clone(), restored.id.clone());
            data.tabs.push(restored);
        }

        Action::CreateSpace { space, blank_tab } => {
            let name = js::trim(&space.name);
            if space.id.is_empty()
                || space.id == private::PRIVATE_SPACE_ID
                || has_space(data, &space.id)
                || name.is_empty()
                || data.all_tabs().any(|tab| tab.id == blank_tab.id)
            {
                return false;
            }
            data.spaces.push(BrowserSpace {
                name: js::slice(name, NAME_LIMIT),
                ..space.clone()
            });
            data.spaces = with_space_emoji(std::mem::take(&mut data.spaces));
            data.tabs.push(BrowserTab {
                space_id: space.id.clone(),
                folder_id: None,
                ..blank_tab.clone()
            });
            data.active_space_id.clone_from(&space.id);
            data.active_tab_ids
                .insert(space.id.clone(), blank_tab.id.clone());
            data.active_tab_id.clone_from(&blank_tab.id);
        }

        Action::RenameSpace { id, name } => {
            let name = js::trim(name);
            if !has_space(data, id) || name.is_empty() {
                return false;
            }
            let clipped = js::slice(name, NAME_LIMIT);
            for space in data.spaces.iter_mut().filter(|space| &space.id == id) {
                space.name.clone_from(&clipped);
            }
        }

        Action::SetSpaceIcon { id, icon } => {
            // Every space wears an emoji: none isn't a choice.
            let Some(icon) = icon
                .as_deref()
                .map(|icon| js::slice(js::trim(icon), SPACE_ICON_LENGTH))
                .filter(|icon| !icon.is_empty())
            else {
                return false;
            };
            if !has_space(data, id) {
                return false;
            }
            for space in data.spaces.iter_mut().filter(|space| &space.id == id) {
                space.icon = Some(icon.clone());
            }
        }

        Action::SetSpaceColor { id, color } => {
            if !data
                .spaces
                .iter()
                .any(|space| &space.id == id && space.color != *color)
            {
                return false;
            }
            for space in data.spaces.iter_mut().filter(|space| &space.id == id) {
                space.color = *color;
                if let Some(details) = data.portable_details.get_mut(id) {
                    details.color = None;
                    details.theme = None;
                }
            }
        }

        Action::ReorderSpace { id, to } => {
            let Some(from) = data.spaces.iter().position(|space| &space.id == id) else {
                return false;
            };
            let to = (*to).clamp(0, data.spaces.len() as i64 - 1) as usize;
            if from == to {
                return false;
            }
            let moved = data.spaces.remove(from);
            data.spaces.insert(to, moved);
        }

        Action::DeleteSpace { id, blank_tab } => {
            // As on the desktop, a space goes with everything it kept. The personal space syncs, so it stays.
            let Some(index) = data.spaces.iter().position(|space| &space.id == id) else {
                return false;
            };
            if id == PERSONAL_SPACE_ID || data.spaces.len() < 2 {
                return false;
            }
            data.spaces.retain(|space| &space.id != id);
            data.link_routes.retain(|_, target| target != id);
            data.portable_details.remove(id);
            // The space before it in the bar takes the screen, as the desktop's does.
            let active_space_id = if &data.active_space_id == id {
                data.spaces[index.saturating_sub(1)].id.clone()
            } else {
                data.active_space_id.clone()
            };
            data.tabs.retain(|tab| &tab.space_id != id);
            data.active_tab_ids.remove(id);
            let mut active_tab_id = if data.tabs.iter().any(|tab| tab.id == data.active_tab_id) {
                data.active_tab_id.clone()
            } else {
                data.active_tab_ids
                    .get(&active_space_id)
                    .cloned()
                    .unwrap_or_default()
            };
            if active_tab_id.is_empty() || !data.tabs.iter().any(|tab| tab.id == active_tab_id) {
                active_tab_id = data
                    .tabs
                    .iter()
                    .rev()
                    .find(|tab| tab.space_id == active_space_id)
                    .map(|tab| tab.id.clone())
                    .unwrap_or_default();
            }
            if active_tab_id.is_empty() {
                let mut blank = blank_tab.clone();
                blank.space_id.clone_from(&active_space_id);
                blank.folder_id = None;
                active_tab_id.clone_from(&blank.id);
                data.tabs.push(blank);
            }
            data.folders.retain(|folder| &folder.space_id != id);
            data.pinned_sites.retain(|site| &site.space_id != id);
            data.history.retain(|entry| &entry.space_id != id);
            data.bookmarks.remove(id);
            data.archive.retain(|tab| &tab.tab.space_id != id);
            data.active_tab_ids
                .insert(active_space_id.clone(), active_tab_id.clone());
            data.active_space_id = active_space_id;
            data.active_tab_id = active_tab_id;
        }

        Action::SelectSpace { id, blank_tab } => {
            if !has_space(data, id) {
                return false;
            }
            let retained = data.active_tab_ids.get(id).filter(|retained| {
                data.tabs
                    .iter()
                    .any(|tab| &tab.space_id == id && &tab.id == *retained)
            });
            let found = retained.cloned().or_else(|| {
                data.tabs
                    .iter()
                    .rev()
                    .find(|tab| &tab.space_id == id)
                    .map(|tab| tab.id.clone())
            });
            let active_tab_id = match found {
                Some(tab_id) => tab_id,
                None => {
                    let Some(mut blank) = blank_tab.clone() else {
                        return false;
                    };
                    blank.space_id.clone_from(id);
                    blank.folder_id = None;
                    let tab_id = blank.id.clone();
                    data.tabs.push(blank);
                    tab_id
                }
            };
            data.active_space_id.clone_from(id);
            data.active_tab_ids
                .insert(id.clone(), active_tab_id.clone());
            data.active_tab_id = active_tab_id;
        }

        Action::NewFolder { folder } => {
            if folder.id.is_empty()
                || !has_space(data, &folder.space_id)
                || data.folders.iter().any(|f| f.id == folder.id)
            {
                return false;
            }
            data.folders.push(folder.clone());
        }

        Action::RenameFolder { id, name } => {
            let name = js::trim(name);
            if !data.folders.iter().any(|folder| &folder.id == id) || name.is_empty() {
                return false;
            }
            let clipped = js::slice(name, NAME_LIMIT);
            for folder in data.folders.iter_mut().filter(|folder| &folder.id == id) {
                folder.name.clone_from(&clipped);
            }
        }

        Action::MoveFolder { id, beside, after } => {
            if id == beside {
                return false;
            }
            let Some(at) = data.folders.iter().position(|folder| &folder.id == id) else {
                return false;
            };
            if !FolderLocation::owned(&data.folders, &data.folders[at].space_id, beside) {
                return false;
            }
            let folder = data.folders.remove(at);
            let place = data
                .folders
                .iter()
                .position(|other| &other.id == beside && other.space_id == folder.space_id)
                .expect("checked above");
            data.folders.insert(place + usize::from(*after), folder);
        }

        Action::DeleteFolder { id } => {
            if !data.folders.iter().any(|folder| &folder.id == id) {
                return false;
            }
            data.folders.retain(|folder| &folder.id != id);
            for tab in data
                .tabs
                .iter_mut()
                .filter(|tab| tab.folder_id.as_ref() == Some(id))
            {
                tab.folder_id = None;
            }
            // Its pinned rows stay pinned, loose in the space.
            for site in data
                .pinned_sites
                .iter_mut()
                .filter(|site| site.folder_id.as_ref() == Some(id))
            {
                site.folder_id = None;
            }
        }

        Action::GroupTabs { .. }
        | Action::UngroupTabs { .. }
        | Action::MoveTabs { .. }
        | Action::PinTabs { .. }
        | Action::BindPin { .. } => {
            if super::grid::apply(data, action).is_none() {
                return false;
            }
        }

        Action::ReorderTab { id, beside, after } => {
            let Some(from) = data
                .tabs
                .iter()
                .position(|tab| &tab.id == id && !tab.private)
            else {
                return false;
            };
            // A stack is a single neighbor from outside. Keep an internal reorder inside the stack.
            let mut anchor = beside.as_str();
            for group in &data.tab_groups {
                if group.tab_ids.contains(beside) && !group.tab_ids.contains(id) {
                    let Some(edge) = (if *after {
                        group.tab_ids.last()
                    } else {
                        group.tab_ids.first()
                    }) else {
                        return false;
                    };
                    anchor = edge.as_str();
                }
            }
            let space_id = data.tabs[from].space_id.as_str();
            let Some(beside_raw) = data.tabs.iter().enumerate().find_map(|(i, other)| {
                (i != from && other.id == anchor && other.space_id == space_id).then_some(i)
            }) else {
                return false;
            };
            let beside_pos = if beside_raw > from {
                beside_raw - 1
            } else {
                beside_raw
            };
            let target = beside_pos + usize::from(*after);
            if target == from {
                return false;
            }
            for group in &mut data.tab_groups {
                if !group.tab_ids.contains(beside) {
                    group.tab_ids.retain(|member| member != id);
                }
            }
            let tab = data.tabs.remove(from);
            data.tabs.insert(target, tab);
        }

        Action::MoveTab {
            id,
            space_id,
            folder_id,
        } => {
            let Some(tab) = data.tabs.iter().find(|entry| &entry.id == id) else {
                return false;
            };
            let Some(location) = FolderLocation::new(data, space_id, folder_id.as_deref()) else {
                return false;
            };
            if tab.space_id == location.space && tab.folder_id == location.folder {
                return false;
            }
            let old_space_id = tab.space_id.clone();
            // The space left behind keeps its own current tab (nearest remaining in list order).
            if data.active_tab_ids.get(&old_space_id) == Some(id) {
                match data
                    .tabs
                    .iter()
                    .rev()
                    .find(|entry| entry.space_id == old_space_id && &entry.id != id)
                {
                    Some(left) => data.active_tab_ids.insert(old_space_id, left.id.clone()),
                    None => data.active_tab_ids.remove(&old_space_id),
                };
            }
            for entry in data.tabs.iter_mut().filter(|entry| &entry.id == id) {
                if entry.space_id != *space_id {
                    entry.snapshot = None;
                }
                entry.space_id.clone_from(&location.space);
                entry.folder_id.clone_from(&location.folder);
            }
            // If the tab on screen moves, its space follows it.
            if &data.active_tab_id == id && space_id != &data.active_space_id {
                data.active_space_id.clone_from(space_id);
                data.active_tab_ids.insert(space_id.clone(), id.clone());
            }
        }

        Action::PinSite {
            tab_id,
            pin_id,
            kind,
            folder_id,
        } => {
            // Pins a tab's page in its space, or unpins it there when it is pinned already the same way.
            let Some(tab) = data
                .tabs
                .iter()
                .find(|entry| &entry.id == tab_id)
                .filter(|tab| !tab.private && !tab.url.is_empty())
            else {
                return false;
            };
            let tab_space_id = tab.space_id.clone();
            let tab_url = tab.url.clone();
            let tab_title = tab.title.clone();
            let tab_favicon = tab.favicon.clone();
            let Some(location) =
                FolderLocation::pin(data, &tab_space_id, *kind, folder_id.as_deref())
            else {
                return false;
            };
            let folder_id = location.folder;
            let existing = data
                .pinned_sites
                .iter()
                .find(|site| site.space_id == tab_space_id && site.url == tab_url)
                .map(|site| {
                    (
                        site.id.clone(),
                        site.kind == *kind && site.folder_id == folder_id,
                    )
                });
            data.pinned_sites
                .retain(|site| !(site.space_id == tab_space_id && site.url == tab_url));
            if existing.as_ref().is_some_and(|(_, same)| *same) {
                super::grid::normalize(data);
                return true;
            }
            data.pinned_sites.push(PinnedSite {
                id: existing.map_or_else(|| pin_id.clone(), |(id, _)| id),
                url: tab_url,
                title: tab_title,
                favicon: tab_favicon,
                space_id: tab_space_id,
                kind: *kind,
                folder_id,
            });
        }

        Action::SyncSpacePins {
            space_id,
            pins,
            folders,
        } => {
            // The chain's pins for a space take the place of the phone's: they were made from the phone's last time round.
            if !has_space(data, space_id) {
                return false;
            }
            let mut favicons: HashMap<&str, Option<&String>> = HashMap::new();
            for site in &data.pinned_sites {
                favicons.insert(&site.url, site.favicon.as_ref());
            }
            let folders: Vec<BrowserFolder> = folders
                .iter()
                .map(|folder| BrowserFolder {
                    space_id: space_id.clone(),
                    ..folder.clone()
                })
                .collect();
            let folder_ids: HashSet<&str> =
                folders.iter().map(|folder| folder.id.as_str()).collect();
            let pins: Vec<PinnedSite> =
                pins.iter()
                    .map(|site| PinnedSite {
                        space_id: space_id.clone(),
                        favicon: site.favicon.clone().or_else(|| {
                            favicons.get(site.url.as_str()).copied().flatten().cloned()
                        }),
                        folder_id: site.folder_id.clone().filter(|folder| {
                            site.kind == PinKind::Row
                                && !folder.is_empty()
                                && folder_ids.contains(folder.as_str())
                        }),
                        ..site.clone()
                    })
                    .collect();
            data.pinned_sites.retain(|site| &site.space_id != space_id);
            data.pinned_sites.extend(pins);
            data.folders.retain(|folder| &folder.space_id != space_id);
            data.folders.extend(folders);
            for tab in data.tabs.iter_mut().filter(|tab| &tab.space_id == space_id) {
                FolderLocation::repair(&data.folders, tab);
            }
        }

        Action::SyncSpaces { added, changed } => {
            // Spaces the computer has come in; ones renamed or given an emoji there change here. The space showing stays.
            let known: HashSet<&str> = data.spaces.iter().map(|space| space.id.as_str()).collect();
            let changes: HashMap<&str, &SpaceChange> = changed
                .iter()
                .map(|change| (change.id.as_str(), change))
                .collect();
            let mut spaces: Vec<BrowserSpace> = data
                .spaces
                .iter()
                .map(|space| match changes.get(space.id.as_str()) {
                    Some(change) => {
                        let name = js::slice(js::trim(&change.name), NAME_LIMIT);
                        BrowserSpace {
                            id: space.id.clone(),
                            name: if name.is_empty() {
                                space.name.clone()
                            } else {
                                name
                            },
                            color: change.color,
                            icon: change
                                .icon
                                .as_deref()
                                .map(|icon| js::slice(icon, SPACE_ICON_LENGTH))
                                .filter(|icon| !icon.is_empty()),
                        }
                    }
                    None => space.clone(),
                })
                .collect();
            spaces.extend(
                added
                    .iter()
                    .filter(|space| !known.contains(space.id.as_str()))
                    .cloned(),
            );
            data.spaces = with_space_emoji(spaces);
        }

        Action::MovePin {
            id,
            kind,
            folder_id,
            beside,
            after,
        } => {
            let Some(at) = data.pinned_sites.iter().position(|site| &site.id == id) else {
                return false;
            };
            // A deleted drop target leaves the row loose. An existing target
            // in another space must still fail the ownership check.
            let target = FolderLocation::drop_target(data, folder_id.as_deref());
            let Some(location) =
                FolderLocation::pin(data, &data.pinned_sites[at].space_id, *kind, target)
            else {
                return false;
            };
            let mut site = data.pinned_sites.remove(at);
            site.kind = *kind;
            site.folder_id = location.folder;
            let place = beside
                .as_ref()
                .filter(|beside| *beside != id)
                .and_then(|beside| data.pinned_sites.iter().position(|site| &site.id == beside))
                .map_or(at, |place| place + usize::from(*after));
            data.pinned_sites.insert(place, site);
        }

        Action::RemovePin { id } => data.pinned_sites.retain(|site| &site.id != id),

        Action::AddPin { site, index } => {
            if (site.kind != PinKind::Row && site.folder_id.is_some())
                || FolderLocation::new(data, &site.space_id, site.folder_id.as_deref()).is_none()
                || data
                    .pinned_sites
                    .iter()
                    .any(|entry| entry.space_id == site.space_id && entry.url == site.url)
            {
                return false;
            }
            let pos = splice_index(*index, data.pinned_sites.len());
            data.pinned_sites.insert(pos, site.clone());
        }

        Action::Wallpaper { id, photo } => {
            // A new photo replaces the old one; picking a built-in keeps the photo for switching back.
            let current = &data.preferences.wallpaper_photo;
            let photo = if *id == WallpaperId::Photo {
                photo.clone().or_else(|| current.clone())
            } else {
                current.clone()
            };
            if *id == WallpaperId::Photo && !photo.as_deref().is_some_and(js::is_file_uri) {
                return false;
            }
            if *id == data.preferences.wallpaper && &photo == current {
                return false;
            }
            data.preferences.wallpaper = *id;
            data.preferences.wallpaper_photo = photo;
        }

        Action::WallpaperColor { hue, saturation } => {
            let Some(color) = wallpaper_color(*hue, *saturation) else {
                return false;
            };
            let current = &data.preferences;
            if current.wallpaper == WallpaperId::Color && current.wallpaper_color == color {
                return false;
            }
            data.preferences.wallpaper = WallpaperId::Color;
            data.preferences.wallpaper_color = color;
        }

        Action::WallpaperGrain { level } => {
            let level = (*level).clamp(0, 100);
            if level == data.preferences.wallpaper_grain {
                return false;
            }
            data.preferences.wallpaper_grain = level;
        }

        Action::ClearHistory { space_id } => {
            let before = data.history.len();
            match space_id {
                Some(space_id) => data.history.retain(|entry| &entry.space_id != space_id),
                None => data.history.clear(),
            }
            if data.history.len() == before {
                return false;
            }
            forget_unseen_icons(data);
        }

        Action::Favicon { host, uri } => {
            if data.favicons.get(host) == uri.as_ref() {
                return false;
            }
            data.favicons.shift_remove(host);
            if let Some(uri) = uri {
                // Oldest first, so the cap drops the icons fetched longest ago.
                data.favicons.insert(host.clone(), uri.clone());
                let excess = data.favicons.len().saturating_sub(FAVICON_LIMIT);
                data.favicons.drain(..excess);
            }
        }

        Action::SearchEngine { id, custom_url } => {
            if id.is_empty() {
                return false;
            }
            match custom_url {
                Some(custom_url) => {
                    let custom_url = js::trim(custom_url);
                    if !js::is_custom_search_url(custom_url) {
                        return false;
                    }
                    data.preferences.search_engine_id.clone_from(id);
                    data.preferences.custom_search_url = Some(custom_url.to_owned());
                }
                None => {
                    if id == &data.preferences.search_engine_id {
                        return false;
                    }
                    data.preferences.search_engine_id.clone_from(id);
                }
            }
        }

        Action::ArchiveDays { days } => {
            let allowed = [None, Some(0.5), Some(1.0), Some(7.0), Some(30.0)];
            if !allowed.contains(days) || *days == data.preferences.archive_after_days {
                return false;
            }
            data.preferences.archive_after_days = *days;
        }

        Action::BlockContent { enabled } => {
            if *enabled == data.preferences.block_content {
                return false;
            }
            data.preferences.block_content = *enabled;
        }

        Action::TipSeen { id } => {
            if data.preferences.tips_seen.contains(id) {
                return false;
            }
            data.preferences.tips_seen.push(*id);
        }

        Action::WelcomeAgain => {
            data.preferences.welcomed = false;
            data.preferences.tips_seen.clear();
        }

        Action::PauseBlocking { host, paused } => {
            let lower = host.to_lowercase();
            let host = lower.strip_prefix("www.").unwrap_or(&lower);
            let hosts = &mut data.preferences.blocking_paused_hosts;
            if host.is_empty() || hosts.iter().any(|entry| entry == host) == *paused {
                return false;
            }
            if *paused {
                hosts.push(host.to_owned());
            } else {
                hosts.retain(|entry| entry != host);
            }
        }

        Action::LockPrivateTabs { enabled } => {
            if *enabled == data.preferences.lock_private_tabs {
                return false;
            }
            data.preferences.lock_private_tabs = *enabled;
        }

        Action::Left { now } => data.left_at = Some(*now),

        Action::Preferences { update } => {
            // Only the updated keys come from the parse, so untouched preferences stay as they are.
            let mut merged = preferences_json(&data.preferences);
            let serde_json::Value::Object(changes) =
                serde_json::to_value(update).unwrap_or_default()
            else {
                return false;
            };
            merged.extend(changes.clone());
            let parsed = preferences_json(&parse_preferences(&merged));
            let current = preferences_json(&data.preferences);
            if changes
                .keys()
                .all(|key| parsed.get(key) == current.get(key))
            {
                return false;
            }
            let mut updated = current;
            for key in changes.keys() {
                match parsed.get(key) {
                    Some(value) => updated.insert(key.clone(), value.clone()),
                    // Left out of the document at its default.
                    None => updated.remove(key),
                };
            }
            let Ok(next_prefs) = serde_json::from_value(serde_json::Value::Object(updated)) else {
                return false;
            };
            data.preferences = next_prefs;
        }

        Action::ReaderSettingsChange { settings } => {
            let reader = parse_reader_settings(
                &serde_json::to_value(settings).unwrap_or_default(),
                data.preferences.reader,
            );
            if reader == data.preferences.reader {
                return false;
            }
            data.preferences.reader = reader;
        }

        Action::HiddenElements { host, selectors } => {
            let Some(host) = js::normalize_host(host) else {
                return false;
            };
            let selectors = parse_selectors(&serde_json::to_value(selectors).unwrap_or_default());
            let unchanged = match data.preferences.hidden_elements.get(&host) {
                Some(previous) => *previous == selectors,
                None => selectors.is_empty(),
            };
            if unchanged {
                return false;
            }
            if selectors.is_empty() {
                data.preferences.hidden_elements.remove(&host);
            } else {
                data.preferences.hidden_elements.insert(host, selectors);
            }
        }

        Action::SiteSettings { host, update } => {
            let Some(host) = js::normalize_host(host) else {
                return false;
            };
            let setting = parse_site_setting_input(update);
            if data.preferences.site_settings.get(&host) == Some(&setting) {
                return false;
            }
            // An entry with nothing of its own left adds nothing; the site follows the globals again.
            if setting.is_default() {
                data.preferences.site_settings.remove(&host);
            } else {
                data.preferences.site_settings.insert(host, setting);
            }
        }

        Action::Download { update, now } => {
            let existing_pos = data.downloads.iter().position(|item| item.id == update.id);
            let state = match update.state {
                DownloadEventState::Started | DownloadEventState::Progress => {
                    DownloadState::Downloading
                }
                DownloadEventState::Finished => DownloadState::Finished,
                DownloadEventState::Failed => DownloadState::Failed,
                DownloadEventState::Cancelled => DownloadState::Cancelled,
            };
            fn non_empty_ref(value: &Option<String>) -> Option<&str> {
                value.as_deref().filter(|value| !value.is_empty())
            }
            if let Some(pos) = existing_pos {
                let previous = &data.downloads[pos];
                // The engine says nothing more after a final state; a late progress update can't revive it.
                if previous.state != DownloadState::Downloading {
                    return false;
                }
                let next_url = if update.url.is_empty() {
                    previous.url.as_str()
                } else {
                    update.url.as_str()
                };
                // The engine knows the real name once the response arrives; a cancelled update may not.
                let next_filename = if !update.filename.is_empty() && update.filename != "download"
                {
                    update.filename.as_str()
                } else {
                    previous.filename.as_str()
                };
                let next_total = if update.total != 0 {
                    update.total
                } else {
                    previous.total
                };
                let next_path = non_empty_ref(&update.path).or(previous.path.as_deref());
                let next_error = non_empty_ref(&update.error);
                let next_waiting =
                    non_empty_ref(&update.waiting).filter(|_| state == DownloadState::Downloading);
                // Engines repeat unchanged progress; keep the same state so nothing re-renders.
                if previous.url == next_url
                    && previous.filename == next_filename
                    && previous.state == state
                    && previous.received == update.received
                    && previous.total == next_total
                    && previous.path.as_deref() == next_path
                    && previous.error.as_deref() == next_error
                    && previous.waiting.as_deref() == next_waiting
                    && previous.private == update.private
                {
                    return false;
                }
                let entry = &mut data.downloads[pos];
                if !update.url.is_empty() && entry.url != update.url {
                    entry.url.clone_from(&update.url);
                }
                if !update.filename.is_empty()
                    && update.filename != "download"
                    && entry.filename != update.filename
                {
                    entry.filename.clone_from(&update.filename);
                }
                entry.state = state;
                entry.received = update.received;
                if update.total != 0 {
                    entry.total = update.total;
                }
                if let Some(path) = non_empty_ref(&update.path)
                    && entry.path.as_deref() != Some(path)
                {
                    entry.path = Some(path.to_owned());
                }
                let error_ref = non_empty_ref(&update.error);
                if entry.error.as_deref() != error_ref {
                    entry.error = error_ref.map(str::to_owned);
                }
                let waiting_ref =
                    non_empty_ref(&update.waiting).filter(|_| state == DownloadState::Downloading);
                if entry.waiting.as_deref() != waiting_ref {
                    entry.waiting = waiting_ref.map(str::to_owned);
                }
                entry.private = update.private;
            } else {
                let item = DownloadItem {
                    id: update.id.clone(),
                    url: update.url.clone(),
                    filename: update.filename.clone(),
                    state,
                    received: update.received,
                    total: update.total,
                    path: non_empty_ref(&update.path).map(str::to_owned),
                    error: non_empty_ref(&update.error).map(str::to_owned),
                    waiting: non_empty_ref(&update.waiting)
                        .filter(|_| state == DownloadState::Downloading)
                        .map(str::to_owned),
                    started_at: *now,
                    private: update.private,
                    profile: non_empty_ref(&update.profile).map(str::to_owned),
                };
                data.downloads.insert(0, item);
            }
            data.downloads.truncate(DOWNLOAD_LIMIT);
        }

        Action::ArchiveStale { now } => {
            let Some(days) = data.preferences.archive_after_days else {
                return false;
            };
            let cutoff = *now as f64 - days * DAY;
            // Fast path: if no tab is even old enough to archive, skip allocating pinned/stale sets.
            let any_candidate = data.tabs.iter().any(|tab| {
                !tab.private
                    && tab.id != data.active_tab_id
                    && !tab.url.is_empty()
                    && (tab.last_visit as f64) < cutoff
            });
            if !any_candidate {
                return false;
            }
            let pinned: HashSet<&str> = data
                .pinned_sites
                .iter()
                .map(|pin| pin.url.as_str())
                .collect();
            let companion = data
                .tab_pairs
                .iter()
                .find_map(|p| p.other(&data.active_tab_id));
            let stale: Vec<BrowserTab> = data
                .tabs
                .iter()
                .filter(|tab| {
                    !tab.private
                        && tab.id != data.active_tab_id
                        && Some(&tab.id) != companion
                        && !tab.url.is_empty()
                        && (tab.last_visit as f64) < cutoff
                        && !pinned.contains(tab.url.as_str())
                        && !data.pin_tabs.values().any(|id| *id == tab.id)
                })
                .cloned()
                .collect();
            if stale.is_empty() {
                return false;
            }
            let ids: HashSet<&str> = stale.iter().map(|tab| tab.id.as_str()).collect();
            data.active_tab_ids
                .retain(|space_id, tab_id| !ids.contains(tab_id.as_str()) && !space_id.is_empty());
            data.tabs.retain(|tab| !ids.contains(tab.id.as_str()));
            data.archive = archive_tabs(&data.archive, &stale, *now);
        }
    }
    if matches!(
        action,
        Action::CloseTab { .. }
            | Action::DeleteSpace { .. }
            | Action::ReorderTab { .. }
            | Action::MoveTab { .. }
            | Action::RemovePin { .. }
            | Action::SyncSpacePins { .. }
            | Action::GroupTabs { .. }
            | Action::UngroupTabs { .. }
            | Action::MoveTabs { .. }
            | Action::PinTabs { .. }
            | Action::BindPin { .. }
    ) || data.tabs.len() < prev_tabs_len
        || data.pinned_sites.len() < prev_pins_len
    {
        super::grid::normalize(data);
    }
    if prev_active
        .as_deref()
        .is_some_and(|old| old != data.active_tab_id)
    {
        super::pairs::focus(data);
    }
    true
}

pub(super) struct FolderLocation {
    space: String,
    folder: Option<String>,
}

impl FolderLocation {
    pub(super) fn new(data: &BrowserData, space: &str, folder: Option<&str>) -> Option<Self> {
        has_space(data, space).then_some(())?;
        if folder.is_some_and(|id| !Self::owned(&data.folders, space, id)) {
            return None;
        }
        Some(Self {
            space: space.to_owned(),
            folder: folder.map(str::to_owned),
        })
    }

    // Keep foreign IDs for ownership validation. Only vanished folders become loose rows.
    pub(super) fn drop_target<'a>(data: &BrowserData, folder: Option<&'a str>) -> Option<&'a str> {
        folder.filter(|id| data.folders.iter().any(|folder| folder.id == *id))
    }

    pub(super) fn pin(
        data: &BrowserData,
        space: &str,
        kind: PinKind,
        folder: Option<&str>,
    ) -> Option<Self> {
        let mut location = Self::new(data, space, folder)?;
        // A single pin can carry its previous row folder when promoted to Essential.
        if kind != PinKind::Row {
            location.folder = None;
        }
        Some(location)
    }

    // Parsing has resolved the space before the complete store is available.
    pub(super) fn owned(folders: &[BrowserFolder], space: &str, id: &str) -> bool {
        !id.is_empty() && folders.iter().any(|f| f.space_id == space && f.id == id)
    }

    pub(super) fn repair(folders: &[BrowserFolder], tab: &mut BrowserTab) {
        if tab
            .folder_id
            .as_deref()
            .is_some_and(|id| !Self::owned(folders, &tab.space_id, id))
        {
            tab.folder_id = None;
        }
    }
}

/// Where `Array.prototype.splice(index, 0, item)` puts an item: negative indexes count from the end.
fn splice_index(index: i64, len: usize) -> usize {
    let len = len as i64;
    (if index < 0 {
        (len + index).max(0)
    } else {
        index.min(len)
    }) as usize
}

#[cfg(test)]
mod parity_tests {
    use super::*;
    use crate::store::bookmarks::BOOKMARKS_ROOT;

    fn tab(id: &str, url: &str, space: &str, private: bool) -> BrowserTab {
        create_tab(id, 100, url, private, space)
    }

    fn rich_state() -> BrowserData {
        let mut data = initial_browser_data(
            tab("t1", "https://one.example/", PERSONAL_SPACE_ID, false),
            BrowserPreferences::default(),
        );
        let setup_actions = vec![
            Action::NewTab {
                tab: tab("t2", "https://two.example/", PERSONAL_SPACE_ID, false),
                background: false,
            },
            Action::NewTab {
                tab: tab("t3", "https://three.example/", PERSONAL_SPACE_ID, false),
                background: true,
            },
            Action::NewTab {
                tab: tab("priv", "https://secret.example/", PERSONAL_SPACE_ID, true),
                background: true,
            },
            Action::CreateSpace {
                space: BrowserSpace {
                    id: "work".into(),
                    name: "Work".into(),
                    color: SpaceColor::Green,
                    icon: Some("💼".into()),
                },
                blank_tab: tab("w1", "https://work.example/", "work", false),
            },
            Action::SelectSpace {
                id: PERSONAL_SPACE_ID.into(),
                blank_tab: None,
            },
            Action::NewFolder {
                folder: BrowserFolder {
                    id: "f1".into(),
                    space_id: PERSONAL_SPACE_ID.into(),
                    name: "Reads".into(),
                },
            },
            Action::NewFolder {
                folder: BrowserFolder {
                    id: "f2".into(),
                    space_id: PERSONAL_SPACE_ID.into(),
                    name: "Refs".into(),
                },
            },
            Action::Visit {
                space_id: PERSONAL_SPACE_ID.into(),
                url: "https://one.example/".into(),
                title: "One".into(),
                favicon: None,
                now: 150,
            },
            Action::AddBookmarks {
                space_id: PERSONAL_SPACE_ID.into(),
                nodes: vec![
                    BookmarkNode::Folder {
                        id: "bf1".into(),
                        parent_id: Some(BOOKMARKS_ROOT.into()),
                        title: "Sub".into(),
                        children: vec!["bm1".into()],
                        added_at: 1,
                    },
                    BookmarkNode::Url {
                        id: "bm1".into(),
                        parent_id: "bf1".into(),
                        title: "https://one.example/".into(),
                        url: "https://one.example/".into(),
                        added_at: 2,
                    },
                ],
            },
            Action::PinSite {
                tab_id: "t1".into(),
                pin_id: "p1".into(),
                kind: PinKind::Row,
                folder_id: Some("f1".into()),
            },
            Action::PairTabs {
                left_id: "t1".into(),
                right_id: "t2".into(),
            },
            Action::GroupTabs {
                ids: vec!["t2".into(), "t3".into()],
                group_id: "g1".into(),
                title: "Stack".into(),
                color: SpaceColor::Violet,
                collapsed: false,
            },
            Action::Favicon {
                host: "one.example".into(),
                uri: Some("file:///fav/one.png".into()),
            },
            Action::Download {
                update: DownloadEvent {
                    id: "d1".into(),
                    url: "https://one.example/file.zip".into(),
                    filename: "file.zip".into(),
                    state: DownloadEventState::Started,
                    received: 10,
                    total: 100,
                    path: None,
                    error: None,
                    waiting: Some("Starting".into()),
                    private: false,
                    profile: Some("prof".into()),
                },
                now: 200,
            },
        ];
        for action in &setup_actions {
            assert!(
                super::super::grid::apply_in_place(&mut data, action),
                "setup failed on {action:?}"
            );
        }
        data
    }

    #[test]
    fn a_page_title_stays_in_the_reporting_space() {
        let mut data = rich_state();
        let url = "https://one.example/";
        apply_in_place(
            &mut data,
            &Action::Visit {
                space_id: "work".into(),
                url: url.into(),
                title: "Old".into(),
                favicon: None,
                now: 600,
            },
        );
        let personal = data.bookmarks["personal"].clone();
        apply_in_place(
            &mut data,
            &Action::PageTitle {
                space_id: "work".into(),
                url: url.into(),
                title: "Work".into(),
            },
        );
        assert_eq!(data.bookmarks["personal"], personal);
        assert_eq!(
            data.history
                .iter()
                .find(|e| e.space_id == "personal")
                .unwrap()
                .title,
            "One"
        );
        assert_eq!(
            data.history
                .iter()
                .find(|e| e.space_id == "work")
                .unwrap()
                .title,
            "Work"
        );
    }

    #[test]
    fn editing_a_saved_page_preserves_order_and_requires_a_valid_destination() {
        let mut data = rich_state();
        let edit = |space: &str, folder: &str, url: &str| Action::EditBookmark {
            source: "personal".into(),
            space_id: space.into(),
            id: "bm1".into(),
            parent_id: folder.into(),
            title: "Updated".into(),
            url: url.into(),
        };
        let url = "https://example.org/";
        assert_action_parity(&data, &edit("work", BOOKMARKS_ROOT, "example.org/"), false);
        assert_action_parity(&data, &edit("work", "missing", url), false);
        let next = BookmarkNode::Url {
            id: "next".into(),
            parent_id: "bf1".into(),
            title: "Next".into(),
            url: "https://next.org/".into(),
            added_at: 3,
        };
        apply_in_place(
            &mut data,
            &Action::SaveBookmark {
                space_id: "personal".into(),
                bookmark: next,
            },
        );
        assert!(apply_in_place(&mut data, &edit("personal", "bf1", url)));
        assert_eq!(
            folder_children(&data.bookmarks["personal"], "bf1").unwrap(),
            &["bm1", "next"]
        );
        assert!(apply_in_place(
            &mut data,
            &edit("work", BOOKMARKS_ROOT, url)
        ));
        assert!(!data.bookmarks["personal"].contains_key("bm1"));
        assert!(data.bookmarks["work"].contains_key("bm1"));
    }

    #[test]
    fn folders_are_owned_by_the_destination_space() {
        let mut data = rich_state();
        data.folders.push(BrowserFolder {
            id: "work-folder".into(),
            space_id: "work".into(),
            name: "Projects".into(),
        });
        let move_tab = |space: &str| Action::MoveTab {
            id: "w1".into(),
            space_id: space.into(),
            folder_id: Some("f1".into()),
        };
        for action in [
            move_tab("work"),
            Action::MovePin {
                id: "p1".into(),
                kind: PinKind::Row,
                folder_id: Some("work-folder".into()),
                beside: None,
                after: false,
            },
            Action::PinSite {
                tab_id: "w1".into(),
                pin_id: "p2".into(),
                kind: PinKind::Row,
                folder_id: Some("f1".into()),
            },
        ] {
            assert_action_parity(&data, &action, false);
        }
        let loose = reduce(
            &data,
            &Action::MovePin {
                id: "p1".into(),
                kind: PinKind::Row,
                folder_id: Some("missing".into()),
                beside: None,
                after: false,
            },
        )
        .unwrap();
        assert_eq!(loose.pinned_sites[0].folder_id, None);
        assert!(apply_in_place(&mut data, &move_tab(PERSONAL_SPACE_ID)));
        let moved = data.tabs.iter().find(|t| t.id == "w1").unwrap().clone();
        assert_eq!(moved.folder_id.as_deref(), Some("f1"));
        assert_eq!(moved.space_id, PERSONAL_SPACE_ID);
        assert!(apply_in_place(
            &mut data,
            &Action::ImportArchive {
                tabs: vec![moved],
                now: 300
            }
        ));
        assert!(apply_in_place(
            &mut data,
            &Action::SyncSpacePins {
                space_id: PERSONAL_SPACE_ID.into(),
                pins: vec![],
                folders: vec![]
            }
        ));
        assert!(data.tabs.iter().all(|t| t.folder_id.is_none()));
        assert!(apply_in_place(
            &mut data,
            &Action::RestoreTab {
                id: "w1".into(),
                restored_id: "restored".into(),
                now: 400
            }
        ));
        assert!(
            data.tabs
                .iter()
                .find(|t| t.id == "restored")
                .unwrap()
                .folder_id
                .is_none()
        );
        assert!(reduce(&data, &move_tab(PERSONAL_SPACE_ID)).is_none());
    }

    #[test]
    fn add_pin_requires_a_valid_owner_and_row_folder() {
        let data = rich_state();
        let add = |space: &str, kind: PinKind, folder: Option<&str>| Action::AddPin {
            site: PinnedSite {
                id: "new".into(),
                url: "https://new.example/".into(),
                space_id: space.into(),
                kind,
                folder_id: folder.map(str::to_owned),
                ..data.pinned_sites[0].clone()
            },
            index: 0,
        };
        for action in [
            add("work", PinKind::Row, Some("f1")),
            add("missing", PinKind::Row, None),
            add(PERSONAL_SPACE_ID, PinKind::Row, Some("deleted")),
            add(PERSONAL_SPACE_ID, PinKind::Essential, Some("f1")),
        ] {
            assert_action_parity(&data, &action, false);
        }
        assert_action_parity(
            &data,
            &add(PERSONAL_SPACE_ID, PinKind::Row, Some("f1")),
            true,
        );
    }

    #[test]
    fn reload_recovers_foreign_tab_and_pin_folders_at_root() {
        let mut data = rich_state();
        data.tabs
            .iter_mut()
            .find(|t| t.id == "w1")
            .unwrap()
            .folder_id = Some("f1".into());
        data.pinned_sites[0].space_id = "work".into();
        let mut saved = serde_json::to_value(&data).unwrap();
        saved["version"] = serde_json::json!(2);
        let loaded = crate::store::parse::parse_browser_data(&saved, &data).unwrap();
        assert!(
            loaded
                .tabs
                .iter()
                .find(|t| t.id == "w1")
                .unwrap()
                .folder_id
                .is_none()
        );
        assert!(loaded.pinned_sites[0].folder_id.is_none());
    }

    fn assert_action_parity(base: &BrowserData, action: &Action, expect_changed: bool) {
        let mut in_place = base.clone();
        let changed = apply_in_place(&mut in_place, action);
        let reduced = reduce(base, action);
        assert_eq!(
            changed, expect_changed,
            "unexpected changed flag for {action:?}"
        );
        assert_eq!(
            reduced.is_some(),
            changed,
            "reduce vs apply_in_place mismatch for {action:?}"
        );
        if changed {
            assert_eq!(in_place, reduced.unwrap(), "state mismatch for {action:?}");
        } else {
            assert_eq!(
                in_place, *base,
                "apply_in_place mutated data on no-op {action:?}"
            );
        }

        let mut grid_in_place = base.clone();
        let grid_changed = super::super::grid::apply_in_place(&mut grid_in_place, action);
        let grid_reduced = super::super::grid::reduce(base, action);
        assert_eq!(
            grid_reduced.is_some(),
            grid_changed,
            "grid::reduce vs grid::apply_in_place mismatch for {action:?}"
        );
        if grid_changed {
            assert_eq!(grid_in_place, grid_reduced.unwrap());
        } else {
            assert_eq!(
                grid_in_place, *base,
                "grid::apply_in_place mutated data on no-op {action:?}"
            );
        }
    }

    #[test]
    fn apply_in_place_matches_reduce_across_all_actions_and_never_mutates_on_noop() {
        let base = rich_state();

        // No-op / invalid actions that must NEVER partially mutate `base`
        let noops = vec![
            Action::NewTab {
                tab: tab("t1", "https://dup.example/", PERSONAL_SPACE_ID, false),
                background: false,
            },
            Action::ImportTabs { tabs: vec![] },
            Action::ImportArchive {
                tabs: vec![],
                now: 300,
            },
            Action::ImportHistory { entries: vec![] },
            Action::ImportPins { sites: vec![] },
            Action::AddBookmarks {
                space_id: "missing".into(),
                nodes: vec![],
            },
            Action::ReplaceBookmarks {
                bookmarks: HashMap::new(),
            },
            Action::RemoveBookmark {
                space_id: PERSONAL_SPACE_ID.into(),
                id: BOOKMARKS_ROOT.into(),
            },
            Action::ToggleBookmark {
                space_id: "missing".into(),
                bookmark: BookmarkNode::Url {
                    id: "x".into(),
                    parent_id: BOOKMARKS_ROOT.into(),
                    title: "X".into(),
                    url: "https://x.example/".into(),
                    added_at: 1,
                },
            },
            Action::SaveBookmark {
                space_id: PERSONAL_SPACE_ID.into(),
                bookmark: BookmarkNode::Url {
                    id: "dup".into(),
                    parent_id: "bf1".into(),
                    title: "https://one.example/".into(),
                    url: "https://one.example/".into(),
                    added_at: 3,
                },
            },
            Action::MoveBookmark {
                space_id: PERSONAL_SPACE_ID.into(),
                id: "bf1".into(),
                parent_id: "bf1".into(),
                index: None,
            },
            Action::MoveBookmark {
                space_id: PERSONAL_SPACE_ID.into(),
                id: "bm1".into(),
                parent_id: "bf1".into(),
                index: Some(0),
            },
            Action::RenameBookmark {
                space_id: PERSONAL_SPACE_ID.into(),
                id: "bm1".into(),
                title: "   ".into(),
                url: None,
            },
            Action::PairTabs {
                left_id: "t1".into(),
                right_id: "t1".into(),
            },
            Action::ChangeTabPair {
                left_id: "t1".into(),
                right_id: "t2".into(),
                ratio: Some(0.5),
            },
            Action::ActivateTab {
                id: "t2".into(),
                now: 100,
            },
            Action::ActivateTab {
                id: "missing".into(),
                now: 100,
            },
            Action::UpdateTab {
                id: "t1".into(),
                update: TabUpdate {
                    url: Some("https://one.example/".into()),
                    ..Default::default()
                },
            },
            Action::Visit {
                space_id: "missing".into(),
                url: "https://one.example/".into(),
                title: "One".into(),
                favicon: None,
                now: 300,
            },
            Action::PageTitle {
                space_id: PERSONAL_SPACE_ID.into(),
                url: "https://missing.example/".into(),
                title: "Nope".into(),
            },
            Action::CloseTab {
                id: "missing".into(),
                now: 300,
                fallback: tab("fb", "", PERSONAL_SPACE_ID, false),
            },
            Action::RestoreTab {
                id: "missing".into(),
                restored_id: "r1".into(),
                now: 300,
            },
            Action::RenameSpace {
                id: "work".into(),
                name: "   ".into(),
            },
            Action::SetSpaceIcon {
                id: "work".into(),
                icon: None,
            },
            Action::SetSpaceColor {
                id: "work".into(),
                color: SpaceColor::Green,
            },
            Action::ReorderSpace {
                id: "work".into(),
                to: 1,
            },
            Action::DeleteSpace {
                id: PERSONAL_SPACE_ID.into(),
                blank_tab: tab("fb", "", PERSONAL_SPACE_ID, false),
            },
            Action::SelectSpace {
                id: "missing".into(),
                blank_tab: None,
            },
            Action::NewFolder {
                folder: BrowserFolder {
                    id: "f9".into(),
                    space_id: "missing".into(),
                    name: "Nope".into(),
                },
            },
            Action::RenameFolder {
                id: "f1".into(),
                name: " ".into(),
            },
            Action::DeleteFolder {
                id: "missing".into(),
            },
            // Tricky partial-mutation hazards: missing `beside` / `target == from`
            Action::MoveFolder {
                id: "f1".into(),
                beside: "missing".into(),
                after: true,
            },
            Action::ReorderTab {
                id: "t2".into(),
                beside: "missing".into(),
                after: true,
            },
            Action::ReorderTab {
                id: "t2".into(),
                beside: "t3".into(),
                after: false,
            },
            Action::GroupTabs {
                ids: vec!["t1".into()],
                group_id: "g2".into(),
                title: "TooSmall".into(),
                color: SpaceColor::Blue,
                collapsed: false,
            },
            Action::UngroupTabs {
                ids: vec!["missing".into()],
            },
            Action::MoveTabs {
                ids: vec!["t1".into()],
                space_id: PERSONAL_SPACE_ID.into(),
            },
            Action::PinTabs {
                ids: vec!["t2".into()],
                pin_ids: vec![],
                kind: PinKind::Essential,
                folder_id: None,
                beside: None,
                after: false,
            },
            Action::BindPin {
                id: "p1".into(),
                tab_id: "t2".into(),
            },
            Action::MoveTab {
                id: "t1".into(),
                space_id: PERSONAL_SPACE_ID.into(),
                folder_id: None,
            },
            Action::PinSite {
                tab_id: "priv".into(),
                pin_id: "px".into(),
                kind: PinKind::Essential,
                folder_id: None,
            },
            Action::MovePin {
                id: "missing".into(),
                kind: PinKind::Essential,
                folder_id: None,
                beside: None,
                after: false,
            },
            Action::SyncSpacePins {
                space_id: "missing".into(),
                pins: vec![],
                folders: vec![],
            },
            Action::AddPin {
                site: PinnedSite {
                    id: "dup".into(),
                    url: "https://one.example/".into(),
                    title: "One".into(),
                    favicon: None,
                    space_id: PERSONAL_SPACE_ID.into(),
                    kind: PinKind::Essential,
                    folder_id: None,
                },
                index: 0,
            },
            Action::Favicon {
                host: "one.example".into(),
                uri: Some("file:///fav/one.png".into()),
            },
            Action::ClearHistory {
                space_id: Some("work".into()),
            },
            Action::Wallpaper {
                id: WallpaperId::Bay,
                photo: None,
            },
            Action::WallpaperColor {
                hue: f64::NAN,
                saturation: 0.5,
            },
            Action::WallpaperGrain {
                level: WALLPAPER_GRAIN,
            },
            Action::SearchEngine {
                id: "google".into(),
                custom_url: None,
            },
            Action::ArchiveDays { days: Some(7.0) },
            Action::ArchiveStale { now: 200 },
            Action::BlockContent { enabled: true },
            Action::PauseBlocking {
                host: "one.example".into(),
                paused: false,
            },
            Action::LockPrivateTabs { enabled: false },
            Action::Preferences {
                update: PreferencesUpdate {
                    theme: Some(ThemeChoice::System),
                    ..Default::default()
                },
            },
            Action::ReaderSettingsChange {
                settings: ReaderSettingsInput {
                    theme: ReaderTheme::Paper,
                    font: ReaderFont::Serif,
                    size: 19.0,
                },
            },
            Action::HiddenElements {
                host: "one.example".into(),
                selectors: vec![],
            },
            Action::SiteSettings {
                host: String::new(),
                update: SiteSettingInput {
                    text_size: None,
                    reader: false,
                    desktop_mode: false,
                    block_off: vec![],
                    swipe: None,
                    font: None,
                    fullscreen: false,
                    force_dark: false,
                    mini_player: true,
                    hide_unread: false,
                },
            },
            // Identical download progress tick (NO-OP)
            Action::Download {
                update: DownloadEvent {
                    id: "d1".into(),
                    url: "https://one.example/file.zip".into(),
                    filename: "file.zip".into(),
                    state: DownloadEventState::Progress,
                    received: 10,
                    total: 100,
                    path: None,
                    error: None,
                    waiting: Some("Starting".into()),
                    private: false,
                    profile: Some("prof".into()),
                },
                now: 999,
            },
        ];
        for action in &noops {
            assert_action_parity(&base, action, false);
        }

        // Changing actions covering every mutating arm
        let changes = vec![
            Action::NewTab {
                tab: tab("t4", "https://four.example/", PERSONAL_SPACE_ID, false),
                background: false,
            },
            Action::ImportTabs {
                tabs: vec![tab(
                    "ti",
                    "https://import.example/",
                    PERSONAL_SPACE_ID,
                    false,
                )],
            },
            Action::ImportArchive {
                tabs: vec![tab("ta", "https://arch.example/", PERSONAL_SPACE_ID, false)],
                now: 500,
            },
            Action::ImportHistory {
                entries: vec![HistoryEntry {
                    space_id: PERSONAL_SPACE_ID.into(),
                    url: "https://hist.example/".into(),
                    title: "Hist".into(),
                    favicon: None,
                    visits: 2,
                    last_visit: 400,
                }],
            },
            Action::ImportPins {
                sites: vec![PinDraft {
                    id: "ip1".into(),
                    url: "https://pin.example/".into(),
                    title: "Pin".into(),
                    favicon: None,
                }],
            },
            Action::AddBookmarks {
                space_id: "work".into(),
                nodes: vec![BookmarkNode::Url {
                    id: "wb1".into(),
                    parent_id: BOOKMARKS_ROOT.into(),
                    title: "Work Bm".into(),
                    url: "https://wb.example/".into(),
                    added_at: 5,
                }],
            },
            Action::ReplaceBookmarks {
                bookmarks: empty_bookmarks(),
            },
            Action::SyncHistory {
                entries: vec![SyncedVisit {
                    url: "https://synced.example/".into(),
                    title: "Synced".into(),
                    favicon: None,
                    visits: 3,
                    last_visit: 600,
                }],
                removed: vec!["https://one.example/".into()],
            },
            Action::RemoveBookmark {
                space_id: PERSONAL_SPACE_ID.into(),
                id: "bm1".into(),
            },
            Action::ToggleBookmark {
                space_id: PERSONAL_SPACE_ID.into(),
                bookmark: BookmarkNode::Url {
                    id: "bm2".into(),
                    parent_id: BOOKMARKS_ROOT.into(),
                    title: "Two".into(),
                    url: "https://two.example/".into(),
                    added_at: 6,
                },
            },
            Action::SaveBookmark {
                space_id: PERSONAL_SPACE_ID.into(),
                bookmark: BookmarkNode::Url {
                    id: "s1".into(),
                    parent_id: BOOKMARKS_ROOT.into(),
                    title: "Renamed One".into(),
                    url: "https://one.example/".into(),
                    added_at: 7,
                },
            },
            Action::MoveBookmark {
                space_id: PERSONAL_SPACE_ID.into(),
                id: "bm1".into(),
                parent_id: BOOKMARKS_ROOT.into(),
                index: Some(0),
            },
            Action::RenameBookmark {
                space_id: PERSONAL_SPACE_ID.into(),
                id: "bm1".into(),
                title: "Custom".into(),
                url: Some("https://one.example/new".into()),
            },
            Action::ChangeTabPair {
                left_id: "t1".into(),
                right_id: "t2".into(),
                ratio: Some(0.6),
            },
            Action::ActivateTab {
                id: "t1".into(),
                now: 500,
            },
            Action::UpdateTab {
                id: "t1".into(),
                update: TabUpdate {
                    title: Some("New Title".into()),
                    url: Some(String::new()),
                    ..Default::default()
                },
            },
            Action::Visit {
                space_id: PERSONAL_SPACE_ID.into(),
                url: "https://one.example/".into(),
                title: "One Revisited".into(),
                favicon: None,
                now: 600,
            },
            Action::PageTitle {
                space_id: PERSONAL_SPACE_ID.into(),
                url: "https://one.example/".into(),
                title: "Real Page Title".into(),
            },
            Action::CloseTab {
                id: "t2".into(),
                now: 700,
                fallback: tab("fb", "", PERSONAL_SPACE_ID, false),
            },
            Action::RenameSpace {
                id: "work".into(),
                name: "Office".into(),
            },
            Action::SetSpaceIcon {
                id: "work".into(),
                icon: Some("🚀".into()),
            },
            Action::SetSpaceColor {
                id: "work".into(),
                color: SpaceColor::Orange,
            },
            Action::ReorderSpace {
                id: "work".into(),
                to: 0,
            },
            Action::DeleteSpace {
                id: "work".into(),
                blank_tab: tab("fb", "", PERSONAL_SPACE_ID, false),
            },
            Action::SelectSpace {
                id: "work".into(),
                blank_tab: None,
            },
            Action::RenameFolder {
                id: "f1".into(),
                name: "Renamed".into(),
            },
            Action::MoveFolder {
                id: "f2".into(),
                beside: "f1".into(),
                after: false,
            },
            Action::DeleteFolder { id: "f1".into() },
            Action::ReorderTab {
                id: "t3".into(),
                beside: "t2".into(),
                after: false,
            },
            Action::UngroupTabs {
                ids: vec!["t2".into()],
            },
            Action::MoveTabs {
                ids: vec!["t2".into()],
                space_id: "work".into(),
            },
            Action::PinTabs {
                ids: vec!["t2".into()],
                pin_ids: vec!["p2".into()],
                kind: PinKind::Essential,
                folder_id: None,
                beside: None,
                after: false,
            },
            Action::MoveTab {
                id: "t2".into(),
                space_id: "work".into(),
                folder_id: None,
            },
            Action::PinSite {
                tab_id: "t1".into(),
                pin_id: "p1".into(),
                kind: PinKind::Row,
                folder_id: Some("f1".into()),
            },
            Action::MovePin {
                id: "p1".into(),
                kind: PinKind::Essential,
                folder_id: None,
                beside: None,
                after: false,
            },
            Action::SyncSpacePins {
                space_id: PERSONAL_SPACE_ID.into(),
                pins: vec![],
                folders: vec![],
            },
            Action::SyncSpaces {
                added: vec![BrowserSpace {
                    id: "extra".into(),
                    name: "Extra".into(),
                    color: SpaceColor::Red,
                    icon: None,
                }],
                changed: vec![SpaceChange {
                    id: "work".into(),
                    name: "Work2".into(),
                    color: SpaceColor::Blue,
                    icon: Some("🎯".into()),
                }],
            },
            Action::RemovePin { id: "p1".into() },
            Action::AddPin {
                site: PinnedSite {
                    id: "p9".into(),
                    url: "https://nine.example/".into(),
                    title: "Nine".into(),
                    favicon: None,
                    space_id: PERSONAL_SPACE_ID.into(),
                    kind: PinKind::Essential,
                    folder_id: None,
                },
                index: -1,
            },
            Action::ClearHistory {
                space_id: Some(PERSONAL_SPACE_ID.into()),
            },
            Action::Favicon {
                host: "two.example".into(),
                uri: Some("file:///fav/two.png".into()),
            },
            Action::Wallpaper {
                id: WallpaperId::Dusk,
                photo: None,
            },
            Action::WallpaperColor {
                hue: 120.0,
                saturation: 0.8,
            },
            Action::WallpaperGrain { level: 80 },
            Action::SearchEngine {
                id: "custom".into(),
                custom_url: Some("https://search.example/?q=%s".into()),
            },
            Action::ArchiveDays { days: Some(1.0) },
            Action::ArchiveStale {
                now: 20 * 86_400_000,
            },
            Action::BlockContent { enabled: false },
            Action::PauseBlocking {
                host: "one.example".into(),
                paused: true,
            },
            Action::TipSeen { id: TipId::Bar },
            Action::WelcomeAgain,
            Action::LockPrivateTabs { enabled: true },
            Action::Preferences {
                update: PreferencesUpdate {
                    theme: Some(ThemeChoice::Dark),
                    ..Default::default()
                },
            },
            Action::Left { now: 12345 },
            Action::ReaderSettingsChange {
                settings: ReaderSettingsInput {
                    theme: ReaderTheme::Dark,
                    font: ReaderFont::Mono,
                    size: 22.0,
                },
            },
            Action::HiddenElements {
                host: "one.example".into(),
                selectors: vec![".banner".into()],
            },
            Action::SiteSettings {
                host: "one.example".into(),
                update: SiteSettingInput {
                    text_size: Some(130.0),
                    reader: true,
                    desktop_mode: false,
                    block_off: vec![SiteBlockGroup::Ads],
                    swipe: Some(SwipeMode::Edges),
                    font: Some(SiteFont::Inter),
                    fullscreen: false,
                    force_dark: true,
                    mini_player: true,
                    hide_unread: false,
                },
            },
            Action::Download {
                update: DownloadEvent {
                    id: "d1".into(),
                    url: "https://one.example/file.zip".into(),
                    filename: "file.zip".into(),
                    state: DownloadEventState::Finished,
                    received: 100,
                    total: 100,
                    path: Some("file:///Downloads/file.zip".into()),
                    error: None,
                    waiting: None,
                    private: false,
                    profile: Some("prof".into()),
                },
                now: 800,
            },
        ];
        for action in &changes {
            assert_action_parity(&base, action, true);
        }
    }
}
