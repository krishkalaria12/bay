//! The settings window's panes and its way between them (components/settings/SettingsWindow.tsx, windows.ts
//! useSettingsNav): the sidebar's sections, the search over them and their settings, and Back and Forward.

mod entries;

pub use entries::{Need, Only, Setting};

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

/// What a search leads to: one setting, or a whole pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    Setting(Setting),
    Pane(PaneItem),
}

/// A handful at most: typing much of the alphabet shouldn't list half the settings.
const MAX_SETTINGS: usize = 6;
const MAX_FOUND: usize = 9;

fn words_of(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !(c.is_alphanumeric() || matches!(c, '⌘' | '⌥' | '⇧')))
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

/// How well something named `title`, also found by `words`, answers `terms`, best first; none when it doesn't have each
/// of them at the start of a word.
fn rank(terms: &[String], title: &str, words: &str) -> Option<Rank> {
    let has = |words: &[String]| {
        terms
            .iter()
            .all(|term| words.iter().any(|word| word.starts_with(term.as_str())))
    };
    let mut all = words_of(title);
    if all == terms {
        return Some(Rank::Is);
    }
    if has(&all) {
        let first = all.first().is_some_and(|word| word.starts_with(&terms[0]));
        return Some(if first { Rank::Starts } else { Rank::Named });
    }
    all.extend(words_of(words));
    has(&all).then_some(Rank::About)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    /// It's its title.
    Is,
    /// Its title starts with it.
    Starts,
    /// Its title has it.
    Named,
    /// It's about it.
    About,
}

impl Rank {
    /// Which of the three runs of results it's in: exactly that, named so, about it.
    const fn run(self) -> u8 {
        match self {
            Self::Is => 0,
            Self::Starts | Self::Named => 1,
            Self::About => 2,
        }
    }
}

/// What `query` finds, best first: what's called exactly that, then what it's in the name of, then what's about it, each
/// time settings before panes. Only what `offered` lets through, as a pane or setting that isn't there can't be gone to. One letter finds
/// panes alone.
pub fn find(query: &str, offered: impl Fn(Found) -> bool) -> Vec<Found> {
    let terms = words_of(query);
    if terms.is_empty() {
        return Vec::new();
    }
    let mut settings: Vec<(Rank, Setting)> = if query.trim().chars().count() < 2 {
        Vec::new()
    } else {
        Setting::ALL
            .iter()
            .filter(|setting| offered(Found::Setting(**setting)))
            .filter_map(|&setting| Some((rank(&terms, setting.title(), setting.words())?, setting)))
            .collect()
    };
    settings.sort_by_key(|(rank, _)| *rank);
    settings.truncate(MAX_SETTINGS);
    let mut found: Vec<((u8, bool, Rank), Found)> = settings
        .into_iter()
        .map(|(rank, setting)| ((rank.run(), false, rank), Found::Setting(setting)))
        .collect();
    found.extend(
        SECTIONS
            .iter()
            .flat_map(|section| section.iter())
            .filter(|pane| offered(Found::Pane(**pane)))
            .filter_map(|&pane| {
                let rank = rank(&terms, pane.title, pane.words)?;
                Some(((rank.run(), true, rank), Found::Pane(pane)))
            }),
    );
    found.sort_by_key(|(order, _)| *order);
    found.truncate(MAX_FOUND);
    found.into_iter().map(|(_, found)| found).collect()
}
