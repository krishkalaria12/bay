//! Reading saved state: anything unknown, out of range or broken is repaired or replaced by its default, so a
//! document either app wrote reads the same in both.

use std::collections::{BTreeMap, HashSet};
use std::hash::Hash;

use indexmap::IndexMap;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use super::bookmarks::{BOOKMARKS_ROOT, empty_bookmarks, parse_bookmarks};
use super::model::{
    ARCHIVE_LIMIT, DOWNLOAD_LIMIT, FAVICON_LIMIT, INTERRUPTED_DOWNLOAD, PERSONAL_SPACE_ID,
    SPACE_ICON_LENGTH, START_PAGE_HOURS, SiteSettingInput, TEXT_SIZE_MAX, TEXT_SIZE_MIN,
    TEXT_SIZE_STEP, cap_history, personal_space, with_space_emoji,
};
use super::types::*;
use crate::js;

/// Why saved state couldn't be read at all.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum StateError {
    #[error("The saved browsing state could not be read.")]
    Unreadable,
}

static EMPTY: std::sync::LazyLock<Map<String, Value>> = std::sync::LazyLock::new(Map::new);

#[derive(Clone, Copy)]
struct Obj<'a>(&'a Map<String, Value>);

impl<'a> Obj<'a> {
    fn from(v: Option<&'a Value>) -> Self {
        Self(v.and_then(Value::as_object).unwrap_or(&EMPTY))
    }
    fn get(self, k: &str) -> Option<&'a Value> {
        self.0.get(k)
    }
    fn s(self, k: &str) -> Option<&'a str> {
        self.get(k).and_then(Value::as_str)
    }
    fn str_owned(self, k: &str) -> Option<String> {
        self.s(k).map(str::to_owned)
    }
    fn ne(self, k: &str) -> Option<&'a str> {
        self.s(k).filter(|s| !s.is_empty())
    }
    fn num(self, k: &str) -> Option<f64> {
        self.get(k)
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite())
    }
    fn ts(self, k: &str) -> Option<i64> {
        self.num(k).filter(|&n| n >= 0.0).map(|n| n as i64)
    }
    fn flag(self, k: &str) -> bool {
        self.get(k) == Some(&Value::Bool(true))
    }
    fn not_false(self, k: &str) -> bool {
        self.get(k) != Some(&Value::Bool(false))
    }
    fn obj(self, k: &str) -> Self {
        Self::from(self.get(k))
    }
    fn arr(self, k: &str) -> &'a [Value] {
        self.get(k)
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice)
    }
    fn objs(self, k: &str) -> impl Iterator<Item = Self> + 'a {
        self.arr(k).iter().filter_map(Value::as_object).map(Self)
    }
    fn en<T: DeserializeOwned>(self, k: &str) -> Option<T> {
        let v = self.get(k).filter(|v| v.is_string())?;
        serde_json::from_value(v.clone()).ok()
    }
}

fn unique_by<T, K: Hash + Eq>(entries: Vec<T>, key: impl Fn(&T) -> K) -> Vec<T> {
    let mut seen = HashSet::new();
    entries
        .into_iter()
        .filter(|e| seen.insert(key(e)))
        .collect()
}

fn is_plain_host(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
}

fn snap_text_size(size: f64) -> i64 {
    (js::round(size / TEXT_SIZE_STEP as f64) * TEXT_SIZE_STEP as f64) as i64
}

/// Reader settings as saved, with anything unknown taken from `fallback`.
pub fn parse_reader_settings(value: &Value, fallback: ReaderSettings) -> ReaderSettings {
    let o = Obj::from(Some(value));
    ReaderSettings {
        theme: o.en("theme").unwrap_or(fallback.theme),
        font: o.en("font").unwrap_or(fallback.font),
        size: o
            .num("size")
            .map_or(fallback.size, |s| js::round(s).clamp(14.0, 28.0) as i64),
    }
}

/// Element selectors as saved: trimmed, without empty or repeated ones.
pub fn parse_selectors(value: &Value) -> Vec<String> {
    let Some(list) = value.as_array() else {
        return Vec::new();
    };
    let items = list
        .iter()
        .filter_map(Value::as_str)
        .map(|s| js::trim(s).to_owned())
        .filter(|s| !s.is_empty())
        .collect();
    unique_by(items, Clone::clone)
}

/// One site's setting as saved: zoom snapped to the steps, the rest plainly true or false.
pub fn parse_site_setting(value: &Value) -> SiteSetting {
    let o = Obj::from(Some(value));
    let off = o.arr("blockOff");
    SiteSetting {
        text_size: o
            .num("textSize")
            .map(|s| snap_text_size(s).clamp(TEXT_SIZE_MIN, TEXT_SIZE_MAX)),
        reader: o.flag("reader"),
        desktop_mode: o.flag("desktopMode"),
        block_off: SITE_BLOCK_GROUPS
            .into_iter()
            .filter(|g| off.contains(&serde_json::to_value(g).unwrap_or_default()))
            .collect(),
        swipe: o.en("swipe"),
        font: o.en("font"),
        fullscreen: o.flag("fullscreen"),
        force_dark: o.flag("forceDark"),
        // On unless turned off, so settings saved before it existed keep the player.
        mini_player: o.not_false("miniPlayer"),
    }
}

pub fn parse_site_setting_input(input: &SiteSettingInput) -> SiteSetting {
    parse_site_setting(&serde_json::to_value(input).unwrap_or_default())
}

/// The preferences as the JSON object they're saved as.
pub fn preferences_json(preferences: &BrowserPreferences) -> Map<String, Value> {
    match serde_json::to_value(preferences) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

/// Saved preferences with anything unknown or out of range replaced by its default.
pub fn parse_preferences(saved: &Map<String, Value>) -> BrowserPreferences {
    let d = BrowserPreferences::default();
    let o = Obj(saved);
    let yt = o.obj("youtube");
    let photo = o
        .s("wallpaperPhoto")
        .filter(|u| js::is_file_uri(u))
        .map(str::to_owned);
    let paused = o
        .arr("blockingPausedHosts")
        .iter()
        .filter_map(Value::as_str)
        .filter(|h| is_plain_host(h))
        .map(str::to_owned)
        .collect();
    let hidden = o
        .obj("hiddenElements")
        .0
        .iter()
        .filter_map(|(h, v)| {
            let host = js::normalize_host(h)?;
            let sel = parse_selectors(v);
            (!sel.is_empty()).then_some((host, sel))
        })
        .collect();
    let sites = o
        .obj("siteSettings")
        .0
        .iter()
        .filter_map(|(h, v)| {
            let host = js::normalize_host(h)?;
            let s = parse_site_setting(v);
            (!s.is_default()).then_some((host, s))
        })
        .collect();
    BrowserPreferences {
        search_engine_id: o
            .ne("searchEngineId")
            .map_or(d.search_engine_id, str::to_owned),
        archive_after_days: match o.get("archiveAfterDays") {
            Some(Value::Null) => None,
            _ => o
                .num("archiveAfterDays")
                .filter(|n| [0.5, 1.0, 7.0, 30.0].contains(n))
                .or(d.archive_after_days),
        },
        block_content: o
            .get("blockContent")
            .and_then(Value::as_bool)
            .unwrap_or(d.block_content),
        blocking_paused_hosts: unique_by(paused, Clone::clone),
        lock_private_tabs: o.flag("lockPrivateTabs"),
        reader: parse_reader_settings(o.get("reader").unwrap_or(&Value::Null), d.reader),
        hidden_elements: hidden,
        site_settings: sites,
        wallpaper: match o.en::<WallpaperId>("wallpaper") {
            Some(WallpaperId::Photo) if photo.is_some() => WallpaperId::Photo,
            Some(WallpaperId::Photo) | None => d.wallpaper,
            Some(w) => w,
        },
        wallpaper_photo: photo,
        theme: o.en("theme").unwrap_or(d.theme),
        text_size: o
            .num("textSize")
            .filter(|s| (TEXT_SIZE_MIN as f64..=TEXT_SIZE_MAX as f64).contains(s))
            .map_or(d.text_size, snap_text_size),
        search_suggestions: o.not_false("searchSuggestions"),
        skip_amp: o.not_false("skipAmp"),
        pull_to_refresh: o.not_false("pullToRefresh"),
        start_page_after_hours: o.num("startPageAfterHours").and_then(|h| {
            START_PAGE_HOURS
                .into_iter()
                .flatten()
                .find(|&c| c as f64 == h)
        }),
        youtube: YouTubeCleanup {
            shorts: yt.flag("shorts"),
            suggestions: yt.flag("suggestions"),
            distractions: yt.flag("distractions"),
        },
        welcomed: o.not_false("welcomed"),
        open_search_on_launch: o.flag("openSearchOnLaunch"),
        custom_search_url: o
            .s("customSearchUrl")
            .filter(|u| js::is_custom_search_url(u))
            .map(str::to_owned),
        tips_seen: match o.get("tipsSeen").and_then(Value::as_array) {
            None => TIP_IDS.to_vec(),
            Some(seen) => TIP_IDS
                .into_iter()
                .filter(|id| seen.contains(&serde_json::to_value(id).unwrap_or_default()))
                .collect(),
        },
        swipe_to_navigate: o.en("swipeToNavigate").unwrap_or(d.swipe_to_navigate),
        app_links: if o.s("appLinks") == Some("browser") {
            AppLinks::Browser
        } else {
            AppLinks::App
        },
        site_font: o.en("siteFont").unwrap_or(d.site_font),
    }
}

fn parse_tab(o: Obj, space_id: String, folder_id: Option<String>) -> Option<BrowserTab> {
    let url = o
        .s("url")
        .filter(|u| u.is_empty() || js::is_web_address(u))?;
    Some(BrowserTab {
        id: o.ne("id")?.into(),
        url: url.into(),
        title: o.s("title")?.into(),
        created_at: o.ts("createdAt")?,
        last_visit: o.ts("lastVisit")?,
        favicon: o.str_owned("favicon"),
        snapshot: o
            .s("snapshot")
            .filter(|u| js::is_file_uri(u))
            .map(str::to_owned),
        private: false,
        space_id,
        folder_id,
    })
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
    if Obj::from(saved.get(BOOKMARKS_ROOT)).s("kind") == Some("folder") {
        trees.insert(PERSONAL_SPACE_ID.into(), parse_bookmarks(value));
        return trees;
    }
    for (id, tree) in saved {
        if space_ids.contains(id) {
            trees.insert(id.clone(), parse_bookmarks(Some(tree)));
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
    let doc = Obj(value.as_object().ok_or(StateError::Unreadable)?);
    if !matches!(doc.num("version"), Some(1.0) | Some(2.0)) {
        return Err(StateError::Unreadable);
    }

    let saved_spaces: Vec<BrowserSpace> = doc
        .objs("spaces")
        .filter_map(|e| {
            Some(BrowserSpace {
                id: e.ne("id")?.into(),
                name: e
                    .ne("name")
                    .map_or_else(|| "Space".into(), |n| js::slice(n, 40)),
                color: e.en("color").unwrap_or(SpaceColor::Gray),
                icon: e.ne("icon").map(|i| js::slice(i, SPACE_ICON_LENGTH)),
            })
        })
        .collect();
    let spaces = with_space_emoji(if saved_spaces.iter().any(|s| s.id == PERSONAL_SPACE_ID) {
        saved_spaces
    } else {
        let mut all = vec![BrowserSpace {
            icon: None,
            ..personal_space()
        }];
        all.extend(saved_spaces);
        all
    });
    let space_ids: HashSet<String> = spaces.iter().map(|s| s.id.clone()).collect();
    let space_of = |e: Obj, def: &str| {
        e.s("spaceId")
            .filter(|id| space_ids.contains(*id))
            .unwrap_or(def)
            .to_owned()
    };

    let folders: Vec<BrowserFolder> = doc
        .objs("folders")
        .filter_map(|e| {
            let space_id = e.s("spaceId").filter(|id| space_ids.contains(*id))?.into();
            Some(BrowserFolder {
                id: e.ne("id")?.into(),
                space_id,
                name: js::slice(e.ne("name")?, 40),
            })
        })
        .collect();

    let tabs = unique_by(
        doc.objs("tabs")
            .filter_map(|e| {
                let fld = e
                    .s("folderId")
                    .filter(|id| folders.iter().any(|f| f.id == *id))
                    .map(str::to_owned);
                parse_tab(e, space_of(e, PERSONAL_SPACE_ID), fld)
            })
            .collect(),
        |t| t.id.clone(),
    );

    let history: Vec<HistoryEntry> = doc
        .objs("history")
        .filter_map(|e| {
            let url = e.s("url").filter(|u| js::is_web_address(u))?.into();
            let visits = e.num("visits").filter(|&v| v > 0.0)?.floor() as i64;
            Some(HistoryEntry {
                space_id: space_of(e, PERSONAL_SPACE_ID),
                url,
                title: e.s("title")?.into(),
                favicon: e.str_owned("favicon"),
                last_visit: e.ts("lastVisit")?,
                visits,
            })
        })
        .collect();

    let first_space = spaces[0].id.clone();
    let pinned_sites = unique_by(
        doc.objs("pinnedSites")
            .filter_map(|e| {
                let row = e.s("kind") == Some("row");
                let space_id = space_of(e, &first_space);
                let folder_id = e
                    .s("folderId")
                    .filter(|id| {
                        row && folders
                            .iter()
                            .any(|f| f.id == *id && f.space_id == space_id)
                    })
                    .map(str::to_owned);
                Some(PinnedSite {
                    id: e.ne("id")?.into(),
                    url: e.s("url").filter(|u| js::is_web_address(u))?.into(),
                    title: e.s("title")?.into(),
                    favicon: e.str_owned("favicon"),
                    space_id,
                    kind: if row {
                        PinKind::Row
                    } else {
                        PinKind::Essential
                    },
                    folder_id,
                })
            })
            .collect(),
        |s| (s.space_id.clone(), s.url.clone()),
    );

    let mut archive: Vec<ArchivedTab> = doc
        .objs("archive")
        .filter_map(|e| {
            let tab =
                parse_tab(e, space_of(e, PERSONAL_SPACE_ID), None).filter(|t| !t.url.is_empty())?;
            Some(ArchivedTab {
                tab,
                closed_at: e.ts("closedAt")?,
            })
        })
        .collect();
    archive.sort_by_key(|e| std::cmp::Reverse(e.closed_at));
    let mut archive = unique_by(unique_by(archive, |e| e.tab.url.clone()), |e| {
        e.tab.id.clone()
    });
    archive.truncate(ARCHIVE_LIMIT);

    let mut downloads = unique_by(
        doc.objs("downloads")
            .filter_map(|e| {
                let state: DownloadState = e.en("state")?;
                let bytes = |k| e.num(k).filter(|&v| v > 0.0).map_or(0, |v| v as i64);
                let interrupted = state == DownloadState::Downloading;
                Some(DownloadItem {
                    id: e.ne("id")?.into(),
                    url: e.s("url").unwrap_or_default().into(),
                    filename: e.s("filename")?.into(),
                    state: if interrupted {
                        DownloadState::Failed
                    } else {
                        state
                    },
                    received: bytes("received"),
                    total: bytes("total"),
                    path: e.ne("path").map(str::to_owned),
                    error: if interrupted {
                        Some(INTERRUPTED_DOWNLOAD.into())
                    } else {
                        e.str_owned("error")
                    },
                    waiting: None,
                    started_at: e.ts("startedAt")?,
                    private: false,
                })
            })
            .collect(),
        |d| d.id.clone(),
    );
    downloads.sort_by_key(|d| std::cmp::Reverse(d.started_at));
    downloads.truncate(DOWNLOAD_LIMIT);

    let active_tab = doc
        .s("activeTabId")
        .and_then(|id| tabs.iter().find(|t| t.id == id));
    let active_space_id = doc
        .s("activeSpaceId")
        .filter(|id| space_ids.contains(*id))
        .map_or(first_space, str::to_owned);
    let mut active_tab_ids: BTreeMap<String, String> = doc
        .obj("activeTabIds")
        .0
        .iter()
        .filter_map(|(sp, v)| {
            let tid = v.as_str()?;
            (space_ids.contains(sp) && tabs.iter().any(|t| t.id == tid))
                .then(|| (sp.clone(), tid.to_owned()))
        })
        .collect();
    let resolved = active_tab
        .or_else(|| tabs.iter().find(|t| t.space_id == active_space_id))
        .or_else(|| tabs.first())
        .map_or_else(|| fallback.active_tab_id.clone(), |t| t.id.clone());
    if !resolved.is_empty() && !active_tab_ids.contains_key(&active_space_id) {
        active_tab_ids.insert(active_space_id.clone(), resolved.clone());
    }

    let mut favicons: IndexMap<String, String> = doc
        .obj("favicons")
        .0
        .iter()
        .filter_map(|(h, v)| {
            let uri = v.as_str().filter(|u| js::is_file_uri(u))?;
            is_plain_host(h).then(|| (h.clone(), uri.to_owned()))
        })
        .collect();
    favicons.drain(..favicons.len().saturating_sub(FAVICON_LIMIT));

    Ok(BrowserData {
        bookmarks: parse_space_bookmarks(doc.get("bookmarks"), &space_ids),
        spaces,
        active_space_id,
        active_tab_ids,
        folders,
        tabs: if tabs.is_empty() {
            fallback.tabs.clone()
        } else {
            tabs
        },
        active_tab_id: resolved,
        history: cap_history(history),
        pinned_sites,
        archive,
        downloads,
        preferences: parse_preferences(doc.obj("preferences").0),
        favicons,
        left_at: doc.num("leftAt").map(|at| at as i64),
    })
}
