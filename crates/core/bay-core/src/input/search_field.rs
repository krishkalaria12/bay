//! The phone's search field over the browser store: the rows for typed text,
//! with the site the text names ("Search IMDb") and bangs first, and the rows inside a site's chip.

use std::collections::{HashMap, HashSet};

use super::address::engine_for;
use super::bangs::{bang_named, current_bangs, find_bang};
use super::engines::{SearchEngine, built_in_engines, search_url};
use super::site_search::{
    SearchScope, bang_scope, find_scope, is_on_site, offered_scope, scope_for_host,
    scoped_search_url,
};
use super::suggest::{
    BookmarkPlace, SuggestArchived, SuggestBookmark, SuggestEngine, SuggestHistory, SuggestOptions,
    SuggestTab, Suggestion, SuggestionResult, SuggestionSource, build_suggestions,
    dedupe_suggestions,
};
use super::suggest_privacy::may_send_for_suggestions;
use super::url::host_of;
use crate::js;
use crate::store::bookmarks::{BOOKMARKS_ROOT, bookmark_links};
use crate::store::handle::BrowserStore;
use crate::store::types::{BookmarkNode, BrowserData, PinKind};

/// How many rows the search card shows.
const LIMIT: usize = 8;
/// Of those, how many this phone's own rows may take while the engine's suggestions can still arrive. The rest wait
/// for them, so a late answer adds rows at the end and moves none.
const LOCAL_ROWS: usize = 5;
/// Open tabs shown before pages, while there are pages to show.
const TABS_AHEAD: usize = 2;
/// How many rows are ranked before they are put in the card's order: more than it shows, so that a matching tab far
/// down still comes up.
const RANKED: u32 = 32;
/// Recent pages shown before anything is typed.
const RECENT: usize = 4;
/// Pages of the site shown inside its chip, before its own results.
const SITE_PAGES: usize = 2;

/// Bay's engines and the custom one, for naming a site.
fn engines(data: &BrowserData) -> Vec<SearchEngine> {
    let mut engines = built_in_engines();
    let chosen = engine_for(
        &data.preferences.search_engine_id,
        data.preferences.custom_search_url.as_deref(),
    );
    if chosen.custom {
        engines.push(chosen);
    }
    engines
}

/// The hosts of the space's history, for naming a site Bay has no search for.
fn history_hosts(data: &BrowserData) -> Vec<String> {
    let space = &data.active_space_id;
    let mut seen = HashSet::new();
    data.history
        .iter()
        .filter(|entry| &entry.space_id == space)
        .map(|entry| host_of(&entry.url))
        .filter(|host| !host.is_empty() && seen.insert(host.clone()))
        .collect()
}

/// The spaces, the one showing first: a bookmark saved in more than one shows where it is in the space showing.
fn spaces_showing_first(data: &BrowserData) -> Vec<&str> {
    let active = data.active_space_id.as_str();
    std::iter::once(active)
        .chain(
            data.spaces
                .iter()
                .map(|space| space.id.as_str())
                .filter(|id| *id != active),
        )
        .collect()
}

/// Where each bookmarked address is saved, in any space.
fn bookmark_places(data: &BrowserData) -> HashMap<String, BookmarkPlace> {
    let mut places = HashMap::new();
    for space_id in spaces_showing_first(data) {
        let Some(tree) = data.bookmarks.get(space_id) else {
            continue;
        };
        for node in tree.values() {
            let BookmarkNode::Url { url, parent_id, .. } = node else {
                continue;
            };
            let folder = match tree.get(parent_id) {
                Some(BookmarkNode::Folder { title, .. }) if parent_id != BOOKMARKS_ROOT => {
                    title.clone()
                }
                _ => String::new(),
            };
            places.entry(url.clone()).or_insert_with(|| BookmarkPlace {
                space_id: space_id.to_owned(),
                folder,
            });
        }
    }
    places
}

/// Each page row that is a bookmark says where it's saved.
fn with_places(
    mut items: Vec<Suggestion>,
    places: &HashMap<String, BookmarkPlace>,
) -> Vec<Suggestion> {
    for item in &mut items {
        if let Suggestion::Page { url, location, .. } = item {
            *location = places.get(url.as_str()).cloned();
        }
    }
    items
}

fn on_host(url: &str, host: &str) -> bool {
    is_on_site(&host_of(url), host)
}

/// The space's tabs, history, bookmarks and archived tabs, as the ranking reads them; only those on `host`, if given.
fn source(data: &BrowserData, host: Option<&str>) -> SuggestionSource {
    let space = &data.active_space_id;
    let keep = |url: &str| host.is_none_or(|host| on_host(url, host));
    let history = data
        .history
        .iter()
        .filter(|entry| &entry.space_id == space && keep(&entry.url))
        .map(|entry| SuggestHistory {
            url: entry.url.clone(),
            title: entry.title.clone(),
            favicon: entry.favicon.clone(),
            visits: entry.visits as f64,
            last_visit: entry.last_visit as f64,
        })
        .collect();
    // Every space's bookmarks: a row from another space says which, and opens there.
    let mut seen = HashSet::new();
    let bookmarks = spaces_showing_first(data)
        .into_iter()
        .filter_map(|space_id| data.bookmarks.get(space_id))
        .flat_map(|tree| bookmark_links(tree, BOOKMARKS_ROOT))
        .filter(|(url, _)| keep(url) && seen.insert(url.clone()))
        .map(|(url, title)| SuggestBookmark {
            url,
            title,
            favicon: None,
        })
        .collect();
    SuggestionSource {
        tabs: data
            .tabs
            .iter()
            .filter(|tab| !tab.url.is_empty() && keep(&tab.url))
            .map(|tab| SuggestTab {
                id: tab.id.clone(),
                url: tab.url.clone(),
                title: tab.title.clone(),
                favicon: tab.favicon.clone(),
                custom_title: None,
                pinned_url: None,
                last_active_at: None,
            })
            .collect(),
        history,
        bookmarks,
        cleaned: data
            .archive
            .iter()
            .filter(|tab| &tab.tab.space_id == space && keep(&tab.tab.url))
            .map(|tab| SuggestArchived {
                id: tab.tab.id.clone(),
                url: tab.tab.url.clone(),
                title: tab.tab.title.clone(),
                favicon: tab.tab.favicon.clone(),
                closed_at: tab.closed_at as f64,
            })
            .collect(),
    }
}

fn recent_page(url: &str, title: &str) -> Suggestion {
    Suggestion::Page {
        url: url.to_owned(),
        title: title.to_owned(),
        favicon: None,
        tab_id: None,
        cleaned_id: None,
        bookmarked: false,
        visited: true,
        location: None,
    }
}

/// The phone's order: the best match and the search, then open tabs, the pinned ones first, then history, bookmarks
/// and archived tabs. Each keeps its rank within its group.
fn in_card_order(ranked: Vec<Suggestion>, pinned: &HashSet<&str>, room: usize) -> Vec<Suggestion> {
    let mut items = Vec::new();
    let mut tabs = Vec::new();
    let mut pages = Vec::new();
    for (at, row) in ranked.into_iter().enumerate() {
        match &row {
            Suggestion::Page {
                tab_id: Some(id), ..
            } if at > 0 => tabs.push((!pinned.contains(id.as_str()), row)),
            Suggestion::Page { .. } if at > 0 => pages.push(row),
            _ => items.push(row),
        }
    }
    tabs.sort_by_key(|(loose, _)| *loose);
    let left = room.saturating_sub(items.len());
    let ahead = left.saturating_sub(pages.len()).max(TABS_AHEAD);
    items.extend(tabs.into_iter().take(ahead).map(|(_, row)| row));
    items.extend(pages);
    items.truncate(room);
    items
}

/// The engine's suggestions after the phone's own rows, as far as the card has room.
fn add_engine_rows(
    items: &mut Vec<Suggestion>,
    remote: &[String],
    query: &str,
    engine: &SearchEngine,
) {
    let typed = js::trim(query);
    let words = js::trim(typed.strip_prefix('?').unwrap_or(typed));
    let known: HashSet<String> = items
        .iter()
        .filter_map(|item| match item {
            Suggestion::Search { query, .. } => Some(query.to_lowercase()),
            _ => None,
        })
        .collect();
    let room = LIMIT.saturating_sub(items.len());
    items.extend(
        dedupe_suggestions(remote, words)
            .into_iter()
            .filter(|words| !known.contains(&js::trim(words).to_lowercase()))
            .take(room)
            .map(|words| Suggestion::Search {
                url: search_url(&engine.url, &words),
                query: words,
                engine: engine.name.clone(),
                suggested: true,
            }),
    );
}

/// Never surface a private tab in ordinary search, or vice versa. A private field does not
/// suggest a profile's saved visits, archived tabs or bookmarks.
fn search_data(store: &BrowserStore, privately: bool) -> BrowserData {
    let mut data = store.snapshot();
    if privately {
        data.active_tab_id = data.private.active.take().unwrap_or_default();
        data.tabs = std::mem::take(&mut data.private.tabs);
        data.history.clear();
        data.archive.clear();
        data.bookmarks.clear();
    }
    data
}

#[uniffi::export]
impl BrowserStore {
    /// The rows under the search field. Before typing: recent pages of the space showing. After: its open tabs,
    /// history, bookmarks and archived tabs, ranked, the search, the calculator, and the engine's `remote` suggestions.
    /// Nearest the field first: the best match and the search, open tabs with the pinned ones first, other pages, and
    /// last the engine's, which only ever add rows at the end.
    pub fn suggestions(
        &self,
        query: String,
        remote: Vec<String>,
        current_url: Option<String>,
        now: f64,
        privately: bool,
    ) -> SuggestionResult {
        let data = search_data(self, privately);
        let space = data.active_space_id.clone();
        if js::trim(&query).is_empty() {
            let items = data
                .history
                .iter()
                .filter(|entry| entry.space_id == space && Some(&entry.url) != current_url.as_ref())
                .take(RECENT)
                .map(|entry| recent_page(&entry.url, &entry.title))
                .collect();
            return SuggestionResult {
                items: with_places(items, &bookmark_places(&data)),
                completion: String::new(),
            };
        }
        let engine = engine_for(
            &data.preferences.search_engine_id,
            data.preferences.custom_search_url.as_deref(),
        );
        let options = SuggestOptions {
            limit: RANKED,
            remote_limit: 0,
            pages_ahead: 3,
            now,
            engine: SuggestEngine {
                name: engine.name.clone(),
                url: engine.url.clone(),
            },
            website_first: true,
            remote: Vec::new(),
            current_tab_id: Some(data.active_tab_id.clone()),
            current_url,
            calculator_enabled: true,
        };
        let pinned: HashSet<&str> = data.pin_tabs.values().map(String::as_str).collect();
        let mut source = source(&data, None);
        // Of two tabs on one page, the row goes to the pinned one.
        source
            .tabs
            .sort_by_key(|tab| !pinned.contains(tab.id.as_str()));
        let mut result = build_suggestions(&query, &source, &options);
        // The search card shows pages, searches and answers; emoji and quick-create rows are the desktop's.
        result.items.retain(|item| {
            matches!(
                item,
                Suggestion::Page { .. } | Suggestion::Search { .. } | Suggestion::Calc { .. }
            )
        });
        let asks_engine = !privately
            && data.preferences.search_suggestions
            && engine.suggest_url.is_some()
            && may_send_for_suggestions(&query);
        let room = if asks_engine { LOCAL_ROWS } else { LIMIT };
        result.items = in_card_order(result.items, &pinned, room);
        // A bang searches its site at once, first. "!yt" alone, or a site's name, offers the site's chip: first, or
        // second under the page the field is completing to, so typing a site's address still goes there.
        if let Some(found) =
            find_bang(&query, &current_bangs()).filter(|found| !found.query.is_empty())
        {
            result.items.insert(
                0,
                Suggestion::Search {
                    query: found.query,
                    url: found.url,
                    engine: found.bang.name,
                    suggested: false,
                },
            );
            result.completion = String::new();
        } else if let Some(scope) = bang_named(&query, &current_bangs())
            .map(|bang| bang_scope(&bang))
            .or_else(|| {
                let engines = engines(&data);
                offered_scope(&query, &engines, Vec::new)
                    .or_else(|| {
                        if privately {
                            None
                        } else {
                            self.sites.resolve(&space, &query, &engines, true)
                        }
                    })
                    .or_else(|| find_scope(&query, &engines, || history_hosts(&data)))
            })
        {
            let at = usize::from(!result.completion.is_empty()).min(result.items.len());
            result.items.insert(at, Suggestion::Scope { scope });
        }
        result.items.truncate(room);
        if asks_engine {
            add_engine_rows(&mut result.items, &remote, &query, &engine);
        }
        result.items = with_places(result.items, &bookmark_places(&data));
        result
    }

    /// The site that typed text names exactly ("yt", "imdb", "github.com", "!w"), for turning the field into its
    /// chip when a space or Tab follows it.
    pub fn search_scope(&self, text: String) -> Option<SearchScope> {
        if let Some(bang) = bang_named(&text, &current_bangs()) {
            return Some(bang_scope(&bang));
        }
        let data = self.snapshot();
        let engines = engines(&data);
        self.sites
            .resolve(&data.active_space_id, &text, &engines, false)
            .or_else(|| find_scope(&text, &engines, || history_hosts(&data)))
    }

    /// The rows inside a site's chip. Before typing: the space's latest pages on the site. After: the search on the
    /// site, a couple of its pages that match, then `results`, the site's own answer (`parse_scope_suggestions`).
    pub fn scoped_suggestions(
        &self,
        scope: SearchScope,
        query: String,
        results: Vec<Suggestion>,
        now: f64,
        privately: bool,
    ) -> Vec<Suggestion> {
        let data = search_data(self, privately);
        let text = js::trim(&query);
        if text.is_empty() {
            if scope.host.is_empty() {
                return Vec::new();
            }
            let mut seen = HashSet::new();
            let recent = data
                .history
                .iter()
                .filter(|entry| {
                    entry.space_id == data.active_space_id && on_host(&entry.url, &scope.host)
                })
                .filter(|entry| seen.insert(entry.url.clone()))
                .take(RECENT)
                .map(|entry| recent_page(&entry.url, &entry.title))
                .collect();
            return with_places(recent, &bookmark_places(&data));
        }
        let engine = engine_for(
            &data.preferences.search_engine_id,
            data.preferences.custom_search_url.as_deref(),
        );
        let mut items = vec![Suggestion::Search {
            query: text.to_owned(),
            url: scoped_search_url(scope.clone(), text.to_owned(), engine.url.clone()),
            engine: scope.name.clone(),
            suggested: false,
        }];
        if !scope.host.is_empty() {
            let options = SuggestOptions {
                limit: LIMIT as u32,
                remote_limit: 0,
                pages_ahead: SITE_PAGES as u32,
                now,
                engine: SuggestEngine {
                    name: engine.name,
                    url: engine.url,
                },
                website_first: true,
                remote: Vec::new(),
                current_tab_id: Some(data.active_tab_id.clone()),
                current_url: None,
                calculator_enabled: false,
            };
            let pages = build_suggestions(text, &source(&data, Some(&scope.host)), &options);
            items.extend(
                pages
                    .items
                    .into_iter()
                    .filter(|item| matches!(item, Suggestion::Page { .. }))
                    .take(SITE_PAGES),
            );
        }
        let mut seen: HashSet<String> = items
            .iter()
            .filter_map(|item| match item {
                Suggestion::Page { url, .. } | Suggestion::Search { url, .. } => Some(url.clone()),
                _ => None,
            })
            .collect();
        for result in results {
            let url = match &result {
                Suggestion::Result { url, .. } | Suggestion::Search { url, .. } => url.clone(),
                _ => continue,
            };
            if seen.insert(url) {
                items.push(result);
            }
        }
        items.truncate(LIMIT);
        with_places(items, &bookmark_places(&data))
    }

    /// The sites under the empty search field: the space's pinned sites that have a search, then the sites with one
    /// that it visits most. Each opens the site's chip.
    pub fn scope_shortcuts(&self, limit: u32) -> Vec<SearchScope> {
        let data = self.snapshot();
        let space = &data.active_space_id;
        let mut visits: Vec<(String, i64)> = Vec::new();
        for entry in data.history.iter().filter(|entry| &entry.space_id == space) {
            let host = host_of(&entry.url);
            match visits.iter_mut().find(|(known, _)| known == &host) {
                Some((_, count)) => *count += entry.visits,
                None => visits.push((host, entry.visits)),
            }
        }
        visits.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        let mut pins: Vec<_> = data
            .pinned_sites
            .iter()
            .filter(|pin| &pin.space_id == space)
            .collect();
        pins.sort_by_key(|pin| pin.kind != PinKind::Essential);
        let mut seen = HashSet::new();
        let sites = self.sites.list(space);
        pins.iter()
            .map(|pin| host_of(&pin.url))
            .chain(visits.into_iter().map(|(host, _)| host))
            .chain(sites.iter().map(|site| site.host.clone()))
            .filter_map(|host| {
                scope_for_host(&host)
                    .or_else(|| sites.iter().find(|site| site.host == host).cloned())
            })
            .filter(|scope| seen.insert(scope.host.clone()))
            .take(limit as usize)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Action;
    use crate::store::model::{PERSONAL_SPACE_ID, create_tab};

    #[test]
    fn the_search_field_ranks_the_space_showing() {
        let dir = std::env::temp_dir().join(format!("bay-search-field-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = BrowserStore::open(dir.to_string_lossy().into(), "first".into(), 1);
        let visit = |url: &str, title: &str, now: i64| Action::Visit {
            space_id: PERSONAL_SPACE_ID.into(),
            url: url.into(),
            title: title.into(),
            favicon: None,
            now,
        };
        store.dispatch(visit("https://github.com/", "GitHub", 1_000));
        store.dispatch(visit("https://docs.rs/serde", "serde - Rust", 2_000));
        store.dispatch(Action::NewTab {
            tab: create_tab("t2", 3, "https://example.com/", false, PERSONAL_SPACE_ID),
            background: true,
        });

        let recent = store.suggestions(String::new(), Vec::new(), None, 5_000.0, false);
        assert_eq!(recent.items.len(), 2);

        let typed = store.suggestions(
            "git".into(),
            vec!["github desktop".into()],
            None,
            5_000.0,
            false,
        );
        assert_eq!(typed.completion, "hub.com");
        assert!(
            matches!(&typed.items[0], Suggestion::Page { url, .. } if url == "https://github.com/")
        );
        assert!(typed.items.iter().any(|item| matches!(item, Suggestion::Search { query, suggested: true, .. } if query == "github desktop")));

        let stale = store.suggestions("git".into(), vec![], None, 225. * 86_400_000., false);
        assert!(stale.completion.is_empty());
        assert!(stale.items.iter().any(
            |item| matches!(item, Suggestion::Page { url, .. } if url == "https://github.com/")
        ));

        let math = store.suggestions("2+2".into(), Vec::new(), None, 5_000.0, false);
        assert!(matches!(&math.items[0], Suggestion::Calc { value, .. } if value == "4"));
        assert!(
            !store
                .suggestions("emoji heart".into(), Vec::new(), None, 5_000.0, false)
                .items
                .iter()
                .any(|item| matches!(item, Suggestion::Emoji { .. }))
        );
    }

    fn urls(items: &[Suggestion]) -> Vec<&str> {
        items
            .iter()
            .map(|item| match item {
                Suggestion::Page { url, .. } => url.as_str(),
                Suggestion::Search { suggested, .. } if *suggested => "engine",
                Suggestion::Search { .. } => "search",
                _ => "other",
            })
            .collect()
    }

    #[test]
    fn rows_go_from_the_best_match_to_the_engine_and_a_late_answer_moves_none() {
        let dir = std::env::temp_dir().join(format!("bay-search-order-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = BrowserStore::open(dir.to_string_lossy().into(), "first".into(), 1);
        for (at, page) in ["tides", "tide-pools", "tide-tables"].iter().enumerate() {
            store.dispatch(Action::Visit {
                space_id: PERSONAL_SPACE_ID.into(),
                url: format!("https://sea.example/{page}"),
                title: format!("Tide {page}"),
                favicon: None,
                now: 1_000 + at as i64,
            });
        }
        for (id, url) in [
            ("loose", "https://news.example/tide"),
            ("other", "https://maps.example/tide"),
            ("pinned", "https://harbour.example/tide"),
        ] {
            store.dispatch(Action::NewTab {
                tab: create_tab(id, 3, url, false, PERSONAL_SPACE_ID),
                background: true,
            });
        }
        store.dispatch(Action::PinSite {
            pin_id: "pin".into(),
            tab_id: "pinned".into(),
            kind: PinKind::Row,
            folder_id: None,
        });
        let rows = |remote: &[&str], privately: bool| {
            let remote = remote.iter().map(|&words| words.to_owned()).collect();
            store
                .suggestions("tide".into(), remote, None, 5_000.0, privately)
                .items
        };

        let early = rows(&[], false);
        assert_eq!(early.len(), LOCAL_ROWS);
        assert_eq!(urls(&early)[1], "search");
        assert_eq!(
            urls(&early)[2..4],
            ["https://harbour.example/tide", "https://news.example/tide"]
        );
        assert!(urls(&early)[4].starts_with("https://sea.example/"));

        let words = ["Tide", "tide times", "tide pool", "tide app", "tide pods"];
        let late = rows(&words, false);
        assert_eq!(late[..early.len()], early);
        assert_eq!(urls(&late)[early.len()..], ["engine"; 3]);
        assert_eq!(late.len(), LIMIT);

        // Nothing is waited for when the engine isn't asked: this phone's rows take the card.
        assert!(!urls(&rows(&words, true)).contains(&"engine"));
        store.dispatch(Action::Preferences {
            update: crate::store::model::PreferencesUpdate {
                search_suggestions: Some(false),
                ..Default::default()
            },
        });
        let alone = rows(&words, false);
        assert!(alone.len() > LOCAL_ROWS && !urls(&alone).contains(&"engine"));
    }

    #[test]
    fn sites_and_bangs_lead_the_rows_and_a_chip_searches_its_site() {
        let dir = std::env::temp_dir().join(format!("bay-search-scope-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = BrowserStore::open(dir.to_string_lossy().into(), "first".into(), 1);
        let visit = |url: &str, title: &str, now: i64| Action::Visit {
            space_id: PERSONAL_SPACE_ID.into(),
            url: url.into(),
            title: title.into(),
            favicon: None,
            now,
        };
        store.dispatch(visit(
            "https://www.imdb.com/title/tt1/",
            "Past Lives (2023) - IMDb",
            1_000,
        ));
        store.dispatch(visit(
            "https://www.imdb.com/title/tt2/",
            "Perfect Days (2023) - IMDb",
            2_000,
        ));
        store.dispatch(visit("https://research.example/paper", "A paper", 3_000));
        store.dispatch(visit(
            "https://en.wikipedia.org/wiki/Lens",
            "Lens - Wikipedia",
            4_000,
        ));
        store.dispatch(Action::AddPin {
            site: crate::store::types::PinnedSite {
                id: "p1".into(),
                url: "https://www.youtube.com/".into(),
                title: "YouTube".into(),
                favicon: None,
                space_id: PERSONAL_SPACE_ID.into(),
                kind: PinKind::Essential,
                folder_id: None,
            },
            index: 0,
        });

        // No page of the site to complete to: the site comes first.
        let typed = store.suggestions("yo".into(), Vec::new(), None, 5_000.0, false);
        assert!(typed.completion.is_empty());
        assert!(matches!(&typed.items[0], Suggestion::Scope { scope } if scope.name == "YouTube"));
        // A visited site keeps its completion, and its chip comes second.
        let typed = store.suggestions("im".into(), Vec::new(), None, 5_000.0, false);
        assert_eq!(typed.completion, "db.com");
        assert!(matches!(&typed.items[1], Suggestion::Scope { scope } if scope.name == "IMDb"));

        let bang = store.suggestions("font !w".into(), Vec::new(), None, 5_000.0, false);
        assert!(
            matches!(&bang.items[0], Suggestion::Search { url, engine, .. }
            if engine == "Wikipedia" && url.ends_with("search=font"))
        );
        assert!(
            matches!(&store.suggestions("!yt".into(), Vec::new(), None, 5_000.0, false).items[0],
            Suggestion::Scope { scope } if scope.name == "YouTube")
        );

        assert_eq!(store.search_scope("imdb".into()).unwrap().name, "IMDb");
        assert_eq!(
            store.search_scope("research.example".into()).unwrap().host,
            "research.example"
        );
        assert!(store.search_scope("im".into()).is_none());

        let imdb = store.search_scope("imdb".into()).unwrap();
        let before =
            store.scoped_suggestions(imdb.clone(), String::new(), Vec::new(), 5_000.0, false);
        assert_eq!(before.len(), 2);
        let result = Suggestion::Result {
            title: "Perfect Days".into(),
            detail: "2023".into(),
            image: None,
            url: "https://www.imdb.com/title/tt3/".into(),
        };
        let rows =
            store.scoped_suggestions(imdb, "perfect".into(), vec![result.clone()], 5_000.0, false);
        assert!(
            matches!(&rows[0], Suggestion::Search { url, engine, .. } if engine == "IMDb" && url == "https://www.imdb.com/find/?q=perfect")
        );
        assert!(
            matches!(&rows[1], Suggestion::Page { url, .. } if url == "https://www.imdb.com/title/tt2/")
        );
        assert_eq!(rows.last(), Some(&result));

        // A bookmark in a folder of another space shows where it is, and search finds it from here.
        store.dispatch(Action::CreateSpace {
            space: store.new_space("work".into(), "Work".into()),
            blank_tab: create_tab("t9", 9, "", false, "work"),
        });
        store.dispatch(Action::AddBookmarks {
            space_id: "work".into(),
            nodes: vec![
                BookmarkNode::Folder {
                    id: "f1".into(),
                    parent_id: Some(BOOKMARKS_ROOT.into()),
                    title: "Watchlist".into(),
                    children: vec!["b1".into()],
                    added_at: 1,
                },
                BookmarkNode::Url {
                    id: "b1".into(),
                    parent_id: "f1".into(),
                    title: "Aftersun (2022) - IMDb".into(),
                    url: "https://www.imdb.com/title/tt4/".into(),
                    added_at: 2,
                },
            ],
        });
        store.dispatch(Action::SelectSpace {
            id: PERSONAL_SPACE_ID.into(),
            blank_tab: None,
        });
        let found = store.suggestions("aftersun".into(), Vec::new(), None, 5_000.0, false);
        assert!(found.items.iter().any(|item| matches!(item, Suggestion::Page { url, location: Some(place), .. }
            if url == "https://www.imdb.com/title/tt4/" && place.space_id == "work" && place.folder == "Watchlist")));

        let shortcuts: Vec<String> = store
            .scope_shortcuts(5)
            .into_iter()
            .map(|scope| scope.name)
            .collect();
        assert_eq!(shortcuts, ["YouTube", "IMDb", "Wikipedia"]);
    }
}
