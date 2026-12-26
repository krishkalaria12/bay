//! The phone's search field over the browser store: the rows for typed text,
//! with the site the text names ("Search IMDb") and bangs first, and the rows inside a site's chip.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use indexmap::IndexMap;

use super::address::engine_for;
use super::bangs::{bang_named, current_bangs, find_bang};
use super::engines::{SearchEngine, built_in_engines};
use super::site_search::{
    SearchScope, bang_scope, find_scope, is_on_site, offered_scope, scope_for_host,
    scoped_search_url,
};
use super::suggest::{
    BookmarkPlace, SuggestArchived, SuggestBookmark, SuggestEngine, SuggestHistory, SuggestOptions,
    SuggestTab, Suggestion, SuggestionIndex, SuggestionResult, SuggestionSource,
};
use super::url::host_of;
use crate::js;
use crate::store::bookmarks::{BOOKMARKS_ROOT, link_nodes};
use crate::store::handle::BrowserStore;
use crate::store::types::{BookmarkNode, BrowserData, PinKind};

/// How many rows the search card shows.
const LIMIT: u32 = 7;
/// Recent pages shown before anything is typed.
const RECENT: usize = 4;
/// Pages of the site shown inside its chip, before its own results.
const SITE_PAGES: usize = 2;

/// Compact bookmark-place table: interns space IDs and folder titles so building the cache on
/// 5,000 bookmarks avoids cloning thousands of repeated strings while keeping O(1) lookups per
/// winning suggestion row.
#[derive(Default)]
struct BookmarkPlaces {
    spaces: Vec<String>,
    folders: Vec<String>,
    by_url: HashMap<String, (u32, Option<u32>)>,
}

impl BookmarkPlaces {
    fn get(&self, url: &str) -> Option<BookmarkPlace> {
        let &(space_idx, folder_idx) = self.by_url.get(url)?;
        Some(BookmarkPlace {
            space_id: self.spaces[space_idx as usize].clone(),
            folder: folder_idx.map_or_else(String::new, |idx| self.folders[idx as usize].clone()),
        })
    }

    fn apply(&self, items: &mut [Suggestion]) {
        if self.by_url.is_empty() {
            return;
        }
        for item in items {
            if let Suggestion::Page { url, location, .. } = item {
                *location = self.get(url.as_str());
            }
        }
    }
}

pub(crate) struct CachedSearch {
    revision: u64,
    active_space_id: String,
    active_tab_id: String,
    privately: bool,
    index: SuggestionIndex,
    history_hosts: Vec<String>,
    engine: SearchEngine,
    engines: Vec<SearchEngine>,
    bookmark_places: BookmarkPlaces,
}

pub(crate) struct CachedScopedSearch {
    revision: u64,
    active_space_id: String,
    active_tab_id: String,
    privately: bool,
    host: String,
    index: SuggestionIndex,
    engine: SearchEngine,
}

#[derive(Default)]
pub(crate) struct SearchCache {
    normal: Option<Arc<CachedSearch>>,
    private: Option<Arc<CachedSearch>>,
    scoped: Option<Arc<CachedScopedSearch>>,
}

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
    let mut hosts = Vec::new();
    for entry in data.history.iter().filter(|entry| &entry.space_id == space) {
        let host = host_of(&entry.url);
        if !host.is_empty() && !seen.contains(host.as_str()) {
            seen.insert(host.clone());
            hosts.push(host);
        }
    }
    hosts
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

/// Lazily annotates only the <= 7 `Suggestion::Page` rows with where they are bookmarked, without
/// building a map over the entire bookmark tree.
fn fill_bookmark_places(data: &BrowserData, items: &mut [Suggestion]) {
    let mut results: Vec<Option<BookmarkPlace>> = vec![None; items.len()];
    let mut remaining = items
        .iter()
        .filter(|item| matches!(item, Suggestion::Page { .. }))
        .count();
    if remaining == 0 {
        return;
    }
    'spaces: for space_id in spaces_showing_first(data) {
        let Some(tree) = data.bookmarks.get(space_id) else {
            continue;
        };
        for node in tree.values() {
            let BookmarkNode::Url { url, parent_id, .. } = node else {
                continue;
            };
            let mut matched_any = false;
            for (idx, item) in items.iter().enumerate() {
                if results[idx].is_none()
                    && let Suggestion::Page { url: target, .. } = item
                    && target == url
                {
                    if !matched_any {
                        matched_any = true;
                    }
                    let folder = match tree.get(parent_id) {
                        Some(BookmarkNode::Folder { title, .. }) if parent_id != BOOKMARKS_ROOT => {
                            title.clone()
                        }
                        _ => String::new(),
                    };
                    results[idx] = Some(BookmarkPlace {
                        space_id: space_id.to_owned(),
                        folder,
                    });
                    remaining -= 1;
                }
            }
            if matched_any && remaining == 0 {
                break 'spaces;
            }
        }
    }
    for (item, found) in items.iter_mut().zip(results) {
        if let Suggestion::Page { location, .. } = item {
            *location = found;
        }
    }
}

fn on_host(url: &str, host: &str) -> bool {
    is_on_site(&host_of(url), host)
}

/// Builds the `SuggestionSource` (and optionally the interned `BookmarkPlaces` in the same tree
/// walk) directly from `&BrowserData` without cloning `BrowserData`.
/// Never surfaces a private tab in ordinary search, or vice versa. A private field does not
/// suggest a profile's saved visits, archived tabs or bookmarks.
fn build_source(
    data: &BrowserData,
    privately: bool,
    host: Option<&str>,
    collect_places: bool,
) -> (SuggestionSource, BookmarkPlaces) {
    let space = &data.active_space_id;
    let keep = |url: &str| host.is_none_or(|host| on_host(url, host));
    let tabs: Vec<SuggestTab> = data
        .tabs
        .iter()
        .filter(|tab| tab.private == privately && !tab.url.is_empty() && keep(&tab.url))
        .map(|tab| SuggestTab {
            id: tab.id.clone(),
            url: tab.url.clone(),
            title: tab.title.clone(),
            favicon: tab.favicon.clone(),
            custom_title: None,
            pinned_url: None,
            last_active_at: None,
        })
        .collect();

    if privately {
        return (
            SuggestionSource {
                tabs,
                history: Vec::new(),
                bookmarks: Vec::new(),
                cleaned: Vec::new(),
            },
            BookmarkPlaces::default(),
        );
    }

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
    let mut seen: HashSet<&str> = HashSet::new();
    let mut bookmarks = Vec::new();
    let mut places = BookmarkPlaces::default();
    for space_id in spaces_showing_first(data) {
        let Some(tree) = data.bookmarks.get(space_id) else {
            continue;
        };
        let space_idx = if collect_places {
            let idx = places.spaces.len() as u32;
            places.spaces.push(space_id.to_owned());
            idx
        } else {
            0
        };
        let mut folder_indices: HashMap<&str, Option<u32>> = HashMap::new();
        for node in link_nodes(tree, BOOKMARKS_ROOT) {
            let BookmarkNode::Url {
                url,
                title,
                parent_id,
                ..
            } = node
            else {
                continue;
            };
            if keep(url) && seen.insert(url.as_str()) {
                bookmarks.push(SuggestBookmark {
                    url: url.clone(),
                    title: title.clone(),
                    favicon: None,
                });
                if collect_places {
                    let folder_idx =
                        *folder_indices.entry(parent_id.as_str()).or_insert_with(|| {
                            match tree.get(parent_id) {
                                Some(BookmarkNode::Folder { title, .. })
                                    if parent_id != BOOKMARKS_ROOT && !title.is_empty() =>
                                {
                                    let idx = places.folders.len() as u32;
                                    places.folders.push(title.clone());
                                    Some(idx)
                                }
                                _ => None,
                            }
                        });
                    places.by_url.insert(url.clone(), (space_idx, folder_idx));
                }
            }
        }
    }

    let cleaned = data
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
        .collect();

    (
        SuggestionSource {
            tabs,
            history,
            bookmarks,
            cleaned,
        },
        places,
    )
}

fn build_cached_search(data: &BrowserData, revision: u64, privately: bool) -> CachedSearch {
    let (source, bookmark_places) = build_source(data, privately, None, !privately);
    let index = SuggestionIndex::new(&source, Some(data.active_tab_id.as_str()), |_| None);
    let history_hosts = if privately {
        Vec::new()
    } else {
        history_hosts(data)
    };
    let engine = engine_for(
        &data.preferences.search_engine_id,
        data.preferences.custom_search_url.as_deref(),
    );
    let engines = engines(data);
    CachedSearch {
        revision,
        active_space_id: data.active_space_id.clone(),
        active_tab_id: data.active_tab_id.clone(),
        privately,
        index,
        history_hosts,
        engine,
        engines,
        bookmark_places,
    }
}

fn build_cached_scoped_search(
    data: &BrowserData,
    revision: u64,
    privately: bool,
    host: &str,
) -> CachedScopedSearch {
    let (source, _) = build_source(data, privately, Some(host), false);
    let index = SuggestionIndex::new(&source, Some(data.active_tab_id.as_str()), |_| None);
    let engine = engine_for(
        &data.preferences.search_engine_id,
        data.preferences.custom_search_url.as_deref(),
    );
    CachedScopedSearch {
        revision,
        active_space_id: data.active_space_id.clone(),
        active_tab_id: data.active_tab_id.clone(),
        privately,
        host: host.to_owned(),
        index,
        engine,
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

impl BrowserStore {
    fn cached_search(&self, privately: bool) -> Arc<CachedSearch> {
        let revision = self.revision();
        {
            let cache = self
                .search_cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let slot = if privately {
                &cache.private
            } else {
                &cache.normal
            };
            if let Some(entry) = slot
                && entry.revision == revision
                && entry.privately == privately
            {
                return Arc::clone(entry);
            }
        }
        let built = Arc::new(
            self.read_state(|data, current_rev| build_cached_search(data, current_rev, privately)),
        );
        let mut cache = self
            .search_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let slot = if privately {
            &mut cache.private
        } else {
            &mut cache.normal
        };
        if slot
            .as_ref()
            .is_none_or(|old| built.revision >= old.revision)
        {
            *slot = Some(Arc::clone(&built));
        }
        built
    }

    fn cached_scoped_search(&self, privately: bool, host: &str) -> Arc<CachedScopedSearch> {
        let revision = self.revision();
        {
            let cache = self
                .search_cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(entry) = &cache.scoped
                && entry.revision == revision
                && entry.privately == privately
                && entry.host == host
            {
                return Arc::clone(entry);
            }
        }
        let built = Arc::new(self.read_state(|data, current_rev| {
            build_cached_scoped_search(data, current_rev, privately, host)
        }));
        let mut cache = self
            .search_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        cache.scoped = Some(Arc::clone(&built));
        built
    }
}

#[uniffi::export]
impl BrowserStore {
    /// The rows under the search field. Before typing: recent pages of the space showing. After: its open tabs,
    /// history, bookmarks and archived tabs, ranked, the search, the calculator, and the engine's `remote` suggestions.
    pub fn suggestions(
        &self,
        query: String,
        remote: Vec<String>,
        current_url: Option<String>,
        now: f64,
        privately: bool,
    ) -> SuggestionResult {
        if js::trim(&query).is_empty() {
            if privately {
                return SuggestionResult {
                    items: Vec::new(),
                    completion: String::new(),
                };
            }
            let items = self.read_state(|data, _| {
                let mut items: Vec<Suggestion> = data
                    .history
                    .iter()
                    .filter(|entry| {
                        entry.space_id == data.active_space_id
                            && Some(&entry.url) != current_url.as_ref()
                    })
                    .take(RECENT)
                    .map(|entry| recent_page(&entry.url, &entry.title))
                    .collect();
                fill_bookmark_places(data, &mut items);
                items
            });
            return SuggestionResult {
                items,
                completion: String::new(),
            };
        }
        let cached = self.cached_search(privately);
        let options = SuggestOptions {
            limit: LIMIT,
            remote_limit: 4,
            pages_ahead: 3,
            now,
            engine: SuggestEngine {
                name: cached.engine.name.clone(),
                url: cached.engine.url.clone(),
            },
            website_first: true,
            remote,
            current_tab_id: Some(cached.active_tab_id.clone()),
            current_url,
            calculator_enabled: true,
        };
        let mut result = cached.index.suggest(&query, &options, |_| None, |_| false);
        // The search card shows pages, searches and answers; emoji and quick-create rows are the desktop's.
        result.items.retain(|item| {
            matches!(
                item,
                Suggestion::Page { .. } | Suggestion::Search { .. } | Suggestion::Calc { .. }
            )
        });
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
                offered_scope(&query, &cached.engines, Vec::new)
                    .or_else(|| {
                        if privately {
                            None
                        } else {
                            self.sites.resolve(
                                &cached.active_space_id,
                                &query,
                                &cached.engines,
                                true,
                            )
                        }
                    })
                    .or_else(|| {
                        find_scope(&query, &cached.engines, || cached.history_hosts.clone())
                    })
            })
        {
            let at = usize::from(!result.completion.is_empty()).min(result.items.len());
            result.items.insert(at, Suggestion::Scope { scope });
        }
        result.items.truncate(LIMIT as usize);
        if !privately {
            cached.bookmark_places.apply(&mut result.items);
        }
        result
    }

    /// The site that typed text names exactly ("yt", "imdb", "github.com", "!w"), for turning the field into its
    /// chip when a space or Tab follows it.
    pub fn search_scope(&self, text: String) -> Option<SearchScope> {
        if let Some(bang) = bang_named(&text, &current_bangs()) {
            return Some(bang_scope(&bang));
        }
        let revision = self.revision();
        let warm = {
            let cache = self
                .search_cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            cache
                .normal
                .as_ref()
                .filter(|entry| entry.revision == revision)
                .cloned()
        };
        if let Some(cached) = warm {
            return self
                .sites
                .resolve(&cached.active_space_id, &text, &cached.engines, false)
                .or_else(|| find_scope(&text, &cached.engines, || cached.history_hosts.clone()));
        }
        self.read_state(|data, _| {
            let engines = engines(data);
            self.sites
                .resolve(&data.active_space_id, &text, &engines, false)
                .or_else(|| find_scope(&text, &engines, || history_hosts(data)))
        })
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
        let text = js::trim(&query);
        if text.is_empty() {
            if scope.host.is_empty() || privately {
                return Vec::new();
            }
            return self.read_state(|data, _| {
                let mut seen: HashSet<&str> = HashSet::new();
                let mut recent: Vec<Suggestion> = data
                    .history
                    .iter()
                    .filter(|entry| {
                        entry.space_id == data.active_space_id && on_host(&entry.url, &scope.host)
                    })
                    .filter(|entry| seen.insert(entry.url.as_str()))
                    .take(RECENT)
                    .map(|entry| recent_page(&entry.url, &entry.title))
                    .collect();
                fill_bookmark_places(data, &mut recent);
                recent
            });
        }
        let (engine, cached_scoped) = if scope.host.is_empty() {
            let engine = self.read_state(|data, _| {
                engine_for(
                    &data.preferences.search_engine_id,
                    data.preferences.custom_search_url.as_deref(),
                )
            });
            (engine, None)
        } else {
            let cached = self.cached_scoped_search(privately, &scope.host);
            let engine = cached.engine.clone();
            (engine, Some(cached))
        };
        let mut items = vec![Suggestion::Search {
            query: text.to_owned(),
            url: scoped_search_url(scope.clone(), text.to_owned(), engine.url.clone()),
            engine: scope.name.clone(),
            suggested: false,
        }];
        if let Some(cached) = &cached_scoped {
            let _ = &cached.active_space_id;
            let options = SuggestOptions {
                limit: LIMIT,
                remote_limit: 0,
                pages_ahead: SITE_PAGES as u32,
                now,
                engine: SuggestEngine {
                    name: engine.name,
                    url: engine.url,
                },
                website_first: true,
                remote: Vec::new(),
                current_tab_id: Some(cached.active_tab_id.clone()),
                current_url: None,
                calculator_enabled: false,
            };
            let pages = cached.index.suggest(text, &options, |_| None, |_| false);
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
        items.truncate(LIMIT as usize);
        if !privately
            && items
                .iter()
                .any(|item| matches!(item, Suggestion::Page { .. }))
        {
            let rev = cached_scoped.as_ref().map(|c| c.revision);
            let warm = rev.and_then(|rev| {
                let cache = self
                    .search_cache
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                cache
                    .normal
                    .as_ref()
                    .filter(|entry| entry.revision == rev)
                    .cloned()
            });
            if let Some(cached) = warm {
                cached.bookmark_places.apply(&mut items);
            } else {
                self.read_state(|data, _| fill_bookmark_places(data, &mut items));
            }
        }
        items
    }

    /// The sites under the empty search field: the space's pinned sites that have a search, then the sites with one
    /// that it visits most. Each opens the site's chip.
    pub fn scope_shortcuts(&self, limit: u32) -> Vec<SearchScope> {
        let (space, pin_hosts, sorted_visit_hosts) = self.read_state(|data, _| {
            let space = data.active_space_id.clone();
            let mut visit_map: IndexMap<String, i64> = IndexMap::new();
            for entry in data.history.iter().filter(|entry| entry.space_id == space) {
                let host = host_of(&entry.url);
                *visit_map.entry(host).or_insert(0) += entry.visits;
            }
            let mut visits: Vec<(String, i64)> = visit_map.into_iter().collect();
            visits.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
            let mut pins: Vec<_> = data
                .pinned_sites
                .iter()
                .filter(|pin| pin.space_id == space)
                .collect();
            pins.sort_by_key(|pin| pin.kind != PinKind::Essential);
            let pin_hosts: Vec<String> = pins.iter().map(|pin| host_of(&pin.url)).collect();
            let visit_hosts: Vec<String> = visits.into_iter().map(|(host, _)| host).collect();
            (space, pin_hosts, visit_hosts)
        });
        let mut seen = HashSet::new();
        let sites = self.sites.list(&space);
        pin_hosts
            .into_iter()
            .chain(sorted_visit_hosts)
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

    #[test]
    fn cached_search_invalidates_on_mutations_and_isolates_private_mode() {
        let dir = tempfile::tempdir().unwrap();
        let store = BrowserStore::open(dir.path().to_string_lossy().into(), "first".into(), 1);
        store.dispatch(Action::Visit {
            space_id: PERSONAL_SPACE_ID.into(),
            url: "https://rust-lang.org/learn".into(),
            title: "Learn Rust".into(),
            favicon: None,
            now: 1_000,
        });
        store.dispatch(Action::NewTab {
            tab: create_tab(
                "priv-1",
                2_000,
                "https://secret-project.example/",
                true,
                PERSONAL_SPACE_ID,
            ),
            background: true,
        });

        // Warm normal cache with repeated keystrokes
        let first = store.suggestions("rust".into(), vec![], None, 5_000.0, false);
        let second = store.suggestions("rust".into(), vec![], None, 5_000.0, false);
        assert_eq!(first, second);
        assert!(first.items.iter().any(
            |item| matches!(item, Suggestion::Page { url, location: None, .. } if url == "https://rust-lang.org/learn")
        ));
        // Normal search must never surface private tabs
        let normal_secret =
            store.suggestions("secret-project".into(), vec![], None, 5_000.0, false);
        assert!(!normal_secret.items.iter().any(
            |item| matches!(item, Suggestion::Page { url, .. } if url == "https://secret-project.example/")
        ));

        // Private search must surface private tabs and never surface history/bookmarks
        assert!(
            store
                .suggestions(String::new(), vec![], None, 5_000.0, true)
                .items
                .is_empty()
        );
        let priv_rust = store.suggestions("rust".into(), vec![], None, 5_000.0, true);
        assert!(!priv_rust.items.iter().any(
            |item| matches!(item, Suggestion::Page { url, .. } if url == "https://rust-lang.org/learn")
        ));
        let priv_secret = store.suggestions("secret-project".into(), vec![], None, 5_000.0, true);
        assert!(priv_secret.items.iter().any(
            |item| matches!(item, Suggestion::Page { url, .. } if url == "https://secret-project.example/")
        ));

        // Adding a bookmark must invalidate the cache and attach its location
        store.dispatch(Action::AddBookmarks {
            space_id: PERSONAL_SPACE_ID.into(),
            nodes: vec![
                BookmarkNode::Folder {
                    id: "f-dev".into(),
                    parent_id: Some(BOOKMARKS_ROOT.into()),
                    title: "Dev".into(),
                    children: vec!["b-rust".into()],
                    added_at: 1,
                },
                BookmarkNode::Url {
                    id: "b-rust".into(),
                    parent_id: "f-dev".into(),
                    title: "Learn Rust".into(),
                    url: "https://rust-lang.org/learn".into(),
                    added_at: 2,
                },
            ],
        });
        let updated = store.suggestions("rust".into(), vec![], None, 5_000.0, false);
        assert!(updated.items.iter().any(|item| matches!(
            item,
            Suggestion::Page {
                url,
                location: Some(place),
                ..
            } if url == "https://rust-lang.org/learn"
                && place.space_id == PERSONAL_SPACE_ID
                && place.folder == "Dev"
        )));
    }
}
