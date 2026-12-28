//! The command bar's actions (commandBar/commandBarActions.ts barActions, core/fuzzy.ts matchActions): the commands it
//! offers for what's typed, each shown when the window's tab allows it, and the spaces to switch to.

pub mod addons;

use std::collections::HashMap;

use bay_state::Browser;
use bay_state::model::Tab;

use crate::bookmarks_page::bookmark_space_id;
use crate::site::developer::{is_developer_url, site_key};
use crate::{desktop_shortcuts, shortcuts};

/// What an action needs of the window's tab (ActionDef.needs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Needs {
    Nothing,
    /// A tab with an address.
    Page,
    /// An http(s) site.
    Site,
    Tab,
    TabJump {
        forward: bool,
    },
    /// A split that can be pinned as one row.
    Split,
    /// A window that isn't private.
    Spaces,
    /// A site a Boost can be made for.
    Boost,
    /// A Chromium web page in a window that isn't private (Adaptive Dark Mode for This Site).
    AdaptiveDarkSite,
}

/// Its title for the window's state.
type Title = fn(&Browser, &str, Option<&Tab>) -> String;

struct Def {
    command: &'static str,
    arg: Option<&'static str>,
    title: Result<&'static str, Title>,
    icon: &'static str,
    hint: Option<&'static str>,
    keywords: &'static [&'static str],
    needs: Needs,
}

const fn def(command: &'static str, title: &'static str, icon: &'static str) -> Def {
    Def {
        command,
        arg: None,
        title: Ok(title),
        icon,
        hint: None,
        keywords: &[],
        needs: Needs::Nothing,
    }
}

impl Def {
    fn id(&self) -> String {
        match self.arg {
            Some(arg) => format!("{}|{arg}", self.command),
            None => self.command.to_owned(),
        }
    }

    const fn hint(mut self, hint: &'static str) -> Self {
        self.hint = Some(hint);
        self
    }
    const fn keywords(mut self, keywords: &'static [&'static str]) -> Self {
        self.keywords = keywords;
        self
    }
    const fn needs(mut self, needs: Needs) -> Self {
        self.needs = needs;
        self
    }
    const fn titled(mut self, title: Title) -> Self {
        self.title = Err(title);
        self
    }
    const fn arg(mut self, arg: &'static str) -> Self {
        self.arg = Some(arg);
        self
    }
}

fn layout_is_top(b: &Browser, window_id: &str) -> bool {
    let window = b.windows.get(window_id).and_then(|w| w.tab_layout.clone());
    window.as_deref().or(b.settings.str("tabLayout")) == Some("top")
}

fn setting_on(b: &Browser, key: &str) -> bool {
    b.settings
        .value(key)
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

fn pinnable_split(b: &Browser, tab_id: &str) -> bool {
    b.split_of(tab_id).is_some_and(|split| {
        !split
            .tab_ids
            .iter()
            .any(|id| b.tabs.get(id).is_some_and(|t| t.pinned))
    })
}

/// Pin Tab's title (pinRowTitle): the tab's row, or its whole split.
fn pin_row_title(b: &Browser, tab_id: &str) -> String {
    let split = b.split_of(tab_id).filter(|_| pinnable_split(b, tab_id));
    let pinned = match split {
        Some(split) => b.is_pinned_split(split),
        None => b
            .tabs
            .get(tab_id)
            .is_some_and(|t| t.pinned_row == Some(true)),
    };
    let noun = if split.is_some() { "Split View" } else { "Tab" };
    format!("{} {noun}", if pinned { "Unpin" } else { "Pin" })
}

const ADAPTIVE_DARK_WORDS: &[&str] = &[
    "dark websites",
    "dark pages",
    "force dark",
    "dark reader",
    "night mode",
    "darken websites",
];

/// The actions in the order React lists them (DEFS; the Mac's menu bar holds the window menu's own).
const DEFS: &[Def] = &[
    def("newTab", "New Tab", "plus")
        .hint("⌘T")
        .keywords(&["open tab"]),
    def("newWindow", "New Window", "macwindow").hint("⌘N"),
    def("newIncognitoWindow", "New Incognito Window", "eyeglasses")
        .hint("⇧⌘N")
        .keywords(&["private window", "incognito"]),
    def("closeTab", "Close Tab", "xmark")
        .hint("⌘W")
        .needs(Needs::Tab),
    def("closeAllTabs", "Close All Tabs", "xmark.square").hint("⇧⌘K"),
    def(
        "reopenClosedTab",
        "Reopen Closed Tab",
        "arrow.uturn.backward",
    )
    .hint("⇧⌘T")
    .keywords(&["undo close", "restore tab"]),
    def("togglePin", "", "pin")
        .titled(|_, _, tab| {
            if tab.is_some_and(|t| t.pinned) {
                "Unpin from Top Apps".into()
            } else {
                "Move to Top Apps".into()
            }
        })
        .keywords(&[
            "pin",
            "unpin",
            "pin tab",
            "unpin tab",
            "remove from top apps",
            "favorites",
        ])
        .needs(Needs::Tab),
    def("togglePinRow", "", "pin")
        .titled(|b, _, tab| tab.map(|t| pin_row_title(b, &t.id)).unwrap_or_default())
        .hint("⇧⌘D")
        .keywords(&[
            "pin split",
            "unpin split",
            "pin split view",
            "unpin split view",
        ])
        .needs(Needs::Split),
    def("duplicateTab", "Duplicate Tab", "plus.square.on.square").needs(Needs::Tab),
    def("renameTab", "Rename Tab", "pencil")
        .hint("⌃⌘R")
        .needs(Needs::Tab),
    def("searchTabs", "Search Tabs", "magnifyingglass").hint("⇧⌘A"),
    def("cleanUpTabs", "Archive inactive tabs", "sparkles")
        .titled(|b, w, _| crate::cleanup::inactive_label(b, w))
        .hint("⌥⌘K")
        .keywords(&["clean up tabs", "clean up", "archive inactive tabs"]),
    def("cleanUpTabs", "Archive tabs", "archivebox")
        .arg("clear")
        .titled(|b, w, _| {
            let count = b.clean_up_candidates(w, 0., b.now(), None).len();
            format!("Archive {}", crate::settings_panes::plural(count, "tab"))
        })
        .keywords(&["clear", "clear tabs"]),
    def("tidyTabs", "Group tabs", "rectangle.stack").keywords(&[
        "tidy",
        "tidy tabs",
        "group tabs",
        "organize tabs",
        "sort tabs",
        "group by topic",
    ]),
    def(
        "newGroupWithTabs",
        "New Group with Tab",
        "folder.badge.plus",
    )
    .hint("⌃⌘N")
    .keywords(&["tab group"])
    .needs(Needs::Tab),
    def("reload", "Reload Page", "arrow.clockwise")
        .hint("⌘R")
        .keywords(&["refresh"])
        .needs(Needs::Page),
    def("forceReload", "Force Reload Page", "arrow.clockwise")
        .hint("⇧⌘R")
        .keywords(&["hard reload", "hard refresh"])
        .needs(Needs::Page),
    def("toggleMute", "", "speaker.slash")
        .titled(|_, _, tab| {
            if tab.is_some_and(|t| t.muted) {
                "Unmute Site".into()
            } else {
                "Mute Site".into()
            }
        })
        .keywords(&["mute", "unmute", "silence"])
        .needs(Needs::Page),
    def("copyUrl", "Copy URL", "link")
        .hint("⇧⌘C")
        .keywords(&["copy link"])
        .needs(Needs::Page),
    def("copyUrlAsMarkdown", "Copy URL as Markdown", "link")
        .hint("⌥⇧⌘C")
        .keywords(&["markdown link"])
        .needs(Needs::Page),
    def("findInPage", "Find in Page", "text.magnifyingglass")
        .hint("⌘F")
        .needs(Needs::Page),
    def("bookmarkPage", "", "bookmark")
        .titled(|b, window_id, tab| {
            let space = bookmark_space_id(b, window_id);
            if tab.is_some_and(|t| !t.url.is_empty() && b.bookmarks.is_bookmarked(&space, &t.url)) {
                "Remove Bookmark".into()
            } else {
                "Bookmark This Page".into()
            }
        })
        .hint("⌘D")
        .keywords(&["add bookmark", "bookmark"])
        .needs(Needs::Page),
    def("print", "Print", "printer")
        .hint("⌘P")
        .needs(Needs::Page),
    def("share", "Share", "square.and.arrow.up").needs(Needs::Page),
    def("capture", "Capture", "camera.viewfinder")
        .hint("⇧⌘2")
        .keywords(&[
            "screenshot",
            "screen capture",
            "snip",
            "capture element",
            "capture area",
        ])
        .needs(Needs::Page),
    def("captureFullPage", "Capture Full Page", "camera")
        .keywords(&["full page screenshot", "screenshot", "scrolling screenshot"])
        .needs(Needs::Page),
    def(
        "capturePortrait",
        "Capture in Portrait",
        "photo.on.rectangle",
    )
    .keywords(&[
        "portrait mode",
        "screenshot",
        "framed screenshot",
        "pretty screenshot",
    ])
    .needs(Needs::Page),
    def("newBoost", "Boost This Site", "paintbrush.pointed")
        .keywords(&[
            "new boost",
            "boost",
            "customize site",
            "restyle",
            "custom css",
            "site colors",
            "change font",
            "dark mode for site",
        ])
        .needs(Needs::Boost),
    def("zapElements", "Zap Elements", "bolt")
        .keywords(&[
            "zap",
            "hide element",
            "remove element",
            "block element",
            "boost",
        ])
        .needs(Needs::Boost),
    def("zoomIn", "Zoom In", "plus.magnifyingglass")
        .hint("⌘+")
        .needs(Needs::Page),
    def("zoomOut", "Zoom Out", "minus.magnifyingglass")
        .hint("⌘-")
        .needs(Needs::Page),
    def("zoomReset", "Actual Size", "1.magnifyingglass")
        .hint("⌘0")
        .keywords(&["reset zoom"])
        .needs(Needs::Page),
    def("devTools", "Developer Tools", "hammer")
        .hint("⌥⌘I")
        .keywords(&["inspect", "devtools", "console"])
        .needs(Needs::Page),
    def(
        "toggleDeveloperMode",
        "",
        "chevron.left.forwardslash.chevron.right",
    )
    .titled(|b, _, tab| {
        if tab.is_some_and(|t| is_developer_url(&b.settings, &t.url)) {
            "Turn Off Developer Mode for This Site".into()
        } else {
            "Turn On Developer Mode for This Site".into()
        }
    })
    .keywords(&[
        "developer mode",
        "dev mode",
        "inspect",
        "localhost",
        "ruler",
    ])
    .needs(Needs::Site),
    def("toggleSidebarPosition", "", "sidebar.right")
        .titled(|b, _, _| {
            if b.settings.str("sidebarPosition") == Some("right") {
                "Move Sidebar to the Left".into()
            } else {
                "Move Sidebar to the Right".into()
            }
        })
        .keywords(&[
            "sidebar position",
            "sidebar side",
            "right sidebar",
            "left sidebar",
            "flip sidebar",
        ]),
    def("toggleFullUrl", "", "text.alignleft").titled(|b, _, _| {
        if setting_on(b, "showFullUrl") {
            "Hide Full URL".into()
        } else {
            "Show Full URL".into()
        }
    }),
    def("toggleAdaptiveDarkMode", "", "circle.lefthalf.filled")
        .titled(|b, _, _| {
            if bay_state::store::adaptive_dark::everywhere(&b.settings) {
                "Turn Off Adaptive Dark Mode".into()
            } else {
                "Turn On Adaptive Dark Mode".into()
            }
        })
        .keywords(ADAPTIVE_DARK_WORDS),
    def(
        "toggleAdaptiveDarkModeForSite",
        "",
        "circle.lefthalf.filled",
    )
    .titled(|b, _, tab| {
        let on =
            tab.is_some_and(|t| bay_state::store::adaptive_dark::chosen_for(&b.settings, &t.url));
        format!(
            "Turn {} Adaptive Dark Mode for This Site",
            if on { "Off" } else { "On" }
        )
    })
    .keywords(ADAPTIVE_DARK_WORDS)
    .needs(Needs::AdaptiveDarkSite),
    def("toggleSidebar", "Auto-Hide Tabs", "sidebar.left")
        .hint("⌘S")
        .keywords(&[
            "toggle sidebar",
            "hide sidebar",
            "show sidebar",
            "focus mode",
        ]),
    def(
        "toggleBookmarksBar",
        "Toggle Bookmarks Bar",
        "menubar.rectangle",
    )
    .hint("⇧⌘B")
    .keywords(&["bookmarks bar"]),
    def("newEasel", "New Easel", "scribble.variable")
        .hint("⌃⇧E")
        .keywords(&["whiteboard", "canvas", "create easel"]),
    def("openLibrary", "Open Library", "books.vertical").keywords(&[
        "media",
        "captures",
        "easels",
        "archived tabs",
        "library",
    ]),
    def("downloads", "Downloads", "arrow.down.circle")
        .hint("⇧⌘J")
        .keywords(&["show downloads", "dl"]),
    def("showHistory", "History", "clock")
        .hint("⌘Y")
        .keywords(&["show history"]),
    def("manageBookmarks", "Bookmarks", "book")
        .hint("⌥⌘B")
        .keywords(&["manage bookmarks", "show bookmarks"]),
    def("openSettings", "Settings", "gearshape")
        .hint("⌘,")
        .keywords(&["preferences", "prefs", "options"]),
    def("clearCookiesAndCache", "Clear Cookies and Cache", "trash")
        .keywords(&[
            "clear cookies",
            "clear cache",
            "clear site data",
            "delete cookies",
            "sign out of site",
        ])
        .needs(Needs::Site),
    def("clearBrowsingData", "Clear Browsing Data", "trash")
        .hint("⇧⌘⌫")
        .keywords(&["clear history", "clear cache", "clear cookies"]),
    def(
        "importBrowserData",
        "Import Browser Data",
        "square.and.arrow.down",
    )
    .keywords(&["import bookmarks", "import passwords"]),
    def("keyboardShortcuts", "Keyboard Shortcuts", "keyboard").keywords(&["shortcuts", "hotkeys"]),
    def("sendFeedback", "Report a Problem", "text.bubble").keywords(&["feedback", "bug report"]),
    def("showOnboarding", "Set Up Bay", "checklist").keywords(&["onboarding", "welcome"]),
    def("changelog", "Changelog", "doc.text").keywords(&["release notes", "what's new"]),
    def("mergeAllWindows", "Merge All Windows", "rectangle.stack").needs(Needs::Spaces),
    def("newSpace", "New Space", "plus.square.on.square")
        .keywords(&["create space", "new profile", "create profile"])
        .needs(Needs::Spaces),
    def("editTheme", "Edit Theme", "paintpalette")
        .keywords(&[
            "theme",
            "space color",
            "colour",
            "appearance",
            "personalize",
            "look",
            "gradient",
            "edit look",
        ])
        .needs(Needs::Spaces),
    def("setAppearance", "Dark Appearance", "moon")
        .arg("dark")
        .keywords(&["dark mode"]),
    def("setAppearance", "Light Appearance", "sun.max")
        .arg("light")
        .keywords(&["light mode"]),
    def(
        "setAppearance",
        "Use System Appearance",
        "circle.lefthalf.filled",
    )
    .arg("auto")
    .keywords(&["auto appearance", "system appearance"]),
    def("toggleTabLayout", "", "rectangle.split.2x1")
        .hint("⇧⌘S")
        .titled(|b, window_id, _| {
            if layout_is_top(b, window_id) {
                "Show Tabs in Sidebar".into()
            } else {
                "Show Tabs on Top".into()
            }
        }),
    def("toggleAddressBar", "", "line.3.horizontal").titled(|b, _, _| {
        if b.settings.str("addressBar") == Some("sidebar") {
            "Show Address Bar in Toolbar".into()
        } else {
            "Show Address Bar in Sidebar".into()
        }
    }),
    def("splitActions", "Split View Actions…", "rectangle.split.2x1")
        .keywords(&[
            "swap pane",
            "move pane",
            "detach pane",
            "close pane",
            "split with tab",
        ])
        .needs(Needs::Tab),
    def("openSplitPane", "Open Split Pane", "rectangle.split.2x1")
        .hint("⌃⇧=")
        .needs(Needs::Tab),
    def("tabBack", "Back Through Tabs", "chevron.left")
        .hint("⌥⌘[")
        .needs(Needs::TabJump { forward: false }),
    def("tabForward", "Forward Through Tabs", "chevron.right")
        .hint("⌥⌘]")
        .needs(Needs::TabJump { forward: true }),
    def("nextTab", "Next Tab", "chevron.right")
        .hint("⇧⌘]")
        .needs(Needs::Tab),
    def("previousTab", "Previous Tab", "chevron.left")
        .hint("⇧⌘[")
        .needs(Needs::Tab),
    def("bookmarkAllTabs", "Bookmark All Tabs…", "bookmark").needs(Needs::Tab),
    def(
        "manageExtensions",
        "Manage Extensions",
        "puzzlepiece.extension",
    )
    .keywords(&["extension settings"]),
    def("addExtension", "Add Extension", "puzzlepiece.extension")
        .keywords(&["chrome web store", "install extension"]),
    def("pinExtensions", "Pin Extensions", "pin").keywords(&["extension toolbar"]),
];

/// One of the bar's actions: its id is the command, or `command|arg`.
#[derive(Clone, Debug, PartialEq)]
pub struct BarAction {
    pub id: String,
    pub title: String,
    pub icon: String,
    pub hint: Option<String>,
    pub keywords: Vec<String>,
}

/// Windows/Linux have their own command table (e.g. History is Ctrl+H, Downloads
/// is Ctrl+J). As in the native menus, prefer the first binding of each action.
fn shortcut_hints(b: &Browser, macos: bool) -> HashMap<String, String> {
    let setting = b.settings.value("shortcuts");
    let mut hints = HashMap::new();
    if macos {
        let overrides = shortcuts::overrides_of(setting);
        for def in DEFS {
            if let Some(hint) = def.hint {
                hints.insert(def.command.to_owned(), hint.to_owned());
            }
        }
        for id in overrides.keys() {
            let combo = shortcuts::bar_keys(id, false, &shortcuts::Combo::default(), &overrides);
            hints.insert(id.clone(), shortcuts::format_shortcut_for(&combo, true));
        }
    } else {
        let ids = DEFS.iter().map(Def::id).collect();
        for binding in desktop_shortcuts::effective(setting, &ids) {
            if !binding.id.is_empty() {
                hints
                    .entry(binding.id)
                    .or_insert_with(|| shortcuts::format_shortcut_for(&binding.combo, false));
            }
        }
    }
    hints.retain(|_, hint| !hint.is_empty());
    hints
}

/// Split modifier glyphs without splitting named keys such as Tab, F12 or
/// Backspace. A literal plus (⌘+ or Ctrl++) is a key, unlike a chord separator.
pub fn keycap_tokens(hint: &str) -> Vec<&str> {
    let mut keys = Vec::new();
    let mut rest = hint.trim();
    while let Some(modifier @ ('⌃' | '⌥' | '⇧' | '⌘' | '🌐')) = rest.chars().next() {
        let (key, suffix) = rest.split_at(modifier.len_utf8());
        keys.push(key);
        rest = suffix.trim_start();
    }
    while !rest.is_empty() {
        let (key, suffix) = if rest == "+" {
            ("+", "")
        } else {
            rest.split_once('+').unwrap_or((rest, ""))
        };
        rest = suffix.trim_start();
        keys.push(match key.trim() {
            "" => continue,
            "Enter" => "↵",
            "Up" | "ArrowUp" => "↑",
            "Down" | "ArrowDown" => "↓",
            "Left" | "ArrowLeft" => "←",
            "Right" | "ArrowRight" => "→",
            name => name,
        });
    }
    keys
}

/// The window's actions, of the commands `runs` says this build has, then the spaces to switch to. `boosts` says
/// whether Boosts run here (boostsAvailable).
pub fn bar_actions(
    b: &Browser,
    window_id: &str,
    boosts: bool,
    runs: impl Fn(&str) -> bool,
) -> Vec<BarAction> {
    let window = b.windows.get(window_id);
    let tab = b
        .active_tab_id(window_id, None)
        .and_then(|id| b.tabs.get(&id));
    let url = tab.map_or("", |t| t.url.as_str());
    let private = window.is_some_and(|w| w.incognito);
    let macos = cfg!(target_os = "macos");
    let mut hints = shortcut_hints(b, macos);
    let mut out: Vec<BarAction> = DEFS
        .iter()
        .filter(|d| runs(d.command))
        .filter(|d| match d.needs {
            Needs::Nothing => true,
            Needs::Page => !url.is_empty(),
            Needs::Site => !site_key(url).is_empty(),
            Needs::Tab => tab.is_some(),
            Needs::TabJump { forward } => b.can_jump_tab(window_id, forward),
            Needs::Split => tab.is_some_and(|t| pinnable_split(b, &t.id)),
            Needs::Spaces => !private,
            Needs::Boost => boosts && crate::library::boosts::boost_host(url).is_some(),
            Needs::AdaptiveDarkSite => {
                !private
                    && tab.is_some_and(|t| b.tab_engine_str(&t.id) == bay_state::store::CHROMIUM)
                    && bay_state::store::adaptive_dark::site_of(url).is_some()
            }
        })
        .map(|d| {
            let id = d.id();
            BarAction {
                hint: hints.remove(&id),
                id,
                title: match d.title {
                    Ok(title) => title.to_owned(),
                    Err(title) => title(b, window_id, tab),
                },
                icon: d.icon.to_owned(),
                keywords: d.keywords.iter().map(|k| (*k).to_owned()).collect(),
            }
        })
        .collect();
    if window.is_some_and(|w| !w.incognito) && runs("switchSpace") {
        let current = window.map(|w| w.space_id.as_str()).unwrap_or_default();
        for (i, id) in b.space_order.iter().enumerate() {
            if id == current {
                continue;
            }
            let name = b.spaces.get(id).map(|s| s.name.clone()).unwrap_or_default();
            out.push(BarAction {
                id: format!("switchSpace|{id}"),
                title: format!("Switch to {name}"),
                icon: "person.crop.circle".into(),
                hint: if macos {
                    (i < 9).then(|| format!("⌃{}", i + 1))
                } else {
                    hints.remove(&format!("switchSpace|#{}", i + 1))
                },
                keywords: vec![name, "profile".into()],
            });
        }
    }
    out
}

fn word_slices(lower: &str) -> Vec<&str> {
    lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect()
}

fn is_subsequence(needle: &str, haystack: &str) -> bool {
    let mut wanted = needle.chars().peekable();
    for c in haystack.chars() {
        if wanted.peek() == Some(&c) {
            wanted.next();
            if wanted.peek().is_none() {
                return true;
            }
        }
    }
    wanted.peek().is_none()
}

fn fuzzy_score_prepped(q: &str, q_tokens: &[(&str, i64)], text: &str) -> i64 {
    if q.is_empty() {
        return 0;
    }
    let t = text.to_lowercase();
    if t == q {
        return 1000;
    }
    let tw = word_slices(&t);
    let mut score: i64 = if t.starts_with(q) { 200 } else { 0 };
    let mut compact: Option<String> = None;
    for &(token, len) in q_tokens {
        if let Some(i) = tw.iter().position(|w| w.starts_with(token)) {
            score += 60 + len * 4 - i as i64 * 2;
        } else if len >= 3 && t.contains(token) {
            score += 25 + len;
        } else if len >= 2 {
            let c = compact
                .get_or_insert_with(|| t.chars().filter(|c| c.is_ascii_alphanumeric()).collect());
            if is_subsequence(token, c) {
                score += 8;
            } else {
                return 0;
            }
        } else {
            return 0;
        }
    }
    score - tw.len() as i64
}

/// An action that matched, how well, and whether a name of it is what was typed.
#[derive(Clone, Debug, PartialEq)]
pub struct ActionMatch {
    pub action: BarAction,
    pub score: i64,
    pub exact: bool,
}

/// The best `limit` actions for the query (matchActions): a keyword scores a little under the title.
pub fn match_actions(query: &str, actions: &[BarAction], limit: usize) -> Vec<ActionMatch> {
    let q = query
        .trim()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if q.chars().count() < 2 {
        return Vec::new();
    }
    let q_tokens: Vec<(&str, i64)> = word_slices(&q)
        .into_iter()
        .map(|w| (w, w.chars().count() as i64))
        .collect();
    let mut out: Vec<ActionMatch> = actions
        .iter()
        .filter_map(|action| {
            let names = std::iter::once(&action.title).chain(&action.keywords);
            let mut exact = false;
            let mut best = 0i64;
            for (i, n) in names.enumerate() {
                let s = fuzzy_score_prepped(&q, &q_tokens, n);
                if s == 1000 {
                    exact = true;
                }
                let adjusted = s - if i > 0 { 5 } else { 0 };
                if adjusted > best {
                    best = adjusted;
                }
            }
            (best > 0).then(|| ActionMatch {
                action: action.clone(),
                score: best,
                exact,
            })
        })
        .collect();
    out.sort_by_key(|m| std::cmp::Reverse(m.score));
    out.truncate(limit);
    out
}

/// The actions the bar shows for the query (suggest.ts): the three best, kept when named exactly or scoring 50 or
/// more. The first leads the rows when it's named exactly; the rest (two at most) follow the search row.
pub fn shown_actions(query: &str, actions: &[BarAction]) -> (Option<BarAction>, Vec<BarAction>) {
    let matches: Vec<ActionMatch> = match_actions(query, actions, 3)
        .into_iter()
        .filter(|m| m.exact || m.score >= 50)
        .collect();
    let lead = matches
        .first()
        .filter(|m| m.exact)
        .map(|m| m.action.clone());
    let after = matches
        .into_iter()
        .map(|m| m.action)
        .filter(|a| lead.as_ref() != Some(a))
        .take(2)
        .collect();
    (lead, after)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bay_state::store::{CreateWindow, NewTab, resolve_typed};

    fn browser(url: &str) -> (Browser, String) {
        let mut b = Browser::new(resolve_typed, crate::clock::now_ms);
        let w = b.create_window(CreateWindow::default());
        b.new_tab(
            &w,
            NewTab {
                url: Some(url.into()),
                ..Default::default()
            },
        );
        (b, w)
    }

    #[test]
    fn keycaps_preserve_named_keys_and_literal_plus() {
        assert_eq!(keycap_tokens("⇧⌘C"), ["⇧", "⌘", "C"]);
        assert_eq!(keycap_tokens("Ctrl+Shift+C"), ["Ctrl", "Shift", "C"]);
        assert_eq!(keycap_tokens("Alt+Enter"), ["Alt", "↵"]);
        assert_eq!(keycap_tokens("⌘+"), ["⌘", "+"]);
        assert_eq!(keycap_tokens("Ctrl++"), ["Ctrl", "+"]);
        assert_eq!(keycap_tokens("⌥F12"), ["⌥", "F12"]);
        assert_eq!(
            keycap_tokens("Ctrl+Shift+Backspace"),
            ["Ctrl", "Shift", "Backspace"]
        );
        assert_eq!(keycap_tokens("Up+Down+Left+Right"), ["↑", "↓", "←", "→"]);
        assert_eq!(keycap_tokens("⇧↩"), ["⇧", "↩"]);
        assert_eq!(keycap_tokens("Tab"), ["Tab"]);
        assert_eq!(keycap_tokens("Esc"), ["Esc"]);
        assert!(keycap_tokens("").is_empty());
    }

    #[test]
    fn action_hints_follow_native_bindings_and_overrides() {
        let (mut b, _) = browser("https://example.com");
        let desktop = shortcut_hints(&b, false);
        assert_eq!(desktop["showHistory"], "Ctrl+H");
        assert_eq!(desktop["downloads"], "Ctrl+J");
        assert_eq!(desktop["manageBookmarks"], "Ctrl+Shift+O");
        assert_eq!(desktop["switchSpace|#2"], "Alt+2");
        assert_eq!(desktop["nextTab"], "Ctrl+PageDown");
        assert!(!desktop.contains_key("togglePinRow"));
        assert_eq!(shortcut_hints(&b, true)["showHistory"], "⌘Y");
        b.settings.set(
            "shortcuts",
            serde_json::json!({"showHistory":["y","command","shift"],"downloads":[""]}),
        );
        for (macos, expected) in [(false, "Ctrl+Shift+Y"), (true, "⇧⌘Y")] {
            let hints = shortcut_hints(&b, macos);
            assert_eq!(hints["showHistory"], expected);
            assert!(!hints.contains_key("downloads"));
        }
    }

    #[test]
    fn a_site_offers_clear_cookies_and_an_empty_tab_does_not() {
        let (b, w) = browser("https://example.com/a");
        let actions = bar_actions(&b, &w, false, |_| true);
        let (lead, after) = shown_actions("clear cookies", &actions);
        assert_eq!(lead.map(|a| a.id), Some("clearCookiesAndCache".into()));
        assert!(after.iter().all(|a| a.id != "clearCookiesAndCache"));
        let (b, w) = browser("");
        let actions = bar_actions(&b, &w, false, |_| true);
        assert!(actions.iter().all(|a| a.id != "clearCookiesAndCache"));
        assert!(actions.iter().any(|a| a.id == "pinExtensions"));
    }

    #[test]
    fn only_reachable_tab_jumps_are_offered() {
        let (mut b, w) = browser("https://example.com");
        let jumps = |b: &Browser| {
            bar_actions(b, &w, false, |c| matches!(c, "tabBack" | "tabForward"))
                .into_iter()
                .map(|a| a.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(jumps(&b), ["tabBack"]);
        assert!(b.jump_tab(&w, false));
        assert_eq!(jumps(&b), ["tabForward"]);
    }

    #[test]
    fn an_exact_action_leaves_room_for_two_followers() {
        for query in ["pin", "profile"] {
            let actions = (0..3)
                .map(|i| BarAction {
                    id: i.to_string(),
                    title: format!("{query} {i}"),
                    keywords: vec![query.into()],
                    hint: None,
                    icon: String::new(),
                })
                .collect::<Vec<_>>();
            let (lead, after) = shown_actions(query, &actions);
            assert_eq!(lead, Some(actions[0].clone()));
            assert_eq!(after, actions[1..]);
        }
    }

    #[test]
    fn help_is_found_by_typing_it() {
        let (b, w) = browser("");
        let actions = bar_actions(&b, &w, false, |_| true);
        for (typed, id) in [
            ("report a problem", "sendFeedback"),
            ("set up bay", "showOnboarding"),
            ("changelog", "changelog"),
            ("keyboard shortcuts", "keyboardShortcuts"),
            ("settings", "openSettings"),
        ] {
            let (lead, _) = shown_actions(typed, &actions);
            assert_eq!(lead.map(|a| a.id), Some(id.into()), "{typed}");
        }
    }

    #[test]
    fn lists_only_what_runs_and_names_arguments() {
        let (b, w) = browser("https://example.com");
        let actions = bar_actions(&b, &w, false, |c| c == "setAppearance");
        let ids: Vec<&str> = actions.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "setAppearance|dark",
                "setAppearance|light",
                "setAppearance|auto"
            ]
        );
        let (_, after) = shown_actions("dark mode", &actions);
        assert!(after.is_empty());
        let (lead, _) = shown_actions("dark mode", &actions);
        assert_eq!(lead.map(|a| a.title), Some("Dark Appearance".into()));
        assert!(shown_actions("d", &actions).0.is_none());
    }
}
