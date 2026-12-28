//! The browser's state, with the same fields under the same JSON names as earlier versions, so the document they saved
//! (`browser.json`, version 2) reads and writes unchanged.

use std::collections::{BTreeMap, HashMap};

use indexmap::IndexMap;
use serde::{Deserialize, Deserializer, Serialize};

fn is_false(value: &bool) -> bool {
    !*value
}

/// Reads a field that may be absent (`None`), null (`Some(None)`) or set (`Some(Some(_))`).
pub(crate) fn double_option<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "lowercase")]
pub enum SpaceColor {
    Gray,
    Blue,
    Green,
    Orange,
    Red,
    Violet,
}

/// Bay's space colours, in the editor's order.
pub const SPACE_COLORS: [SpaceColor; 6] = [
    SpaceColor::Blue,
    SpaceColor::Green,
    SpaceColor::Orange,
    SpaceColor::Red,
    SpaceColor::Violet,
    SpaceColor::Gray,
];

/// One named slice of the browser, as the desktop's spaces: its own tabs, pins, history, bookmarks and site data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
pub struct BrowserSpace {
    pub id: String,
    pub name: String,
    pub color: SpaceColor,
    /// An emoji. Every space wears one once the state is read; one saved without gets a free one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

/// A named group of tabs and pinned rows inside a space.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct BrowserFolder {
    pub id: String,
    pub space_id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct BrowserTab {
    pub id: String,
    pub url: String,
    pub title: String,
    pub favicon: Option<String>,
    pub created_at: i64,
    pub last_visit: i64,
    pub snapshot: Option<String>,
    /// Private tabs are never saved, archived or added to history.
    #[serde(default, skip_serializing_if = "is_false")]
    pub private: bool,
    pub space_id: String,
    /// A folder inside the space; none at the space's top level.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    /// The space whose history this is: each space keeps its own.
    pub space_id: String,
    pub url: String,
    pub title: String,
    pub favicon: Option<String>,
    pub visits: i64,
    pub last_visit: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "lowercase")]
pub enum PinKind {
    /// A tile above the space's tabs and on the start page.
    Essential,
    /// A row in the space's Pinned section, loose or in a folder.
    Row,
}

/// A pinned page in a space, as the desktop keeps them. It syncs as the desktop's pin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct PinnedSite {
    pub id: String,
    pub url: String,
    pub title: String,
    pub favicon: Option<String>,
    pub space_id: String,
    pub kind: PinKind,
    /// A pinned row's folder; Essentials have none.
    pub folder_id: Option<String>,
}

/// A bookmark or a folder of them. A space's tree hangs off its root folder, `BOOKMARKS_ROOT`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
#[serde(
    tag = "kind",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub enum BookmarkNode {
    Url {
        id: String,
        parent_id: String,
        title: String,
        url: String,
        added_at: i64,
    },
    Folder {
        id: String,
        parent_id: Option<String>,
        title: String,
        children: Vec<String>,
        added_at: i64,
    },
}

impl BookmarkNode {
    pub fn id(&self) -> &str {
        match self {
            Self::Url { id, .. } | Self::Folder { id, .. } => id,
        }
    }

    pub fn parent_id(&self) -> Option<&str> {
        match self {
            Self::Url { parent_id, .. } => Some(parent_id),
            Self::Folder { parent_id, .. } => parent_id.as_deref(),
        }
    }
}

/// Where a page is saved: its space, the bookmark, the folder it's in, and its title.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BookmarkLocation {
    pub space_id: String,
    pub id: String,
    pub parent_id: String,
    pub title: String,
}

/// Where a dragged bookmark goes, as `Action::MoveBookmark` takes it: the folder, and the place among its children once
/// the bookmark has left them (none for the end).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BookmarkDrop {
    pub parent_id: String,
    pub index: Option<i64>,
}

/// Every bookmark and folder of a tree, by id.
pub type Bookmarks = HashMap<String, BookmarkNode>;

/// A closed tab, kept for the archive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct ArchivedTab {
    #[serde(flatten)]
    pub tab: BrowserTab,
    pub closed_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "lowercase")]
pub enum DownloadState {
    Downloading,
    Finished,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct DownloadItem {
    /// The engine's id: a UUID on iOS, the system download id on Android.
    pub id: String,
    pub url: String,
    pub filename: String,
    pub state: DownloadState,
    pub received: i64,
    /// 0 when the size isn't known.
    pub total: i64,
    /// The saved file, once finished.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Why it isn't moving yet ("Starting…", "Waiting for Wi-Fi"); absent while bytes arrive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<String>,
    pub started_at: i64,
    /// Absent on legacy records and requests that cannot safely be repeated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// From a private tab: kept in memory only.
    #[serde(default, skip_serializing_if = "is_false")]
    pub private: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "lowercase")]
pub enum ReaderTheme {
    Light,
    Paper,
    Sepia,
    Mint,
    Gray,
    Dark,
    Black,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "lowercase")]
pub enum ReaderFont {
    Serif,
    Sans,
    Mono,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
pub struct ReaderSettings {
    pub theme: ReaderTheme,
    pub font: ReaderFont,
    /// Body text size in CSS pixels, 14–28.
    pub size: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "lowercase")]
pub enum SwipeMode {
    Anywhere,
    Edges,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "lowercase")]
pub enum AppLinks {
    App,
    Browser,
}

/// A first-run tip: the bar's gestures, and what blocking did on the first page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "lowercase")]
pub enum TipId {
    Bar,
    Blocking,
}

/// The first-run tips, in the order they may show.
pub const TIP_IDS: [TipId; 2] = [TipId::Blocking, TipId::Bar];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "lowercase")]
pub enum WallpaperId {
    Bay,
    Dusk,
    Forest,
    Plain,
    /// The colour picked on the wheel (`WallpaperColor`).
    Color,
    Photo,
}

/// A point on the wallpaper's colour wheel: the hue's angle in degrees and how far out it is, 0 (white) to 1.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, uniffi::Record)]
pub struct WallpaperColor {
    pub hue: f64,
    pub saturation: f64,
}

impl Default for WallpaperColor {
    fn default() -> Self {
        Self {
            hue: 265.0,
            saturation: 0.6,
        }
    }
}

/// The wallpaper's grain in percent; the default draws each wallpaper's own.
pub const WALLPAPER_GRAIN: i64 = 50;

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

fn default_grain() -> i64 {
    WALLPAPER_GRAIN
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde passes a reference.
fn is_default_grain(grain: &i64) -> bool {
    *grain == WALLPAPER_GRAIN
}

/// A kind of blocking a site can turn off on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "lowercase")]
pub enum SiteBlockGroup {
    Ads,
    Trackers,
    Cookies,
}

/// The kinds of blocking a site turns off, in Site Settings' order.
pub const SITE_BLOCK_GROUPS: [SiteBlockGroup; 3] = [
    SiteBlockGroup::Ads,
    SiteBlockGroup::Trackers,
    SiteBlockGroup::Cookies,
];

/// What one site keeps instead of the global settings. A host without an entry keeps every global choice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct SiteSetting {
    /// Page zoom in percent (80–200), or none for the global zoom.
    pub text_size: Option<i64>,
    /// Reader opens by itself as each article here finishes loading.
    pub reader: bool,
    /// The site answers with its desktop page.
    pub desktop_mode: bool,
    /// What isn't blocked on this site. Empty blocks all three.
    pub block_off: Vec<SiteBlockGroup>,
    /// Swipe to navigate on this site, or none for Bay's own choice.
    pub swipe: Option<SwipeMode>,
    /// The font pages here show in, or none for the one set for all websites.
    #[serde(default)]
    pub font: Option<SiteFont>,
    /// The bar and the status bar stay hidden here.
    #[serde(default)]
    pub fullscreen: bool,
    /// Pages here show dark even when they have no dark look of their own.
    #[serde(default)]
    pub force_dark: bool,
    /// Media from here keeps playing in the mini player after its tab is left. On unless turned off.
    #[serde(default = "on")]
    pub mini_player: bool,
    /// Hide unread counts on every pin for this host, including the spoken label.
    #[serde(default, skip_serializing_if = "is_false")]
    pub hide_unread: bool,
}

impl SiteSetting {
    pub const EMPTY: Self = Self {
        text_size: None,
        reader: false,
        desktop_mode: false,
        block_off: Vec::new(),
        swipe: None,
        font: None,
        fullscreen: false,
        force_dark: false,
        mini_player: true,
        hide_unread: false,
    };

    pub fn is_default(&self) -> bool {
        self == &Self::EMPTY
    }
}

fn on() -> bool {
    true
}

/// A font Bay can show pages in. Bay bundles the same files in both apps, so a site set to one looks the same on each.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "lowercase")]
pub enum SiteFont {
    /// The site's own fonts, nothing changed.
    #[default]
    Original,
    /// The phone's own font: San Francisco on iPhone, Roboto on Android.
    System,
    Literata,
    Inter,
    Nunito,
    Charis,
    Lora,
}

/// What to hide on YouTube, with Brave's lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, uniffi::Record)]
pub struct YouTubeCleanup {
    pub shorts: bool,
    pub suggestions: bool,
    pub distractions: bool,
}

/// What the start page shows under its greeting. A part that is on and empty takes no space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
pub struct StartPageParts {
    /// The space's Essentials, with a tile that adds one.
    pub essentials: bool,
    /// Pages visited last.
    pub recent: bool,
    pub bookmarks: bool,
    /// Pages open on the computer, while Sync is on.
    pub devices: bool,
}

impl Default for StartPageParts {
    fn default() -> Self {
        Self {
            essentials: true,
            recent: true,
            bookmarks: false,
            devices: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct BrowserPreferences {
    pub search_engine_id: String,
    pub archive_after_days: Option<f64>,
    /// Block ads and trackers with the filter lists.
    pub block_content: bool,
    /// Sites (hosts) where blocking is paused.
    pub blocking_paused_hosts: Vec<String>,
    /// Ask for Face ID, Touch ID or the device passcode before showing private tabs again.
    pub lock_private_tabs: bool,
    pub reader: ReaderSettings,
    /// Element selectors hidden on each host.
    pub hidden_elements: HashMap<String, Vec<String>>,
    /// Overrides kept per site (host without www.).
    pub site_settings: HashMap<String, SiteSetting>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub translation_rules: HashMap<String, crate::translation::TranslationRules>,
    pub wallpaper: WallpaperId,
    /// The user's photo, copied into the app's documents (a file:// URI).
    pub wallpaper_photo: Option<String>,
    /// The last colour picked on the wheel, kept while another wallpaper shows.
    #[serde(default, skip_serializing_if = "is_default")]
    pub wallpaper_color: WallpaperColor,
    /// How strong the wallpaper's grain is in percent (0–100).
    #[serde(default = "default_grain", skip_serializing_if = "is_default_grain")]
    pub wallpaper_grain: i64,
    pub theme: ThemeChoice,
    /// Page zoom in percent (80–200).
    pub text_size: i64,
    pub search_suggestions: bool,
    pub skip_amp: bool,
    pub pull_to_refresh: bool,
    /// Show the start page when Bay comes back after this many hours away; none stays on the last tab.
    pub start_page_after_hours: Option<i64>,
    pub youtube: YouTubeCleanup,
    /// The welcome has been seen (or skipped).
    pub welcomed: bool,
    /// Bay opens ready to type.
    pub open_search_on_launch: bool,
    /// The custom search engine's address, used while `search_engine_id` is "custom".
    pub custom_search_url: Option<String>,
    pub tips_seen: Vec<TipId>,
    pub swipe_to_navigate: SwipeMode,
    pub app_links: AppLinks,
    /// The font every website shows in, unless the site has its own.
    #[serde(default)]
    pub site_font: SiteFont,
    #[serde(default, skip_serializing_if = "is_default")]
    pub start_page: StartPageParts,
}

impl Default for BrowserPreferences {
    fn default() -> Self {
        Self {
            search_engine_id: "google".into(),
            archive_after_days: Some(7.0),
            block_content: true,
            blocking_paused_hosts: Vec::new(),
            lock_private_tabs: false,
            reader: ReaderSettings {
                theme: ReaderTheme::Paper,
                font: ReaderFont::Serif,
                size: 19,
            },
            hidden_elements: HashMap::new(),
            site_settings: HashMap::new(),
            translation_rules: HashMap::new(),
            wallpaper: WallpaperId::Bay,
            wallpaper_photo: None,
            wallpaper_color: WallpaperColor::default(),
            wallpaper_grain: WALLPAPER_GRAIN,
            theme: ThemeChoice::System,
            text_size: 100,
            search_suggestions: true,
            skip_amp: true,
            pull_to_refresh: true,
            start_page_after_hours: None,
            youtube: YouTubeCleanup::default(),
            welcomed: false,
            open_search_on_launch: false,
            custom_search_url: None,
            tips_seen: Vec::new(),
            swipe_to_navigate: SwipeMode::Anywhere,
            app_links: AppLinks::App,
            site_font: SiteFont::Original,
            start_page: StartPageParts::default(),
        }
    }
}

/// An ordered stack of regular cards. IDs are local to the store and never enter the sync chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct TabGroup {
    pub id: String,
    pub space_id: String,
    pub title: String,
    pub color: SpaceColor,
    pub collapsed: bool,
    pub tab_ids: Vec<String>,
}

/// Left and right are physical sides, independent of the interface language.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct TabPair {
    pub space_id: String,
    pub left_id: String,
    pub right_id: String,
    pub focused_right: bool,
    pub ratio: f64,
}

/// The whole browsing state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserData {
    pub tabs: Vec<BrowserTab>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tab_groups: Vec<TabGroup>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tab_pairs: Vec<TabPair>,
    /// A pin keeps its saved URL while its local page navigates elsewhere.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pin_tabs: BTreeMap<String, String>,
    /// Desktop-only look and nesting retained by mobile for a return trip.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub portable_details: BTreeMap<String, super::portable::SpaceDetails>,
    pub spaces: Vec<BrowserSpace>,
    pub active_space_id: String,
    /// The tab last active in each space; a space reopens where it was left.
    pub active_tab_ids: BTreeMap<String, String>,
    pub folders: Vec<BrowserFolder>,
    pub active_tab_id: String,
    pub history: Vec<HistoryEntry>,
    pub pinned_sites: Vec<PinnedSite>,
    /// Each space's own bookmark tree, by space id.
    pub bookmarks: BTreeMap<String, Bookmarks>,
    pub archive: Vec<ArchivedTab>,
    /// Newest first.
    pub downloads: Vec<DownloadItem>,
    pub preferences: BrowserPreferences,
    /// Link destination choices on this device, keyed by canonical domain.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub link_routes: BTreeMap<String, String>,
    /// Each site's icon (host without www.), oldest first: a file:// URI.
    pub favicons: IndexMap<String, String>,
    /// When Bay last went to the background.
    pub left_at: Option<i64>,
    /// The private tabs, apart from every space. They end with the process, so they are never written.
    #[serde(skip)]
    pub private: super::private::PrivateSide,
}

/// The tab fields an engine update can change. An absent field stays; `Some(None)` clears a nullable one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct TabUpdate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(
        default,
        deserialize_with = "double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub favicon: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_visit: Option<i64>,
    #[serde(
        default,
        deserialize_with = "double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub snapshot: Option<Option<String>>,
}

impl BrowserData {
    /// The spaces, the one showing first: a bookmark saved in more than one shows where it is in the space showing.
    pub(crate) fn spaces_showing_first(&self) -> impl Iterator<Item = &str> {
        let active = self.active_space_id.as_str();
        std::iter::once(active).chain(
            self.spaces
                .iter()
                .map(|space| space.id.as_str())
                .filter(move |id| *id != active),
        )
    }
}
