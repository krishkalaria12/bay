//! Settings without the screen: its pages, the index's cards, each page's sections of rows and the search that finds a
//! row, or one of its choices, by what it says. Rows hold no callbacks: they hold a [`SettingsAction`] the app performs,
//! so the whole tree is plain data both apps draw.

mod clear;
mod content;
mod rows;
mod search;
mod sync;
pub mod transfer;

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

pub use content::CUSTOM_ENGINE_ID;
pub use search::{SettingsFound, SettingsResultGroup};

use crate::i18n::{catalog, format_message};
use crate::js::is_custom_search_url;
use crate::store::model::PreferencesUpdate;
use crate::store::{BrowserPreferences, ClearChoice, ClearKind, ClearRange};
use crate::sync::service::{SyncType, SyncView};

/// The pages Settings can show. The first nine are on the index; the rest open from a row on another page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "camelCase")]
pub enum SettingsPage {
    Sync,
    General,
    Appearance,
    Tabs,
    Search,
    Websites,
    Privacy,
    Passwords,
    About,
    SyncJoin,
    SyncPhrase,
    Wallpaper,
    AppIcon,
    SiteShortcuts,
    WhatsSent,
    ClearData,
    Credits,
}

pub const SETTINGS_PAGES: [SettingsPage; 17] = [
    SettingsPage::Sync,
    SettingsPage::General,
    SettingsPage::Appearance,
    SettingsPage::Tabs,
    SettingsPage::Search,
    SettingsPage::Websites,
    SettingsPage::Privacy,
    SettingsPage::Passwords,
    SettingsPage::About,
    SettingsPage::SyncJoin,
    SettingsPage::SyncPhrase,
    SettingsPage::Wallpaper,
    SettingsPage::AppIcon,
    SettingsPage::SiteShortcuts,
    SettingsPage::WhatsSent,
    SettingsPage::ClearData,
    SettingsPage::Credits,
];

/// The index's cards: your devices, how Bay looks and works, the web and what Bay keeps of it, then Bay itself.
pub const INDEX: [&[SettingsPage]; 4] = [
    &[SettingsPage::Sync],
    &[
        SettingsPage::General,
        SettingsPage::Appearance,
        SettingsPage::Tabs,
        SettingsPage::Search,
    ],
    &[
        SettingsPage::Websites,
        SettingsPage::Privacy,
        SettingsPage::Passwords,
    ],
    &[SettingsPage::About],
];

impl SettingsPage {
    /// The page's name, as ids and test ids spell it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Sync => "sync",
            Self::General => "general",
            Self::Appearance => "appearance",
            Self::Tabs => "tabs",
            Self::Search => "search",
            Self::Websites => "websites",
            Self::Privacy => "privacy",
            Self::Passwords => "passwords",
            Self::About => "about",
            Self::SyncJoin => "syncJoin",
            Self::SyncPhrase => "syncPhrase",
            Self::Wallpaper => "wallpaper",
            Self::AppIcon => "appIcon",
            Self::SiteShortcuts => "siteShortcuts",
            Self::WhatsSent => "whatsSent",
            Self::ClearData => "clearData",
            Self::Credits => "credits",
        }
    }

    /// Where ‹ goes from the page: the page that opened it, or the index.
    pub fn parent(self) -> Option<Self> {
        match self {
            Self::SyncJoin | Self::SyncPhrase => Some(Self::Sync),
            Self::Wallpaper | Self::AppIcon => Some(Self::Appearance),
            Self::SiteShortcuts => Some(Self::Search),
            Self::WhatsSent | Self::ClearData => Some(Self::Privacy),
            Self::Credits => Some(Self::About),
            _ => None,
        }
    }

    /// Pages that draw their own body: a field, the wallpapers, the app icons, the site shortcuts.
    pub fn is_drawn(self) -> bool {
        matches!(
            self,
            Self::SyncJoin
                | Self::SyncPhrase
                | Self::Wallpaper
                | Self::AppIcon
                | Self::SiteShortcuts
        )
    }

    /// The pages to open for the page: its parents first, so ‹ goes where it would have.
    pub fn path(self) -> Vec<Self> {
        let mut path: Vec<Self> = std::iter::successors(Some(self), |page| page.parent()).collect();
        path.reverse();
        path
    }
}

/// What a row asks the app to do when tapped.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum SettingsAction {
    /// Change these preferences in the store.
    Change {
        update: PreferencesUpdate,
    },
    ChooseEngine {
        id: String,
    },
    /// Searches with the address typed in the engines' sheet. [`custom_engine_action`] makes it.
    UseCustomEngine {
        url: String,
    },
    SetArchiveAfterDays {
        days: Option<f64>,
    },
    SetTelemetry {
        on: bool,
    },
    /// The daily count, a choice apart from sharing.
    SetDailyCount {
        on: bool,
    },
    SetBlockContent {
        on: bool,
    },
    ResumeBlocking {
        host: String,
    },
    SetLockPrivateTabs {
        on: bool,
    },
    /// None follows the phone's language again.
    SetLanguage {
        locale: Option<String>,
    },
    MakeDefault,
    /// Opens the import from another browser.
    Import,
    /// Asks for a preferences file and reads it.
    ImportPreferences,
    /// Writes the preferences to a file and shares it.
    ExportPreferences,
    ExportTabs,
    ForgetLogin {
        login: LoginSummary,
    },
    CopyUsername {
        login: LoginSummary,
    },
    CopyPassword {
        login: LoginSummary,
    },
    /// Keeps the range in the context ([`crate::store::clear_choice`]).
    SetClearRange {
        range: ClearRange,
    },
    SetClearKind {
        kind: ClearKind,
        on: bool,
    },
    /// Clears what the page says. Its row asked first when what goes is missed.
    Clear {
        choice: ClearChoice,
    },
    /// Shares the kept error reports and what helps read them.
    ShareReport,
    ShowWelcome,
    OpenLink {
        url: String,
    },
    SyncNow,
    SetSyncType {
        kind: SyncType,
        on: bool,
    },
    LeaveSync,
    /// Opens another device's tab here.
    OpenSyncedTab {
        url: String,
    },
}

/// What a row does when tapped. What it shows at the right follows from it: a chevron, up and down arrows, a switch or
/// nothing.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum RowKind {
    /// Opens its page (a chevron).
    Page { page: SettingsPage },
    /// Opens a sheet to pick one of its options (up and down arrows). The row's value names the chosen one.
    Choices {
        options: Vec<SettingsOption>,
        /// An option of the user's own, typed in the sheet below the others.
        custom: Option<CustomChoice>,
        preview: ChoicePreview,
        /// What the choice means, in small print under the options.
        note: Option<String>,
    },
    /// A switch, and what turning it on or off does.
    Toggle {
        on: bool,
        when_on: SettingsAction,
        when_off: SettingsAction,
    },
    /// Opens a sheet of things to do with the row: a saved sign-in, the ways to report a problem.
    Sheet { actions: Vec<SheetAction> },
    /// Does something now: no mark.
    Action { action: SettingsAction },
    /// Says something; no tap.
    Info,
}

/// One of a choice row's options.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SettingsOption {
    pub id: String,
    pub test_id: String,
    pub label: String,
    pub detail: Option<String>,
    pub selected: bool,
    pub action: SettingsAction,
}

/// The option the user types: its field, and the button that uses it. [`custom_engine_action`] says whether what is typed
/// can be used.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CustomChoice {
    /// The field's test id; the button's is `<test_id>-use`.
    pub test_id: String,
    pub label: String,
    pub detail: String,
    /// What was typed before.
    pub text: String,
    /// What the text has to hold.
    pub note: String,
    /// The button's words.
    pub action: String,
    pub selected: bool,
}

/// What a choice row draws to show what its options do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ChoicePreview {
    None,
    /// The options are three small drawings of Bay, in the page itself instead of a sheet.
    Theme,
    /// A page's text at the chosen size, above the options.
    Zoom,
    /// Each option in its own font.
    Font,
}

/// One thing to do in a row's sheet.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SheetAction {
    pub id: String,
    pub test_id: String,
    pub icon: String,
    pub label: String,
    pub detail: Option<String>,
    pub action: SettingsAction,
    pub danger: bool,
    /// Asked before the action runs.
    pub confirm: Option<SettingsConfirm>,
}

/// How a row's own work goes, shown in the row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "lowercase")]
pub enum RowStatus {
    /// A spinner; the row can't be tapped.
    Busy,
    /// A tick, for a moment. The app takes the report away.
    Done,
    /// The row says so and a tap tries again.
    Failed,
}

/// What the app knows of a row's work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
pub struct RowReport {
    /// The row's id.
    pub row: String,
    pub status: RowStatus,
    /// What happened, under the label. None keeps the row's own line.
    pub detail: Option<String>,
}

impl RowReport {
    fn show(&self, row: &mut SettingsRow, words: &Words) {
        row.status = Some(self.status);
        let clearing = matches!(
            row.kind,
            RowKind::Action {
                action: SettingsAction::Clear { .. }
            }
        );
        let mut detail = self.detail.clone();
        match self.status {
            RowStatus::Busy => {
                row.disabled = true;
                if clearing {
                    row.label = words.t("settings.clearingData");
                }
            }
            RowStatus::Done => {
                detail = detail.or_else(|| clearing.then(|| words.t("clear.done")));
            }
            RowStatus::Failed => {
                row.value = Some(words.t("pageError.tryAgain"));
                detail = detail.or_else(|| clearing.then(|| words.t("settings.clearDataFailed")));
            }
        }
        row.detail = detail.or_else(|| row.detail.take());
    }
}

/// What a row asks before its action runs, for one that can't be taken back. The app shows it as a sheet of its own, so
/// a second tap where the row was does nothing.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SettingsConfirm {
    /// The start of the sheet's test ids: `<id>-confirm` goes ahead, `<id>-cancel` keeps things as they are.
    pub id: String,
    pub title: String,
    /// What is lost and what stays.
    pub detail: String,
    /// The button that goes ahead, naming what it does.
    pub action: String,
    pub cancel: String,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SettingsRow {
    /// Unique on its page: the search's target, and what the page scrolls to.
    pub id: String,
    pub test_id: String,
    pub label: String,
    /// A second line under the label.
    pub detail: Option<String>,
    /// The current setting, at the right.
    pub value: Option<String>,
    /// The glyph in its grey square before the label; "mark" is Bay's own icon.
    pub icon: String,
    pub kind: RowKind,
    pub status: Option<RowStatus>,
    /// The label in red: an action that ends something.
    pub danger: bool,
    pub disabled: bool,
    /// Asked before the row's action runs.
    pub confirm: Option<SettingsConfirm>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SettingsSection {
    pub id: String,
    pub title: Option<String>,
    pub rows: Vec<SettingsRow>,
    /// What the rows above mean, in small print under the group.
    pub footer: Option<String>,
    /// The footer's test id, where a test reads it.
    pub footer_test_id: Option<String>,
}

/// A page's tile: a glyph on a colour, or Bay's own icon (`mark`, no tint).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SettingsTile {
    pub icon: String,
    pub tint: Option<String>,
}

/// A saved sign-in, as the Passwords page lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
pub struct LoginSummary {
    pub origin: String,
    pub username: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "lowercase")]
pub enum SettingsPlatform {
    Ios,
    Android,
}

/// Whether Bay is the default browser, as far as the phone says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "lowercase")]
pub enum DefaultBrowser {
    Default,
    Not,
    Unknown,
    Unavailable,
}

/// The language Bay was told to use (none follows the phone), the one it uses, and the phone's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
pub struct LanguageState {
    pub saved: Option<String>,
    pub current: String,
    pub device: String,
}

/// What the phone's engine can clear by itself. Neither until the app says so.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase", default)]
pub struct EngineClears {
    /// Cookies and cached files from a moment on, not just all of them.
    pub ranged: bool,
    /// Cached files without the cookies.
    pub cache_alone: bool,
}

/// A search engine as Settings › Search lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
pub struct EngineChoice {
    pub id: String,
    pub name: String,
}

/// Everything Settings shows: the store's preferences and what only the app knows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct SettingsContext {
    /// The language the pages are written in.
    pub locale: String,
    pub platform: SettingsPlatform,
    pub version: String,
    pub prefs: BrowserPreferences,
    pub engines: Vec<EngineChoice>,
    /// What the blocker says it is using ("8 lists active").
    pub blocker_detail: String,
    #[serde(default)]
    pub telemetry_sharing: bool,
    #[serde(default)]
    pub daily_count: bool,
    /// The wallpaper's name, said on its row.
    pub wallpaper_name: String,
    /// The home screen icon's name, said on its row; none where the phone can't change it.
    pub app_icon_name: Option<String>,
    pub language: LanguageState,
    pub default_browser: DefaultBrowser,
    pub open_tab_count: u32,
    /// The saved sign-ins; none while they load.
    pub logins: Option<Vec<LoginSummary>>,
    /// The error reports kept on this phone.
    #[serde(default)]
    pub crash_count: u32,
    /// What the Clear browsing data page is set to.
    #[serde(default)]
    pub clear: ClearChoice,
    #[serde(default)]
    pub engine_clears: EngineClears,
    /// What rows say of their own work, by row id.
    #[serde(default)]
    pub reports: Vec<RowReport>,
    pub sync: SyncView,
    /// Now, for "Synced 5 min ago".
    pub now: i64,
}

/// A row of the index as drawn: its tile, name and what it is set to.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct IndexRow {
    pub page: SettingsPage,
    /// The page's name; the row's test id is `settings-page-<id>`.
    pub id: String,
    pub title: String,
    pub value: Option<String>,
    pub tile: SettingsTile,
}

/// A page as drawn: its header (tile, name, one line), its sections, and whether it draws a body of its own.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SettingsPageView {
    pub page: SettingsPage,
    pub title: String,
    pub blurb: Option<String>,
    pub tile: Option<SettingsTile>,
    pub sections: Vec<SettingsSection>,
    pub drawn: bool,
    pub parent: Option<SettingsPage>,
}

/// The words of one language, English behind them, as the app's `t` looks them up.
pub(crate) struct Words {
    catalog: HashMap<String, String>,
    /// Between two sentences. Japanese has no space there.
    gap: &'static str,
}

impl Words {
    pub(crate) fn new(locale: &str) -> Self {
        Self {
            catalog: catalog(locale.to_owned()),
            gap: if locale.starts_with("ja") { "" } else { " " },
        }
    }

    pub(crate) fn t(&self, key: &str) -> String {
        self.catalog
            .get(key)
            .cloned()
            .unwrap_or_else(|| key.to_owned())
    }

    pub(crate) fn with(&self, key: &str, params: &[(&str, String)]) -> String {
        format_message(
            self.t(key),
            params
                .iter()
                .map(|(name, value)| ((*name).to_owned(), value.clone()))
                .collect(),
        )
    }

    fn sentences(&self, sentences: &[String]) -> String {
        sentences.join(self.gap)
    }
}

/// The index's cards, each page with its tile, name and what it is set to.
#[uniffi::export]
pub fn settings_index(ctx: SettingsContext) -> Vec<Vec<IndexRow>> {
    let words = Words::new(&ctx.locale);
    INDEX
        .iter()
        .map(|card| {
            card.iter()
                .filter_map(|page| {
                    Some(IndexRow {
                        page: *page,
                        id: page.name().to_owned(),
                        title: words.t(content::page_title(*page)),
                        value: content::index_value(*page, &ctx, &words),
                        tile: content::page_tile(*page)?,
                    })
                })
                .collect()
        })
        .collect()
}

/// A page: its header and sections.
#[uniffi::export]
pub fn settings_page(page: SettingsPage, ctx: SettingsContext) -> SettingsPageView {
    let words = Words::new(&ctx.locale);
    SettingsPageView {
        page,
        title: words.t(content::page_title(page)),
        blurb: content::page_blurb(page).map(|key| words.t(key)),
        tile: content::page_tile(page),
        sections: content::sections(page, &ctx, &words),
        drawn: page.is_drawn(),
        parent: page.parent(),
    }
}

/// The rows a query finds, as their pages draw them, grouped under the pages they are on.
#[uniffi::export]
pub fn settings_search(query: &str, ctx: SettingsContext) -> Vec<SettingsResultGroup> {
    search::search(query, &ctx, &Words::new(&ctx.locale))
}

/// The pages to open for a page: its parents first, so ‹ goes where it would have.
#[uniffi::export]
pub fn settings_path(page: SettingsPage) -> Vec<SettingsPage> {
    page.path()
}

/// What the custom engine's button does with what is typed, or none while it can't be used: it has to be an https
/// address with %s where the search goes.
#[uniffi::export]
pub fn custom_engine_action(typed: &str) -> Option<SettingsAction> {
    let url = typed.trim();
    is_custom_search_url(url).then(|| SettingsAction::UseCustomEngine { url: url.into() })
}

/// "Synced 5 min ago", and the like, in `locale`.
#[uniffi::export]
pub fn synced_ago_text(at: i64, now: i64, locale: &str) -> String {
    sync::synced_ago(at, now, &Words::new(locale))
}
