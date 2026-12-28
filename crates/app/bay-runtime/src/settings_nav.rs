//! The settings window's pages and its way between them: the sidebar's sections and the pages they open, the search
//! over them and their settings, and Back and Forward.

mod entries;
mod pages;

pub use entries::{Need, Only, Setting};
pub use pages::{Look, PAGES, Page, SECTIONS, moved};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Place {
    pane: String,
    space_id: Option<String>,
}

/// Where the window is, and the pages before and after it.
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
    /// To a page (a space's, for Spaces, Passwords and Addresses and cards): the one left goes on Back, Forward empties.
    pub fn go(&mut self, pane: &str, space_id: Option<&str>) {
        let pane = Page::of(pane).id;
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

    pub fn page(&self) -> Page {
        Page::of(&self.pane)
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

/// What a search leads to: one setting, or a whole page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    Setting(Setting),
    Page(Page),
}

impl Found {
    pub fn title(self) -> &'static str {
        match self {
            Self::Setting(setting) => setting.title(),
            Self::Page(page) => page.display_title(),
        }
    }

    /// The page to show for it.
    pub fn page(self) -> Page {
        match self {
            Self::Setting(setting) => setting.page(),
            Self::Page(page) => page,
        }
    }

    const fn need(self) -> Option<Need> {
        match self {
            Self::Setting(setting) => setting.need(),
            Self::Page(page) => page.need,
        }
    }

    /// The need that keeps it from doing anything with these settings, and sync on or off.
    pub fn unmet(self, settings: &bay_state::store::Settings, syncing: bool) -> Option<Need> {
        self.need().filter(|need| !need.met(settings, syncing))
    }

    /// Which of several equally good results comes first: a setting, then a page, then a section.
    const fn breadth(self) -> u8 {
        match self {
            Self::Setting(_) => 0,
            Self::Page(page) if page.is_section() => 2,
            Self::Page(_) => 1,
        }
    }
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
/// time settings before pages before sections. Only what `offered` lets through, as one that isn't there can't be gone
/// to. One letter finds pages alone.
pub fn find(query: &str, offered: impl Fn(Found) -> bool) -> Vec<Found> {
    let terms = words_of(query);
    if terms.is_empty() {
        return Vec::new();
    }
    let ranked = |found: Found, words: &str| {
        let rank = rank(&terms, found.title(), words).or_else(|| match found {
            Found::Page(page) => rank(&terms, page.title, words),
            _ => None,
        })?;
        offered(found).then_some((rank, found))
    };
    let mut settings: Vec<(Rank, Found)> = if query.trim().chars().count() < 2 {
        Vec::new()
    } else {
        Setting::ALL
            .iter()
            .filter_map(|&setting| ranked(Found::Setting(setting), setting.words()))
            .collect()
    };
    settings.sort_by_key(|(rank, _)| *rank);
    settings.truncate(MAX_SETTINGS);
    let pages = Page::all().filter_map(|page| ranked(Found::Page(page), page.words));
    let mut found: Vec<(Rank, Found)> = settings.into_iter().chain(pages).collect();
    found.sort_by_key(|(rank, found)| (rank.run(), found.breadth(), *rank));
    found.truncate(MAX_FOUND);
    found.into_iter().map(|(_, found)| found).collect()
}
