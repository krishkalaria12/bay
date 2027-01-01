//! Where Settings' rows live: the eight sections its sidebar lists, and the pages their rows open.

use super::entries::{Need, Setting};

/// A section in the sidebar, or a page opened from one: its id, its title and the words a search finds it by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Page {
    pub id: &'static str,
    pub title: &'static str,
    /// What else it's found by, with what it used to be called.
    pub words: &'static str,
    /// The section it opens from (None: it is one).
    within: Option<&'static str>,
    pub need: Option<Need>,
}

/// A section's symbol and colour in the sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub icon: &'static str,
    pub color: &'static str,
}

const fn section(id: &'static str, title: &'static str, words: &'static str) -> Page {
    Page {
        id,
        title,
        words,
        within: None,
        need: None,
    }
}

const fn page(
    within: &'static str,
    id: &'static str,
    title: &'static str,
    words: &'static str,
) -> Page {
    Page {
        id,
        title,
        words,
        within: Some(within),
        need: None,
    }
}

/// A page of a sync that's on.
const fn synced(id: &'static str, title: &'static str, words: &'static str) -> Page {
    Page {
        need: Some(Need::Sync),
        ..page("spaces", id, title, words)
    }
}

/// The sidebar's sections, in its order.
pub const SECTIONS: [Page; 8] = [
    section(
        "general",
        "General",
        "default browser updates downloads quit login import",
    ),
    section(
        "appearance",
        "Appearance",
        "theme dark light icon density window",
    ),
    section(
        "tabs",
        "Tabs & Windows",
        "layout sidebar toolbar address bar new tab",
    ),
    section(
        "search",
        "Search & Shortcuts",
        "engine google suggestions keyboard keys command bar",
    ),
    section(
        "spaces",
        "Spaces & Sync",
        "profiles theme color pins icloud devices recovery",
    ),
    section(
        "privacy",
        "Privacy & Passwords",
        "security cookies tracking permissions clear data ads autofill",
    ),
    section(
        "apps",
        "Extensions & Apps",
        "plugins calendar boosts terminal bay command coding agents",
    ),
    section(
        "advanced",
        "Advanced",
        "developer engines webkit chromium safari",
    ),
];

/// The pages the sections' rows open.
pub const PAGES: [Page; 21] = [
    page(
        "general",
        "askBefore",
        "Ask before",
        "warn warnings confirm quitting closing moving",
    ),
    page(
        "tabs",
        "previews",
        "Previews",
        "hover folders groups gmail github calendar",
    ),
    page(
        "tabs",
        "links",
        "Links and Little Bay",
        "small window other apps peek rules air traffic control",
    ),
    page(
        "tabs",
        "cleanUp",
        "Clean up",
        "tidy archive inactive close unused tabs awake sleep",
    ),
    page(
        "search",
        "searchEngine",
        "Search engine",
        "default google duckduckgo bing kagi ecosia brave custom",
    ),
    page(
        "search",
        "siteShortcuts",
        "Site shortcuts",
        "bangs site search tab custom",
    ),
    page(
        "search",
        "shortcuts",
        "Keyboard shortcuts",
        "keys hotkeys remap",
    ),
    synced(
        "syncContents",
        "What syncs",
        "bookmarks history passwords tabs",
    ),
    synced(
        "syncDevices",
        "Devices",
        "mac phone iphone android connect relay",
    ),
    page(
        "spaces",
        "liveFolders",
        "Live folders",
        "github gitlab pull requests notion documents refresh",
    ),
    page(
        "privacy",
        "passwords",
        "Passwords",
        "logins keychain manager",
    ),
    page(
        "privacy",
        "autofill",
        "Addresses and cards",
        "autofill credit payment names email phone forms",
    ),
    page(
        "privacy",
        "filters",
        "Lists and filters",
        "content blocking adblock easylist custom rules",
    ),
    page(
        "privacy",
        "sitePermissions",
        "Site permissions",
        "camera microphone location pop-ups notifications zoom",
    ),
    page(
        "privacy",
        "appLinks",
        "Apps allowed to open links",
        "external always allow",
    ),
    page(
        "apps",
        "extensions",
        "Extensions",
        "chrome web store add install",
    ),
    page(
        "apps",
        "plugins",
        "Plugins",
        "plugin mod add install script manifest commands toolbar sidebar view themes",
    ),
    page("apps", "calendar", "Calendar", "meetings events alerts"),
    page(
        "apps",
        "codingAgents",
        "Coding agents",
        "mcp model context protocol claude code codex cursor vscode agent ai",
    ),
    page(
        "advanced",
        "siteRules",
        "Site rules",
        "engine webkit chromium safari website per site always open",
    ),
    page(
        "advanced",
        "streaming",
        "Streaming sites",
        "engine webkit safari mubi netflix disney prime video hulu max spotify apple tv drm protected media fairplay widevine",
    ),
];

impl Page {
    pub fn all() -> impl Iterator<Item = Self> {
        SECTIONS.into_iter().chain(PAGES)
    }

    /// The page a link names: one by its id, the section that took a former one in, or General.
    pub fn of(id: &str) -> Self {
        let id = match id {
            "sync" => "spaces",
            "engines" | "widevine" => "advanced",
            id => id,
        };
        Self::all()
            .find(|page| page.id == id)
            .unwrap_or(SECTIONS[0])
    }

    pub const fn is_section(self) -> bool {
        self.within.is_none()
    }

    /// The section it opens from, or itself.
    pub fn section(self) -> Self {
        self.within.map_or(self, Self::of)
    }

    pub fn look(self) -> Look {
        let (icon, color) = match self.section().id {
            "appearance" => ("circle.lefthalf.filled", "#5E5CE6"),
            "tabs" => ("sidebar.left", "#30B0C7"),
            "search" => ("magnifyingglass", "#0A84FF"),
            "spaces" => ("square.stack.fill", "#AF52DE"),
            "privacy" => ("hand.raised.fill", "#0A84FF"),
            "apps" => ("puzzlepiece.extension.fill", "#FF9F0A"),
            "advanced" => ("slider.horizontal.3", "#636366"),
            _ => ("gearshape.fill", "#8E8E93"),
        };
        Look { icon, color }
    }

    pub fn display_title(self) -> &'static str {
        crate::desktop_text::label(match self.id {
            "general" => "settings.page.general",
            "appearance" => "settings.appearance",
            "tabs" => "desktop.tabs",
            "search" => "desktop.search",
            "spaces" => "desktop.spaces",
            "privacy" => "desktop.privacy",
            "apps" => "desktop.apps",
            "advanced" => "desktop.advanced",
            "passwords" => "settings.page.passwords",
            "searchEngine" => "settings.searchEngine",
            _ => return self.title,
        })
    }

    /// The localized parent section shown in search results.
    pub fn under(self) -> Option<&'static str> {
        self.within.map(|section| Self::of(section).display_title())
    }
}

/// Where a former pane's rows start in the section that took them in: a link to it goes there.
pub fn moved(pane: &str) -> Option<Setting> {
    match pane {
        "sync" => Some(Setting::SyncFolder),
        "engines" => Some(Setting::EngineMode),
        "widevine" => Some(Setting::Widevine),
        _ => None,
    }
}
