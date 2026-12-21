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

/// Marks `Option` fields that must always serialize as `null` under `#[serde_with::skip_serializing_none]`.
fn keep_null<T>(_: &T) -> bool {
    false
}

#[serde_with::skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Space {
    pub id: String,
    pub name: String,
    /// A preset ("plum", "blue", …); kept as written so a colour a newer build adds survives.
    pub color: String,
    #[serde(skip_serializing_if = "keep_null")]
    pub icon: Option<String>,
    pub created_at: JsNumber,
    /// Another space's native profile, when this one shares its sign-ins.
    pub profile_id: Option<String>,
    pub shares_sign_ins: Option<bool>,
    #[serde(with = "double_option")]
    pub theme: Option<Option<SpaceTheme>>,
    pub follow_site: Option<bool>,
    /// Hours before unused tabs are cleaned up; `Some(None)` is never, unset is the app's setting.
    #[serde(with = "double_option")]
    pub clean_up_after_hours: Option<Option<JsNumber>>,
    pub folded: Option<bool>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A space's own colours (one to three, a gradient), how strongly they tint the window and its grain.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SpaceTheme {
    pub colors: Vec<String>,
    pub intensity: JsNumber,
    pub grain: JsNumber,
    #[serde(flatten)]
    pub extra: Extra,
}

#[serde_with::skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BrowserWindow {
    pub id: String,
    pub space_id: String,
    pub incognito: bool,
    /// Live Chromium OTR identity shared by an explicit private handoff. Never persisted.
    #[serde(skip)]
    pub private_context: Option<String>,
    /// The tab each space last showed in this window, by space id.
    pub active_tab_ids: IndexMap<String, String>,
    pub sidebar_open: bool,
    /// "sidebar" or "top".
    pub tab_layout: Option<String>,
    #[serde(skip_serializing_if = "keep_null")]
    pub frame: Option<[JsNumber; 4]>,
    pub size: Option<[JsNumber; 2]>,
    pub maximized: Option<bool>,
    pub created_at: JsNumber,
    /// "small" for Little Bay, which the session never saves.
    pub kind: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[serde_with::skip_serializing_none]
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
    #[serde(default, skip_serializing_if = "keep_null")]
    pub favicon: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub muted: bool,
    #[serde(default = "one")]
    pub zoom: JsNumber,
    #[serde(default, skip_serializing_if = "keep_null")]
    pub custom_title: Option<String>,
    #[serde(default, skip_serializing_if = "keep_null")]
    pub custom_icon: Option<String>,
    #[serde(default, skip_serializing_if = "keep_null")]
    pub pinned_url: Option<String>,
    #[serde(default, skip_serializing_if = "keep_null")]
    pub opener_id: Option<String>,
    #[serde(default)]
    pub created_at: JsNumber,
    #[serde(default)]
    pub last_active_at: JsNumber,
    /// A row in the space's Pinned section, loose or in a folder (`folder_id`).
    #[serde(default)]
    pub pinned_row: Option<bool>,
    #[serde(default)]
    pub folder_id: Option<String>,
    #[serde(default)]
    pub kept: Option<bool>,
    #[serde(default)]
    pub live_item: Option<LiveItem>,
    #[serde(default)]
    pub peek_of: Option<String>,
    #[serde(default)]
    pub unloaded: Option<bool>,
    /// "chromium" or "webkit", once the page has one.
    #[serde(default)]
    pub engine: Option<String>,
    #[serde(default)]
    pub engine_pick: Option<EnginePick>,
    #[serde(default)]
    pub new_tab_history: Option<NewTabHistory>,
    /// Position among Favorites across all Spaces of this profile.
    #[serde(default)]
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

impl Default for Tab {
    fn default() -> Self {
        Self {
            id: String::new(),
            window_id: String::new(),
            space_id: String::new(),
            url: String::new(),
            title: String::new(),
            favicon: None,
            pinned: false,
            muted: false,
            zoom: one(),
            custom_title: None,
            custom_icon: None,
            pinned_url: None,
            opener_id: None,
            created_at: JsNumber::default(),
            last_active_at: JsNumber::default(),
            pinned_row: None,
            folder_id: None,
            kept: None,
            live_item: None,
            peek_of: None,
            unloaded: None,
            engine: None,
            engine_pick: None,
            new_tab_history: None,
            favorite_order: None,
            navigation: None,
            adopt_id: None,
            wake_adopt_id: None,
            extra: Extra::new(),
        }
    }
}

/// A load the tab asks its page for. `seq` tells two loads of one address apart.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Navigation {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub seq: u64,
    #[serde(default)]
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
pub const INTERNAL_PAGES: [(&str, &str); 5] = [
    ("library", "Library"),
    ("easel", "Easel"),
    ("history", "History"),
    ("bookmarks", "Bookmarks"),
    ("downloads", "Downloads"),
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

#[serde_with::skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TabGroup {
    pub id: String,
    pub space_id: String,
    pub name: String,
    #[serde(skip_serializing_if = "keep_null")]
    pub icon: Option<String>,
    #[serde(skip_serializing_if = "keep_null")]
    pub color: Option<String>,
    pub collapsed: bool,
    pub pinned: bool,
    pub tab_ids: Vec<String>,
    pub created_at: JsNumber,
    pub auto_ungroup: Option<bool>,
    /// The pinned tab whose links, opened behind, this group collects.
    pub pinned_opener_id: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A folder of the Pinned section. Its members are its space's tabs with its id, in their list's order.
#[serde_with::skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PinnedFolder {
    pub id: String,
    pub parent_id: Option<String>,
    /// Where an empty folder sits: before this sibling.
    pub before_id: Option<String>,
    pub space_id: String,
    pub name: String,
    #[serde(skip_serializing_if = "keep_null")]
    pub icon: Option<String>,
    pub collapsed: bool,
    pub created_at: JsNumber,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A Finder file or folder pinned in a space. Access grants stay with the native shell.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LocalFilePin {
    pub id: String,
    pub space_id: String,
    pub path: String,
    pub name: String,
    /// "file" or "folder".
    pub kind: String,
    pub created_at: JsNumber,
    pub order: JsNumber,
    pub expanded: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

#[serde_with::skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SplitView {
    pub id: String,
    pub tab_ids: Vec<String>,
    /// "horizontal" or "vertical".
    pub orientation: String,
    pub sizes: Vec<JsNumber>,
    pub stack: Option<SplitStack>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SplitStack {
    pub index: JsNumber,
    pub sizes: [JsNumber; 2],
    #[serde(flatten)]
    pub extra: Extra,
}

/// What a closed tab keeps of its tab, to reopen it.
#[serde_with::skip_serializing_none]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TabSnapshot {
    pub url: String,
    pub title: String,
    #[serde(skip_serializing_if = "keep_null")]
    pub favicon: Option<String>,
    pub pinned: bool,
    pub muted: bool,
    #[serde(default = "one")]
    pub zoom: JsNumber,
    #[serde(skip_serializing_if = "keep_null")]
    pub custom_title: Option<String>,
    #[serde(skip_serializing_if = "keep_null")]
    pub custom_icon: Option<String>,
    pub space_id: String,
    #[serde(with = "double_option")]
    pub pinned_url: Option<Option<String>>,
    pub pinned_row: Option<bool>,
    pub engine: Option<String>,
    pub engine_pick: Option<EnginePick>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Default for TabSnapshot {
    fn default() -> Self {
        Self {
            url: String::new(),
            title: String::new(),
            favicon: None,
            pinned: false,
            muted: false,
            zoom: one(),
            custom_title: None,
            custom_icon: None,
            space_id: String::new(),
            pinned_url: None,
            pinned_row: None,
            engine: None,
            engine_pick: None,
            extra: Extra::new(),
        }
    }
}

/// The group a closed tab was in.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GroupRef {
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
    pub color: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A closed tab (Recently Closed), or a tab the clean-up put away (`cleaned_tabs`).
#[serde_with::skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ClosedTab {
    /// "tab".
    pub kind: String,
    pub id: String,
    pub tab: TabSnapshot,
    pub tab_id: Option<String>,
    pub window_id: String,
    pub index: JsNumber,
    #[serde(skip_serializing_if = "keep_null")]
    pub group: Option<GroupRef>,
    pub closed_at: JsNumber,
    pub pinned_tile: Option<bool>,
    pub small: Option<bool>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A closed window: its tabs stay their space's, so reopening it brings the window back on its space.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ClosedWindow {
    /// "window".
    pub kind: String,
    pub id: String,
    pub window: ClosedWindowPlacement,
    pub tabs: Vec<ClosedWindowTab>,
    pub groups: Vec<ClosedWindowGroup>,
    pub closed_at: JsNumber,
    #[serde(flatten)]
    pub extra: Extra,
}

#[serde_with::skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ClosedWindowPlacement {
    pub space_id: String,
    pub sidebar_open: bool,
    #[serde(skip_serializing_if = "keep_null")]
    pub frame: Option<[JsNumber; 4]>,
    pub size: Option<[JsNumber; 2]>,
    pub maximized: Option<bool>,
    /// The tab it showed, which it shows again when it comes back.
    pub shown_tab_id: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[serde_with::skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ClosedWindowTab {
    #[serde(flatten)]
    pub tab: TabSnapshot,
    pub active: bool,
    pub tab_id: Option<String>,
}

#[serde_with::skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ClosedWindowGroup {
    pub id: String,
    pub space_id: String,
    pub name: String,
    #[serde(skip_serializing_if = "keep_null")]
    pub icon: Option<String>,
    #[serde(skip_serializing_if = "keep_null")]
    pub color: Option<String>,
    pub collapsed: bool,
    pub pinned: bool,
    pub created_at: JsNumber,
    pub auto_ungroup: Option<bool>,
    pub pinned_opener_id: Option<String>,
    /// Its tabs, by their place in the closed window's `tabs`.
    pub tab_indexes: Vec<JsNumber>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A closed group (`closed_groups`), or a deleted one (`deleted_groups`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ClosedGroup {
    /// "group".
    pub kind: String,
    pub id: String,
    pub group: ClosedGroupRef,
    pub tabs: Vec<TabSnapshot>,
    pub window_id: String,
    pub index: JsNumber,
    pub closed_at: JsNumber,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClosedGroupRef {
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub pinned: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A download, as the engine reports it and the Downloads list keeps it.
#[serde_with::skip_serializing_none]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Download {
    /// Unique across profiles for the app's lifetime.
    pub id: String,
    pub url: String,
    pub filename: String,
    pub path: String,
    /// "downloading", "complete", "cancelled", "failed" or "interrupted".
    pub state: String,
    pub paused: Option<bool>,
    pub received: Option<JsNumber>,
    pub total: Option<JsNumber>,
    pub speed: Option<JsNumber>,
    pub mime_type: Option<String>,
    /// The space whose engine profile downloaded it.
    pub profile: Option<String>,
    /// What the server called the file; when it differs from `filename`, a person chose the name.
    pub suggested_filename: Option<String>,
    pub referrer: Option<String>,
    pub tab_url: Option<String>,
    /// The path the engine saved, after Tidy Downloads renamed the file.
    pub renamed_from: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}
