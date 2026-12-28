//! The records the saved session holds.
//!
//! Two rules keep both apps safe on one data folder:
//! - every record carries the fields this build doesn't name in `extra`, and writes them back unchanged;
//! - a field the app writes as `null` stays `null` (`Option<T>`, always written), a field it leaves out stays out
//!   (`Option<T>`, skipped when unset), and a field that can be either (`?: T | null`) keeps which it was
//!   (`Option<Option<T>>`).

use indexmap::IndexMap;
use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use serde_with::rust::double_option;

use crate::number::JsNumber;

/// Fields a record holds that this build doesn't model, in the order they were read.
pub type Extra = Map<String, Value>;

fn one() -> JsNumber {
    JsNumber(1.0)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Space {
    pub id: String,
    pub name: String,
    /// A preset ("plum", "blue", …); kept as written so a colour a newer build adds survives.
    pub color: String,
    pub icon: Option<String>,
    #[serde(default)]
    pub created_at: JsNumber,
    /// Another space's native profile, when this one shares its sign-ins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shares_sign_ins: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "double_option"
    )]
    pub theme: Option<Option<SpaceTheme>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow_site: Option<bool>,
    /// Hours before unused tabs are cleaned up; `Some(None)` is never, unset is the app's setting.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "double_option"
    )]
    pub clean_up_after_hours: Option<Option<JsNumber>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folded: Option<bool>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A space's own colours (one to three, a gradient), how strongly they tint the window and its grain.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpaceTheme {
    pub colors: Vec<String>,
    pub intensity: JsNumber,
    pub grain: JsNumber,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserWindow {
    pub id: String,
    pub space_id: String,
    #[serde(default)]
    pub incognito: bool,
    /// Live Chromium OTR identity shared by an explicit private handoff. Never persisted.
    #[serde(skip)]
    pub private_context: Option<String>,
    /// First offer from the Chromium window. Groups siblings even when Bay released that page.
    #[serde(skip)]
    pub first_offer: Option<String>,
    /// The tab each space last showed in this window, by space id.
    #[serde(default)]
    pub active_tab_ids: IndexMap<String, String>,
    #[serde(default)]
    pub sidebar_open: bool,
    /// "sidebar" or "top".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_layout: Option<String>,
    #[serde(default)]
    pub frame: Option<[JsNumber; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[JsNumber; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maximized: Option<bool>,
    #[serde(default)]
    pub created_at: JsNumber,
    /// "small" for Little Bay, which the session never saves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tab {
    pub id: String,
    /// The window its page is in; empty when none has shown it since it was made or its window closed.
    #[serde(default)]
    pub window_id: String,
    pub space_id: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub favicon: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub muted: bool,
    #[serde(default = "one")]
    pub zoom: JsNumber,
    #[serde(default)]
    pub custom_title: Option<String>,
    #[serde(default)]
    pub custom_icon: Option<String>,
    #[serde(default)]
    pub pinned_url: Option<String>,
    #[serde(default)]
    pub opener_id: Option<String>,
    #[serde(default)]
    pub created_at: JsNumber,
    #[serde(default)]
    pub last_active_at: JsNumber,
    /// A row in the space's Pinned section, loose or in a folder (`folder_id`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_row: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_item: Option<LiveItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peek_of: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unloaded: Option<bool>,
    /// "chromium" or "webkit", once the page has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_pick: Option<EnginePick>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_tab_history: Option<NewTabHistory>,
    /// Position among Favorites across all Spaces of this profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub favorite_order: Option<u64>,
    /// What the page is to load next. This and the two below live only while the app runs: they're never saved.
    #[serde(skip)]
    pub navigation: Option<Navigation>,
    /// A page the engine already made, to adopt instead of loading the address.
    #[serde(skip)]
    pub adopt_id: Option<String>,
    /// What a tab that hasn't loaded adopts when first shown: a reopened window's "restore:<tab>".
    #[serde(skip)]
    pub wake_adopt_id: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A load the tab asks its page for. `seq` tells two loads of one address apart.
#[derive(Clone, Debug, PartialEq)]
pub struct Navigation {
    pub url: String,
    pub seq: u64,
    pub user_initiated: bool,
}

impl Tab {
    /// A pinned page: an Essential (a pinned tile) or a pinned row.
    pub fn pinned_page(&self) -> bool {
        self.pinned || self.is_row()
    }

    pub fn is_row(&self) -> bool {
        self.pinned_row == Some(true)
    }

    pub fn is_unloaded(&self) -> bool {
        self.unloaded == Some(true)
    }

    /// It has a page, or will once shown: an address and a load or a page to adopt.
    pub fn is_loaded(&self) -> bool {
        !self.url.is_empty() && (self.navigation.is_some() || self.adopt_id.is_some())
    }

    /// Where the tab is going: its pending navigation's address, else its own (store/internalPages.ts).
    pub fn destination(&self) -> &str {
        self.navigation.as_ref().map_or(&self.url, |n| &n.url)
    }

    /// It has a web page in its window: a load or a page to adopt, and not one of the app's own pages
    /// (lib/tabNavigation.ts wantsPage).
    pub fn wants_page(&self) -> bool {
        (self.navigation.is_some() || self.adopt_id.is_some())
            && internal_page_of(self.destination()).is_none()
    }

    /// It would only load about:blank. A page a site or tool already made (`adopt_id`) is real, whatever its address.
    pub fn opens_blank(&self) -> bool {
        self.adopt_id.is_none()
            && self
                .navigation
                .as_ref()
                .is_some_and(|n| n.url == "about:blank")
    }

    /// The tab's name in the sidebar and the window's title: its own name, else its site (store/model.ts tabLabel).
    pub fn label(&self) -> String {
        if let Some(title) = self.custom_title.as_ref().filter(|t| !t.is_empty()) {
            return title.clone();
        }
        if self.url.is_empty() {
            return "New Tab".to_owned();
        }
        if let Some(app) = bay_core::input::app_urls::app_url_origin(&self.url) {
            return app;
        }
        let Some(parsed) = bay_core::input::url::parse_url(&self.url) else {
            return self.title_or_url();
        };
        if parsed.scheme == "file" {
            if !self.title.is_empty() {
                return self.title.clone();
            }
            let name = parsed.path.rsplit('/').next().unwrap_or_default();
            return percent_decode(name);
        }
        let host = bay_core::input::idn::display_host(&parsed.host);
        let host = host.strip_prefix("www.").unwrap_or(&host);
        if host.is_empty() {
            self.title_or_url()
        } else {
            host.to_owned()
        }
    }

    fn title_or_url(&self) -> String {
        if self.title.is_empty() {
            self.url.clone()
        } else {
            self.title.clone()
        }
    }
}

/// The app's own pages (store/internalPages.ts): drawn by the app, never in a web page.
pub const INTERNAL_PAGES: &[(&str, &str)] = &[
    ("library", "Library"),
    ("easel", "Easel"),
    ("history", "History"),
    ("bookmarks", "Bookmarks"),
    ("downloads", "Downloads"),
    // Every shared control in every state, while building the app.
    #[cfg(debug_assertions)]
    ("design", "Design"),
];

/// The app page `url` opens (`bay://history?q=…` is "history"), if it is one.
pub fn internal_page_of(url: &str) -> Option<&'static str> {
    let head = url.as_bytes().get(..6)?;
    if !head.eq_ignore_ascii_case(b"bay://") {
        return None;
    }
    let page = url[6..].split(['/', '?', '#']).next().unwrap_or_default();
    INTERNAL_PAGES
        .iter()
        .find(|(id, _)| id.eq_ignore_ascii_case(page))
        .map(|(id, _)| *id)
}

/// The search an app page's address carries (`bay://history?q=cats` is "cats"; internalPages.ts internalQuery).
pub fn internal_query(url: &str) -> String {
    let Some(at) = url
        .match_indices("q=")
        .find(|(i, _)| *i > 0 && matches!(url.as_bytes()[i - 1], b'?' | b'&'))
        .map(|(i, _)| i + 2)
    else {
        return String::new();
    };
    let value = url[at..].split(['&', '#']).next().unwrap_or_default();
    percent_decode(value)
}

/// `%XX` escapes decoded (as decodeURIComponent, keeping what isn't valid UTF-8 as it was).
fn percent_decode(text: &str) -> String {
    percent_decode_str(text)
        .decode_utf8()
        .map_or_else(|_| text.to_owned(), |text| text.into_owned())
}

impl BrowserWindow {
    /// Little Bay: one page, no sidebar.
    pub fn is_small(&self) -> bool {
        self.kind.as_deref() == Some("small")
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveItem {
    pub folder_id: String,
    pub item_id: String,
    #[serde(flatten)]
    pub extra: Extra,
}

/// The engine the person picked for a tab, for the site it was on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EnginePick {
    pub engine: String,
    pub site: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NewTabHistory {
    pub url: String,
    pub title: String,
    pub favicon: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TabGroup {
    pub id: String,
    pub space_id: String,
    pub name: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub tab_ids: Vec<String>,
    #[serde(default)]
    pub created_at: JsNumber,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_ungroup: Option<bool>,
    /// The pinned tab whose links, opened behind, this group collects.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_opener_id: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A folder of the Pinned section. Its members are its space's tabs with its id, in their list's order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PinnedFolder {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    /// Where an empty folder sits: before this sibling.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_id: Option<String>,
    pub space_id: String,
    pub name: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub created_at: JsNumber,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A Finder file or folder pinned in a space. Access grants stay with the native shell.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalFilePin {
    pub id: String,
    pub space_id: String,
    pub path: String,
    pub name: String,
    /// "file" or "folder".
    pub kind: String,
    #[serde(default)]
    pub created_at: JsNumber,
    #[serde(default)]
    pub order: JsNumber,
    #[serde(default)]
    pub expanded: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Up to four tabs side by side or one above another, in slots. A slot has one pane, or a stack of them across it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "SavedSplit", into = "SavedSplit")]
pub struct SplitView {
    pub id: String,
    pub tab_ids: Vec<String>,
    /// "horizontal" or "vertical".
    pub orientation: String,
    /// Each slot's share.
    pub sizes: Vec<JsNumber>,
    pub stacks: Vec<SplitStack>,
    pub extra: Extra,
}

impl SplitView {
    /// The stack whose first pane is the split's `index`th.
    pub fn stack_at(&self, index: usize) -> Option<&SplitStack> {
        self.stacks.iter().find(|s| s.index.0 == index as f64)
    }

    pub(crate) fn stack_at_mut(&mut self, index: usize) -> Option<&mut SplitStack> {
        self.stacks.iter_mut().find(|s| s.index.0 == index as f64)
    }
}

/// The panes that share a slot: where the first is in the split's tabs, and each one's share.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SplitStack {
    pub index: JsNumber,
    pub sizes: Vec<JsNumber>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A split as sessions hold it. Versions before four panes know one stacked pair, as `stack`, and can't read a session
/// with anything else there, so other stacks are in `stacks`.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedSplit {
    id: String,
    tab_ids: Vec<String>,
    orientation: String,
    #[serde(default)]
    sizes: Vec<JsNumber>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stack: Option<SplitStack>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    stacks: Vec<SplitStack>,
    #[serde(flatten)]
    extra: Extra,
}

impl From<SavedSplit> for SplitView {
    fn from(saved: SavedSplit) -> Self {
        Self {
            id: saved.id,
            tab_ids: saved.tab_ids,
            orientation: saved.orientation,
            sizes: saved.sizes,
            stacks: saved.stack.into_iter().chain(saved.stacks).collect(),
            extra: saved.extra,
        }
    }
}

impl From<SplitView> for SavedSplit {
    fn from(split: SplitView) -> Self {
        let mut stacks = split.stacks;
        let pair = matches!(stacks.as_slice(), [only] if only.sizes.len() == 2);
        Self {
            id: split.id,
            tab_ids: split.tab_ids,
            orientation: split.orientation,
            sizes: split.sizes,
            stack: if pair { stacks.pop() } else { None },
            stacks,
            extra: split.extra,
        }
    }
}

/// What a closed tab keeps of its tab, to reopen it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TabSnapshot {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub favicon: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub muted: bool,
    #[serde(default = "one")]
    pub zoom: JsNumber,
    #[serde(default)]
    pub custom_title: Option<String>,
    #[serde(default)]
    pub custom_icon: Option<String>,
    pub space_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "double_option"
    )]
    pub pinned_url: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_row: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_pick: Option<EnginePick>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// The group a closed tab was in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GroupRef {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Each member carries its batch identity so a single restore or a history deletion
/// cannot leave a second copy in a separate recovery journal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupBatch {
    pub version: u32,
    pub id: String,
    pub source: CleanupSource,
    #[serde(default)]
    pub notify: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CleanupSource {
    Automatic,
    Clear,
    Inactive,
    Duplicates,
    #[serde(other)]
    Unknown,
}

impl CleanupSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Automatic => "Automatic archive",
            Self::Clear => "Clear",
            Self::Inactive => "Archive inactive tabs",
            Self::Duplicates => "Review duplicates",
            Self::Unknown => "Archived",
        }
    }
}

/// A closed tab (Recently Closed), or a tab the clean-up put away (`cleaned_tabs`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClosedTab {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch: Option<CleanupBatch>,
    /// "tab".
    pub kind: String,
    pub id: String,
    pub tab: TabSnapshot,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<String>,
    #[serde(default)]
    pub window_id: String,
    #[serde(default)]
    pub index: JsNumber,
    #[serde(default)]
    pub group: Option<GroupRef>,
    #[serde(default)]
    pub closed_at: JsNumber,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_tile: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub small: Option<bool>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A closed window: its tabs stay their space's, so reopening it brings the window back on its space.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClosedWindow {
    /// "window".
    pub kind: String,
    pub id: String,
    pub window: ClosedWindowPlacement,
    #[serde(default)]
    pub tabs: Vec<ClosedWindowTab>,
    #[serde(default)]
    pub groups: Vec<ClosedWindowGroup>,
    #[serde(default)]
    pub closed_at: JsNumber,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClosedWindowPlacement {
    pub space_id: String,
    #[serde(default)]
    pub sidebar_open: bool,
    #[serde(default)]
    pub frame: Option<[JsNumber; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[JsNumber; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maximized: Option<bool>,
    /// The tab it showed, which it shows again when it comes back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown_tab_id: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClosedWindowTab {
    #[serde(flatten)]
    pub tab: TabSnapshot,
    #[serde(default)]
    pub active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClosedWindowGroup {
    pub id: String,
    pub space_id: String,
    pub name: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub created_at: JsNumber,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_ungroup: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_opener_id: Option<String>,
    /// Its tabs, by their place in the closed window's `tabs`.
    #[serde(default)]
    pub tab_indexes: Vec<JsNumber>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A closed group (`closed_groups`), or a deleted one (`deleted_groups`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClosedGroup {
    /// "group".
    pub kind: String,
    pub id: String,
    pub group: ClosedGroupRef,
    #[serde(default)]
    pub tabs: Vec<TabSnapshot>,
    #[serde(default)]
    pub window_id: String,
    #[serde(default)]
    pub index: JsNumber,
    #[serde(default)]
    pub closed_at: JsNumber,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClosedGroupRef {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A download, as the engine reports it and the Downloads list keeps it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Download {
    /// Unique across profiles for the app's lifetime.
    pub id: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub path: String,
    /// "downloading", "complete", "cancelled", "failed" or "interrupted".
    #[serde(default)]
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub received: Option<JsNumber>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<JsNumber>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<JsNumber>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    /// The space whose engine profile downloaded it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// What the server called the file; when it differs from `filename`, a person chose the name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_filename: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub referrer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_url: Option<String>,
    /// The path the engine saved, after Tidy Downloads renamed the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renamed_from: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Download {
    /// The engine profile whose record it is; `None` for one the engine keeps no record of (WebKit's).
    pub fn engine_profile(&self) -> Option<&str> {
        self.extra
            .get("engineProfile")
            .and_then(serde_json::Value::as_str)
    }
}
