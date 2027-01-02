//! Reading saved state: anything unknown, out of range or broken is repaired or replaced by its default, so a
//! document either app wrote reads the same in both.

use std::collections::{BTreeMap, HashSet};

use serde_json::{Map, Value};

use super::bookmarks::{BOOKMARKS_ROOT, empty_bookmarks, parse_bookmarks};
use super::model::{
    ARCHIVE_LIMIT, DOWNLOAD_LIMIT, FAVICON_LIMIT, INTERRUPTED_DOWNLOAD, PERSONAL_SPACE_ID,
    PreferencesUpdate, ReaderSettingsInput, SPACE_ICON_LENGTH, START_PAGE_HOURS, SiteSettingInput,
    StartPageAfter, TEXT_SIZE_MAX, TEXT_SIZE_MIN, TEXT_SIZE_STEP, cap_history, personal_space,
    unique_by, with_space_emoji,
};
use super::types::*;
use crate::js;

/// Why saved state couldn't be read at all.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum StateError {
    #[error("The saved browsing state couldn’t be read.")]
    Unreadable,
}

fn string(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str)
}

fn non_empty(value: Option<&Value>) -> Option<&str> {
    string(value).filter(|text| !text.is_empty())
}

fn number(value: Option<&Value>) -> Option<f64> {
    value
        .and_then(Value::as_f64)
        .filter(|number| number.is_finite())
}

fn timestamp(value: Option<&Value>) -> Option<i64> {
    number(value)
        .filter(|number| *number >= 0.0)
        .map(|number| number as i64)
}

fn enum_value<T: serde::de::DeserializeOwned>(value: Option<&Value>) -> Option<T> {
    value
        .filter(|value| value.is_string())
        .and_then(|value| serde_json::from_value(value.clone()).ok())
}

fn is_plain_host(value: &str) -> bool {
    !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-')
}

static EMPTY: std::sync::LazyLock<Map<String, Value>> = std::sync::LazyLock::new(Map::new);

fn record(value: Option<&Value>) -> &Map<String, Value> {
    value.and_then(Value::as_object).unwrap_or(&EMPTY)
}

/// Reader settings as saved, with anything unknown taken from `fallback`.
pub fn parse_reader_settings(value: &Value, fallback: ReaderSettings) -> ReaderSettings {
    let settings = record(Some(value));
    ReaderSettings {
        theme: enum_value(settings.get("theme")).unwrap_or(fallback.theme),
        font: enum_value(settings.get("font")).unwrap_or(fallback.font),
        size: number(settings.get("size")).map_or(fallback.size, |size| {
            js::round(size).clamp(14.0, 28.0) as i64
        }),
    }
}

/// Reader settings from a typed control update: clamps finite size to 14–28, keeping fallback on non-finite input.
pub fn parse_reader_settings_input(
    input: ReaderSettingsInput,
    fallback: ReaderSettings,
) -> ReaderSettings {
    ReaderSettings {
        theme: input.theme,
        font: input.font,
        size: if input.size.is_finite() {
            js::round(input.size).clamp(14.0, 28.0) as i64
        } else {
            fallback.size
        },
    }
}

/// Element selectors as saved: trimmed, without empty or repeated ones.
pub fn parse_selectors(value: &Value) -> Vec<String> {
    let Some(selectors) = value.as_array() else {
        return Vec::new();
    };
    unique_by(
        selectors
            .iter()
            .filter_map(Value::as_str)
            .map(|selector| js::trim(selector).to_owned())
            .filter(|selector| !selector.is_empty())
            .collect(),
        Clone::clone,
    )
}

/// Element selectors from a typed action: trimmed, without empty or repeated ones.
pub fn normalize_selectors(selectors: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for selector in selectors {
        let trimmed = js::trim(selector);
        if !trimmed.is_empty() && seen.insert(trimmed) {
            out.push(trimmed.to_owned());
        }
    }
    out
}

fn snap_text_size(size: f64) -> i64 {
    (js::round(size / TEXT_SIZE_STEP as f64) * TEXT_SIZE_STEP as f64) as i64
}

/// One site's setting as saved: zoom snapped to the steps, the rest plainly true or false.
pub fn parse_site_setting(value: &Value) -> SiteSetting {
    let setting = record(Some(value));
    let block_off = setting.get("blockOff").and_then(Value::as_array);
    SiteSetting {
        text_size: number(setting.get("textSize"))
            .map(|size| snap_text_size(size).clamp(TEXT_SIZE_MIN, TEXT_SIZE_MAX)),
        reader: setting.get("reader") == Some(&Value::Bool(true)),
        desktop_mode: setting.get("desktopMode") == Some(&Value::Bool(true)),
        block_off: SITE_BLOCK_GROUPS
            .into_iter()
            .filter(|group| {
                block_off.is_some_and(|list| {
                    list.contains(&serde_json::to_value(group).unwrap_or_default())
                })
            })
            .collect(),
        swipe: enum_value(setting.get("swipe")),
        font: enum_value(setting.get("font")),
        fullscreen: setting.get("fullscreen") == Some(&Value::Bool(true)),
        force_dark: setting.get("forceDark") == Some(&Value::Bool(true)),
        // On unless turned off, so settings saved before it existed keep the player.
        mini_player: setting.get("miniPlayer") != Some(&Value::Bool(false)),
        hide_unread: setting.get("hideUnread") == Some(&Value::Bool(true)),
    }
}

pub fn parse_site_setting_input(input: &SiteSettingInput) -> SiteSetting {
    SiteSetting {
        text_size: input
            .text_size
            .filter(|size| size.is_finite())
            .map(|size| snap_text_size(size).clamp(TEXT_SIZE_MIN, TEXT_SIZE_MAX)),
        reader: input.reader,
        desktop_mode: input.desktop_mode,
        block_off: SITE_BLOCK_GROUPS
            .into_iter()
            .filter(|group| input.block_off.contains(group))
            .collect(),
        swipe: input.swipe,
        font: input.font,
        fullscreen: input.fullscreen,
        force_dark: input.force_dark,
        mini_player: input.mini_player,
        hide_unread: input.hide_unread,
    }
}

/// Applies a typed [`PreferencesUpdate`] directly in place with the same normalization and
/// validation rules as [`parse_preferences`]. Returns whether any field changed.
pub fn apply_preferences_update(
    prefs: &mut BrowserPreferences,
    update: &PreferencesUpdate,
) -> bool {
    let PreferencesUpdate {
        theme,
        text_size,
        search_suggestions,
        skip_amp,
        pull_to_refresh,
        start_page_after_hours,
        youtube,
        welcomed,
        open_search_on_launch,
        swipe_to_navigate,
        app_links,
        site_font,
        start_page,
    } = *update;

    let mut changed = false;

    if let Some(next) = theme
        && prefs.theme != next
    {
        prefs.theme = next;
        changed = true;
    }
    if let Some(size) = text_size {
        let next =
            if size.is_finite() && (TEXT_SIZE_MIN as f64..=TEXT_SIZE_MAX as f64).contains(&size) {
                snap_text_size(size)
            } else {
                BrowserPreferences::default().text_size
            };
        if prefs.text_size != next {
            prefs.text_size = next;
            changed = true;
        }
    }
    if let Some(next) = search_suggestions
        && prefs.search_suggestions != next
    {
        prefs.search_suggestions = next;
        changed = true;
    }
    if let Some(next) = skip_amp
        && prefs.skip_amp != next
    {
        prefs.skip_amp = next;
        changed = true;
    }
    if let Some(next) = pull_to_refresh
        && prefs.pull_to_refresh != next
    {
        prefs.pull_to_refresh = next;
        changed = true;
    }
    if let Some(after) = start_page_after_hours {
        let next = match after {
            StartPageAfter::Never => None,
            StartPageAfter::Hours { hours } => START_PAGE_HOURS
                .into_iter()
                .flatten()
                .find(|&choice| choice == hours),
        };
        if prefs.start_page_after_hours != next {
            prefs.start_page_after_hours = next;
            changed = true;
        }
    }
    if let Some(next) = youtube
        && prefs.youtube != next
    {
        prefs.youtube = next;
        changed = true;
    }
    if let Some(next) = welcomed
        && prefs.welcomed != next
    {
        prefs.welcomed = next;
        changed = true;
    }
    if let Some(next) = open_search_on_launch
        && prefs.open_search_on_launch != next
    {
        prefs.open_search_on_launch = next;
        changed = true;
    }
    if let Some(next) = swipe_to_navigate
        && prefs.swipe_to_navigate != next
    {
        prefs.swipe_to_navigate = next;
        changed = true;
    }
    if let Some(next) = app_links
        && prefs.app_links != next
    {
        prefs.app_links = next;
        changed = true;
    }
    if let Some(next) = site_font
        && prefs.site_font != next
    {
        prefs.site_font = next;
        changed = true;
    }
    if let Some(next) = start_page
        && prefs.start_page != next
    {
        prefs.start_page = next;
        changed = true;
    }

    changed
}

/// The preferences as the JSON object they're saved as.
pub fn preferences_json(preferences: &BrowserPreferences) -> Map<String, Value> {
    match serde_json::to_value(preferences) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

/// A point on the colour wheel: the hue wrapped into one turn, the saturation kept on the wheel. `None` when either
/// isn't a number.
pub fn wallpaper_color(hue: f64, saturation: f64) -> Option<WallpaperColor> {
    (hue.is_finite() && saturation.is_finite()).then(|| WallpaperColor {
        hue: hue.rem_euclid(360.0),
        saturation: saturation.clamp(0.0, 1.0),
    })
}

/// Saved preferences with anything unknown or out of range replaced by its default.
pub fn parse_preferences(saved: &Map<String, Value>) -> BrowserPreferences {
    let defaults = BrowserPreferences::default();
    let get = |key: &str| saved.get(key);
    let photo = string(get("wallpaperPhoto"))
        .filter(|uri| js::is_file_uri(uri))
        .map(str::to_owned);
    let youtube = record(get("youtube"));
    let flag = |map: &Map<String, Value>, key: &str| map.get(key) == Some(&Value::Bool(true));
    BrowserPreferences {
        search_engine_id: non_empty(get("searchEngineId"))
            .map_or(defaults.search_engine_id, str::to_owned),
        archive_after_days: match get("archiveAfterDays") {
            Some(Value::Null) => None,
            value => number(value)
                .filter(|days| [0.5, 1.0, 7.0, 30.0].contains(days))
                .or(defaults.archive_after_days),
        },
        block_content: get("blockContent")
            .and_then(Value::as_bool)
            .unwrap_or(defaults.block_content),
        blocking_paused_hosts: unique_by(
            get("blockingPausedHosts")
                .and_then(Value::as_array)
                .map(|hosts| {
                    hosts
                        .iter()
                        .filter_map(Value::as_str)
                        .filter(|host| is_plain_host(host))
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default(),
            Clone::clone,
        ),
        lock_private_tabs: flag(saved, "lockPrivateTabs"),
        reader: parse_reader_settings(get("reader").unwrap_or(&Value::Null), defaults.reader),
        hidden_elements: record(get("hiddenElements"))
            .iter()
            .filter_map(|(host, selectors)| {
                let host = js::normalize_host(host)?;
                let selectors = parse_selectors(selectors);
                (!selectors.is_empty()).then_some((host, selectors))
            })
            .collect(),
        translation_rules: get("translationRules")
            .and_then(|rules| serde_json::from_value(rules.clone()).ok())
            .unwrap_or_default(),
        site_settings: record(get("siteSettings"))
            .iter()
            .filter_map(|(host, setting)| {
                let host = js::normalize_host(host)?;
                let setting = parse_site_setting(setting);
                (!setting.is_default()).then_some((host, setting))
            })
            .collect(),
        wallpaper: match enum_value::<WallpaperId>(get("wallpaper")) {
            Some(WallpaperId::Photo) if photo.is_some() => WallpaperId::Photo,
            Some(WallpaperId::Photo) | None => defaults.wallpaper,
            Some(builtin) => builtin,
        },
        wallpaper_photo: photo,
        wallpaper_color: get("wallpaperColor")
            .and_then(Value::as_object)
            .and_then(|color| {
                wallpaper_color(number(color.get("hue"))?, number(color.get("saturation"))?)
            })
            .unwrap_or(defaults.wallpaper_color),
        wallpaper_grain: number(get("wallpaperGrain"))
            .filter(|level| (0.0..=100.0).contains(level))
            .map_or(defaults.wallpaper_grain, |level| js::round(level) as i64),
        theme: enum_value(get("theme")).unwrap_or(defaults.theme),
        text_size: number(get("textSize"))
            .filter(|size| (TEXT_SIZE_MIN as f64..=TEXT_SIZE_MAX as f64).contains(size))
            .map_or(defaults.text_size, snap_text_size),
        search_suggestions: get("searchSuggestions") != Some(&Value::Bool(false)),
        skip_amp: get("skipAmp") != Some(&Value::Bool(false)),
        pull_to_refresh: get("pullToRefresh") != Some(&Value::Bool(false)),
        start_page_after_hours: number(get("startPageAfterHours")).and_then(|hours| {
            START_PAGE_HOURS
                .into_iter()
                .flatten()
                .find(|choice| *choice as f64 == hours)
        }),
        youtube: YouTubeCleanup {
            shorts: flag(youtube, "shorts"),
            suggestions: flag(youtube, "suggestions"),
            distractions: flag(youtube, "distractions"),
        },
        // Saved before the welcome existed: whoever saved it has used Bay already.
        welcomed: get("welcomed") != Some(&Value::Bool(false)),
        // Off unless chosen.
        open_search_on_launch: flag(saved, "openSearchOnLaunch"),
        custom_search_url: string(get("customSearchUrl"))
            .filter(|url| js::is_custom_search_url(url))
            .map(str::to_owned),
        // Saved before the tips existed: whoever saved it knows Bay already, so they show to people new to it.
        tips_seen: match get("tipsSeen").and_then(Value::as_array) {
            None => TIP_IDS.to_vec(),
            Some(seen) => TIP_IDS
                .into_iter()
                .filter(|id| seen.contains(&serde_json::to_value(id).unwrap_or_default()))
                .collect(),
        },
        swipe_to_navigate: enum_value(get("swipeToNavigate")).unwrap_or(defaults.swipe_to_navigate),
        app_links: if string(get("appLinks")) == Some("browser") {
            AppLinks::Browser
        } else {
            AppLinks::App
        },
        site_font: enum_value(get("siteFont")).unwrap_or(defaults.site_font),
        start_page: {
            let saved = record(get("startPage"));
            let part = |key: &str, default: bool| {
                saved.get(key).and_then(Value::as_bool).unwrap_or(default)
            };
            StartPageParts {
                essentials: part("essentials", defaults.start_page.essentials),
                recent: part("recent", defaults.start_page.recent),
                bookmarks: part("bookmarks", defaults.start_page.bookmarks),
                devices: part("devices", defaults.start_page.devices),
            }
        },
    }
}

fn parse_tab(value: &Value) -> Option<BrowserTab> {
    let entry = value.as_object()?;
    let id = non_empty(entry.get("id"))?;
    let title = string(entry.get("title"))?;
    let url = string(entry.get("url")).filter(|url| url.is_empty() || js::is_web_address(url))?;
    Some(BrowserTab {
        id: id.into(),
        url: url.into(),
        title: title.into(),
        created_at: timestamp(entry.get("createdAt"))?,
        last_visit: timestamp(entry.get("lastVisit"))?,
        favicon: string(entry.get("favicon")).map(str::to_owned),
        snapshot: string(entry.get("snapshot"))
            .filter(|uri| js::is_file_uri(uri))
            .map(str::to_owned),
        private: false,
        space_id: PERSONAL_SPACE_ID.into(),
        folder_id: string(entry.get("folderId")).map(str::to_owned),
    })
}

fn array(value: Option<&Value>) -> &[Value] {
    value.and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

/// Saved bookmarks: a tree per space. A document from before spaces kept their own holds one tree (its root is
/// BOOKMARKS_ROOT), which is the personal space's.
fn parse_space_bookmarks(
    value: Option<&Value>,
    space_ids: &HashSet<String>,
) -> BTreeMap<String, Bookmarks> {
    let mut trees = BTreeMap::from([(PERSONAL_SPACE_ID.to_owned(), empty_bookmarks())]);
    let Some(saved) = value.and_then(Value::as_object) else {
        return trees;
    };
    if record(saved.get(BOOKMARKS_ROOT)).get("kind") == Some(&Value::String("folder".into())) {
        trees.insert(PERSONAL_SPACE_ID.into(), parse_bookmarks(value));
        return trees;
    }
    for (space_id, tree) in saved {
        if space_ids.contains(space_id) {
            trees.insert(space_id.clone(), parse_bookmarks(Some(tree)));
        }
    }
    trees
}

/// Reads saved state and repairs its collections before any screen sees it. `fallback` gives the tabs (and current
/// tab) when the document has none.
pub fn parse_browser_data(
    value: &Value,
    fallback: &BrowserData,
) -> Result<BrowserData, StateError> {
    let document = value.as_object().ok_or(StateError::Unreadable)?;
    let version = number(document.get("version"));
    if version != Some(1.0) && version != Some(2.0) {
        return Err(StateError::Unreadable);
    }
    let get = |key: &str| document.get(key);

    // Documents saved before spaces existed (v1) have none; everything falls into the personal space.
    let saved_spaces: Vec<BrowserSpace> = array(get("spaces"))
        .iter()
        .filter_map(|entry| {
            let entry = entry.as_object()?;
            Some(BrowserSpace {
                id: non_empty(entry.get("id"))?.into(),
                name: non_empty(entry.get("name"))
                    .map_or_else(|| "Space".into(), |name| js::slice(name, 40)),
                color: enum_value(entry.get("color")).unwrap_or(SpaceColor::Gray),
                icon: non_empty(entry.get("icon")).map(|icon| js::slice(icon, SPACE_ICON_LENGTH)),
            })
        })
        .collect();
    // The personal space is always there: its history and bookmarks are the ones that sync.
    let spaces = with_space_emoji(
        if saved_spaces
            .iter()
            .any(|space| space.id == PERSONAL_SPACE_ID)
        {
            saved_spaces
        } else {
            let mut all = vec![BrowserSpace {
                icon: None,
                ..personal_space()
            }];
            all.extend(saved_spaces);
            all
        },
    );
    let space_ids: HashSet<String> = spaces.iter().map(|space| space.id.clone()).collect();
    let space_of = |entry: &Map<String, Value>, fallback: &str| -> String {
        string(entry.get("spaceId"))
            .filter(|id| space_ids.contains(*id))
            .unwrap_or(fallback)
            .to_owned()
    };

    let folders: Vec<BrowserFolder> = array(get("folders"))
        .iter()
        .filter_map(|entry| {
            let entry = entry.as_object()?;
            let space_id = string(entry.get("spaceId")).filter(|id| space_ids.contains(*id))?;
            Some(BrowserFolder {
                id: non_empty(entry.get("id"))?.into(),
                space_id: space_id.into(),
                name: js::slice(non_empty(entry.get("name"))?, 40),
            })
        })
        .collect();

    let tabs: Vec<BrowserTab> = unique_by(
        array(get("tabs"))
            .iter()
            .filter_map(|entry| {
                let mut tab = parse_tab(entry)?;
                let entry = entry.as_object()?;
                tab.space_id = space_of(entry, PERSONAL_SPACE_ID);
                super::model::FolderLocation::repair(&folders, &mut tab);
                Some(tab)
            })
            .collect(),
        |tab| tab.id.clone(),
    );

    let history: Vec<HistoryEntry> = array(get("history"))
        .iter()
        .filter_map(|entry| {
            let entry = entry.as_object()?;
            let url = string(entry.get("url")).filter(|url| js::is_web_address(url))?;
            let visits = number(entry.get("visits")).filter(|visits| *visits > 0.0)?;
            Some(HistoryEntry {
                // History saved before spaces kept their own is the personal space's.
                space_id: space_of(entry, PERSONAL_SPACE_ID),
                url: url.into(),
                title: string(entry.get("title"))?.into(),
                favicon: string(entry.get("favicon")).map(str::to_owned),
                last_visit: timestamp(entry.get("lastVisit"))?,
                visits: visits.floor() as i64,
            })
        })
        .collect();

    let first_space = spaces[0].id.clone();
    let pinned_sites: Vec<PinnedSite> = array(get("pinnedSites"))
        .iter()
        .filter_map(|entry| {
            let entry = entry.as_object()?;
            let row = string(entry.get("kind")) == Some("row");
            Some(PinnedSite {
                id: non_empty(entry.get("id"))?.into(),
                url: string(entry.get("url"))
                    .filter(|url| js::is_web_address(url))?
                    .into(),
                title: string(entry.get("title"))?.into(),
                favicon: string(entry.get("favicon")).map(str::to_owned),
                // Pins from before spaces had them were the start page's: they become the first space's Essentials.
                space_id: space_of(entry, &first_space),
                kind: if row {
                    PinKind::Row
                } else {
                    PinKind::Essential
                },
                folder_id: string(entry.get("folderId"))
                    .filter(|_| row)
                    .map(str::to_owned),
            })
        })
        .collect();
    // Once per space; a pinned row whose folder went is loose in its space.
    let pinned_sites: Vec<PinnedSite> =
        unique_by(pinned_sites, |site| {
            (site.space_id.clone(), site.url.clone())
        })
        .into_iter()
        .map(|mut site| {
            if site.folder_id.as_deref().is_some_and(|id| {
                !super::model::FolderLocation::owned(&folders, &site.space_id, id)
            }) {
                site.folder_id = None;
            }
            site
        })
        .collect();

    let mut archive: Vec<ArchivedTab> = array(get("archive"))
        .iter()
        .filter_map(|entry| {
            let mut tab = parse_tab(entry).filter(|tab| !tab.url.is_empty())?;
            let entry = entry.as_object()?;
            let closed_at = timestamp(entry.get("closedAt"))?;
            tab.space_id = space_of(entry, PERSONAL_SPACE_ID);
            super::model::FolderLocation::repair(&folders, &mut tab);
            Some(ArchivedTab { tab, closed_at })
        })
        .collect();
    archive.sort_by_key(|entry| std::cmp::Reverse(entry.closed_at));
    let mut archive = unique_by(unique_by(archive, |entry| entry.tab.url.clone()), |entry| {
        entry.tab.id.clone()
    });
    archive.truncate(ARCHIVE_LIMIT);

    let mut downloads: Vec<DownloadItem> = unique_by(
        array(get("downloads"))
            .iter()
            .filter_map(|entry| {
                let entry = entry.as_object()?;
                let state: DownloadState = enum_value(entry.get("state"))?;
                let bytes = |key: &str| {
                    number(entry.get(key))
                        .filter(|value| *value > 0.0)
                        .map_or(0, |value| value as i64)
                };
                // A download Bay was running when it quit can't be resumed.
                let interrupted = state == DownloadState::Downloading;
                Some(DownloadItem {
                    id: non_empty(entry.get("id"))?.into(),
                    url: string(entry.get("url")).unwrap_or_default().into(),
                    filename: string(entry.get("filename"))?.into(),
                    state: if interrupted {
                        DownloadState::Failed
                    } else {
                        state
                    },
                    received: bytes("received"),
                    total: bytes("total"),
                    path: non_empty(entry.get("path")).map(str::to_owned),
                    error: if interrupted {
                        Some(INTERRUPTED_DOWNLOAD.into())
                    } else {
                        string(entry.get("error")).map(str::to_owned)
                    },
                    waiting: None,
                    profile: non_empty(entry.get("profile")).map(str::to_owned),
                    started_at: timestamp(entry.get("startedAt"))?,
                    private: false,
                })
            })
            .collect(),
        |item| item.id.clone(),
    );
    downloads.sort_by_key(|item| std::cmp::Reverse(item.started_at));
    downloads.truncate(DOWNLOAD_LIMIT);

    let tabs = if tabs.is_empty() {
        fallback.tabs.clone()
    } else {
        tabs
    };
    let active_tab = string(get("activeTabId")).and_then(|id| tabs.iter().find(|tab| tab.id == id));
    let saved_space = string(get("activeSpaceId"))
        .filter(|id| space_ids.contains(*id))
        .map_or(first_space, str::to_owned);
    // The space showing is the one the tab on screen is in.
    let active_space_id = active_tab.map_or(saved_space, |tab| tab.space_id.clone());
    let mut active_tab_ids: BTreeMap<String, String> = record(get("activeTabIds"))
        .iter()
        .filter_map(|(space_id, tab_id)| {
            let tab_id = tab_id.as_str()?;
            tabs.iter()
                .any(|tab| tab.id == tab_id && tab.space_id == *space_id)
                .then(|| (space_id.clone(), tab_id.to_owned()))
        })
        .collect();
    let resolved = active_tab
        .map(|tab| tab.id.clone())
        .or_else(|| active_tab_ids.get(&active_space_id).cloned())
        .or_else(|| {
            tabs.iter()
                .find(|tab| tab.space_id == active_space_id)
                .map(|tab| tab.id.clone())
        })
        .unwrap_or_default();
    if !resolved.is_empty() && !active_tab_ids.contains_key(&active_space_id) {
        active_tab_ids.insert(active_space_id.clone(), resolved.clone());
    }

    let mut favicons: indexmap::IndexMap<String, String> = record(get("favicons"))
        .iter()
        .filter_map(|(host, uri)| {
            let uri = uri.as_str().filter(|uri| js::is_file_uri(uri))?;
            is_plain_host(host).then(|| (host.clone(), uri.to_owned()))
        })
        .collect();
    let excess = favicons.len().saturating_sub(FAVICON_LIMIT);
    favicons.drain(..excess);

    let mut data = BrowserData {
        tab_pairs: array(get("tabPairs"))
            .iter()
            .filter_map(|row| serde_json::from_value(row.clone()).ok())
            .collect(),
        tab_groups: array(get("tabGroups"))
            .iter()
            .filter_map(|row| serde_json::from_value(row.clone()).ok())
            .collect(),
        pin_tabs: record(get("pinTabs"))
            .iter()
            .filter_map(|(id, tab)| Some((id.clone(), tab.as_str()?.to_owned())))
            .collect(),
        portable_details: record(get("portableDetails"))
            .iter()
            .filter(|(id, _)| space_ids.contains(*id))
            .filter_map(|(id, value)| {
                Some((id.clone(), serde_json::from_value(value.clone()).ok()?))
            })
            .collect(),
        bookmarks: parse_space_bookmarks(get("bookmarks"), &space_ids),
        spaces,
        active_space_id,
        active_tab_ids,
        folders,
        tabs,
        active_tab_id: resolved,
        history: cap_history(history),
        pinned_sites,
        archive,
        downloads,
        preferences: parse_preferences(record(get("preferences"))),
        link_routes: record(get("linkRoutes"))
            .iter()
            .filter_map(|(key, target)| {
                let id = target.as_str().filter(|id| space_ids.contains(*id))?;
                Some((crate::input::space_routes::domain_key(key)?, id.to_owned()))
            })
            .collect(),
        favicons,
        left_at: number(get("leftAt")).map(|at| at as i64),
        private: Default::default(),
    };
    super::grid::normalize(&mut data);
    super::pairs::focus(&mut data);
    Ok(data)
}

#[test]
fn restored_tabs_belong_to_their_own_spaces_and_folders() {
    use super::model::{create_tab, initial_browser_data};
    let tab = create_tab("p", 1, "https://a.example/", false, "personal");
    let fallback = initial_browser_data(tab.clone(), BrowserPreferences::default());
    let mut closed = serde_json::to_value(&tab).unwrap();
    closed["id"] = "closed".into();
    closed["folderId"] = "f".into();
    closed["closedAt"] = 2.into();
    let value = serde_json::json!({"version":2,"tabs":[tab],"spaces":[{"id":"work","name":"Work"}],
        "folders":[{"id":"f","name":"Pages","spaceId":"personal"}],"archive":[closed],
        "activeTabId":"missing","activeSpaceId":"work","activeTabIds":{"work":"p"}});
    let data = parse_browser_data(&value, &fallback).unwrap();
    assert_eq!(data.archive[0].tab.folder_id.as_deref(), Some("f"));
    assert_eq!(data.active_space_id, "work");
    assert!(data.active_tab_id.is_empty());
    assert!(!data.active_tab_ids.contains_key("work"));
}
