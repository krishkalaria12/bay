//! The settings window's panes and its way between them (components/settings/SettingsWindow.tsx, windows.ts
//! useSettingsNav): the sidebar's sections, the search over them, and Back and Forward.

/// A pane in the sidebar: its id, title, symbol, colour and the words a search finds it by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaneItem {
    pub id: &'static str,
    pub title: &'static str,
    pub icon: &'static str,
    pub color: &'static str,
    pub words: &'static str,
}

const fn item(
    id: &'static str,
    title: &'static str,
    icon: &'static str,
    color: &'static str,
    words: &'static str,
) -> PaneItem {
    PaneItem {
        id,
        title,
        icon,
        color,
        words,
    }
}

/// The sidebar's two sections (SECTIONS).
pub const SECTIONS: [&[PaneItem]; 2] = [
    &[
        item(
            "general",
            "General",
            "gearshape.fill",
            "#8E8E93",
            "default browser updates downloads quit login import",
        ),
        item(
            "search",
            "Search",
            "magnifyingglass",
            "#0A84FF",
            "engine google suggestions",
        ),
        item(
            "appearance",
            "Appearance",
            "circle.lefthalf.filled",
            "#5E5CE6",
            "theme dark light icon sidebar toolbar",
        ),
        item(
            "tabs",
            "Tabs",
            "sidebar.left",
            "#30B0C7",
            "clean up archive new tab",
        ),
        item(
            "sync",
            "Sync",
            "arrow.triangle.2.circlepath",
            "#34C759",
            "icloud devices recovery",
        ),
        item(
            "shortcuts",
            "Shortcuts",
            "command",
            "#8E8E93",
            "keyboard keys",
        ),
    ],
    &[
        item(
            "spaces",
            "Spaces",
            "square.stack.fill",
            "#AF52DE",
            "profiles theme color pins",
        ),
        item(
            "liveFolders",
            "Live Folders",
            "dot.radiowaves.left.and.right",
            "#FF9F0A",
            "github pull requests notion documents",
        ),
        item(
            "links",
            "Links",
            "macwindow.on.rectangle",
            "#64D2FF",
            "little bay small window other apps",
        ),
        item(
            "engines",
            "Engines",
            "safari.fill",
            "#0A84FF",
            "engine webkit chromium safari netflix streaming drm protected video protected media",
        ),
        item(
            "passwords",
            "Passwords",
            "key.fill",
            "#8E8E93",
            "passkeys logins",
        ),
        item(
            "autofill",
            "Autofill",
            "creditcard.fill",
            "#30D158",
            "addresses cards payment",
        ),
        item(
            "privacy",
            "Privacy",
            "hand.raised.fill",
            "#0A84FF",
            "security cookies tracking permissions clear data ads",
        ),
        item(
            "extensions",
            "Extensions",
            "puzzlepiece.extension.fill",
            "#BF5AF2",
            "chrome web store",
        ),
        item(
            "plugins",
            "Plugins",
            "puzzlepiece.fill",
            "#FF9F0A",
            "plugin script manifest commands toolbar sidebar themes",
        ),
        item(
            "calendar",
            "Calendar",
            "calendar",
            "#FF453A",
            "meetings events",
        ),
        item(
            "advanced",
            "Advanced",
            "slider.horizontal.3",
            "#636366",
            "developer diagnostics",
        ),
    ],
];

/// The pane's item; General for one the sidebar doesn't have.
pub fn item_of(pane: &str) -> PaneItem {
    SECTIONS
        .iter()
        .flat_map(|s| s.iter())
        .find(|i| i.id == pane)
        .copied()
        .unwrap_or(SECTIONS[0][0])
}

/// The panes a search names (by title or words), in the sidebar's order; every section without one.
pub fn search(query: &str) -> Vec<Vec<PaneItem>> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return SECTIONS.iter().map(|s| s.to_vec()).collect();
    }
    vec![
        SECTIONS
            .iter()
            .flat_map(|s| s.iter())
            .filter(|i| i.title.to_lowercase().contains(&q) || i.words.contains(q.as_str()))
            .copied()
            .collect(),
    ]
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Place {
    pane: String,
    space_id: Option<String>,
}

/// Where the window is, and the panes before and after it (useSettingsNav).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Nav {
    pub pane: String,
    pub space_id: Option<String>,
    back: Vec<Place>,
    forward: Vec<Place>,
}

impl Default for Nav {
    fn default() -> Self {
        Self {
            pane: "general".to_owned(),
            space_id: None,
            back: Vec::new(),
            forward: Vec::new(),
        }
    }
}

const MAX_BACK: usize = 30;

impl Nav {
    /// To a pane (a space's, for Spaces, Passwords and Autofill): the one left goes on Back, Forward empties.
    pub fn go(&mut self, pane: &str, space_id: Option<&str>) {
        let pane = item_of(pane).id;
        if self.pane == pane && self.space_id.as_deref() == space_id {
            return;
        }
        self.back.push(Place {
            pane: std::mem::replace(&mut self.pane, pane.to_owned()),
            space_id: std::mem::replace(&mut self.space_id, space_id.map(str::to_owned)),
        });
        if self.back.len() > MAX_BACK {
            self.back.remove(0);
        }
        self.forward.clear();
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    pub fn go_back(&mut self) {
        if let Some(prev) = self.back.pop() {
            let here = Place {
                pane: std::mem::replace(&mut self.pane, prev.pane),
                space_id: std::mem::replace(&mut self.space_id, prev.space_id),
            };
            self.forward.insert(0, here);
        }
    }

    pub fn go_forward(&mut self) {
        if !self.forward.is_empty() {
            let next = self.forward.remove(0);
            let here = Place {
                pane: std::mem::replace(&mut self.pane, next.pane),
                space_id: std::mem::replace(&mut self.space_id, next.space_id),
            };
            self.back.push(here);
        }
    }
}

/// A setting the sidebar's search can find (definitions.ts SETTINGS): its id, pane, title and the words it's found
/// by. Generated from the React Native app's table (apps/browser/scripts/settings-index.mjs).
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingEntry {
    pub id: String,
    pub pane: String,
    pub title: String,
    #[serde(default)]
    pub words: String,
    #[serde(default)]
    pub top_tabs_title: Option<String>,
}

/// Every setting the search knows.
pub fn settings() -> &'static [SettingEntry] {
    static SETTINGS: std::sync::OnceLock<Vec<SettingEntry>> = std::sync::OnceLock::new();
    SETTINGS.get_or_init(|| {
        let mut settings =
            serde_json::from_str::<Vec<SettingEntry>>(include_str!("settings_index.json"))
                .unwrap_or_default();
        // This host sends usage only until crash collection is ported.
        if let Some(entry) = settings
            .iter_mut()
            .find(|entry| entry.id == "privacy.diagnostics")
        {
            entry.title = "Usage reports".to_owned();
        }
        settings
    })
}

/// A handful at most: typing much of the alphabet shouldn't list half the settings.
const MAX_RESULTS: usize = 6;

fn words_of(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !(c.is_alphanumeric() || matches!(c, '⌘' | '⌥' | '⇧')))
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The settings whose words start with each of the query's (findSettings): titles that start with it first, then
/// titles that have it, then the rest.
pub fn find_settings(query: &str) -> Vec<&'static SettingEntry> {
    if query.trim().chars().count() < 2 {
        return Vec::new();
    }
    let terms = words_of(query);
    if terms.is_empty() {
        return Vec::new();
    }
    let has = |words: &[String]| {
        terms
            .iter()
            .all(|t| words.iter().any(|w| w.starts_with(t.as_str())))
    };
    let mut scored: Vec<(u8, &'static SettingEntry)> = settings()
        .iter()
        .filter_map(|entry| {
            let title = words_of(&entry.title);
            let mut all = title.clone();
            all.extend(words_of(&entry.words));
            if !has(&all) {
                return None;
            }
            let score = if title
                .first()
                .is_some_and(|w| w.starts_with(terms[0].as_str()))
            {
                0
            } else if has(&title) {
                1
            } else {
                2
            };
            Some((score, entry))
        })
        .collect();
    scored.sort_by_key(|(score, _)| *score);
    scored
        .into_iter()
        .take(MAX_RESULTS)
        .map(|(_, e)| e)
        .collect()
}

/// The order with `id` moved to `at`, a place between rows counted before the move (Settings › Spaces' drag).
pub fn reordered(ids: &[String], id: &str, at: usize) -> Vec<String> {
    let Some(from) = ids.iter().position(|x| x == id) else {
        return ids.to_vec();
    };
    let mut order = ids.to_vec();
    let moved = order.remove(from);
    let at = if at > from { at - 1 } else { at }.min(order.len());
    order.insert(at, moved);
    order
}
