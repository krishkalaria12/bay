//! Command bar suggestions, row ordering, destinations and remote request lifetimes.

pub mod handoff;
pub mod lines;
pub mod presentation;

use crate::bar_actions::BarAction;
use bay_core::input::search_history::{SearchKey, SearchTemplates};
use bay_core::input::site_search::{SearchScope, scoped_search_url};
use bay_core::input::suggest::{
    SuggestArchived, SuggestBookmark, SuggestHistory, SuggestOptions, SuggestTab, Suggestion,
    SuggestionIndex, SuggestionResult, SuggestionSource, display_url,
};
use bay_state::Browser;
use bay_state::store::HistoryEntry;
use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

/// Maximum rows in the command bar, including matched actions.
pub const ROW_LIMIT: u32 = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disposition {
    Current,
    NewTab,
    NewWindow,
}

impl Disposition {
    /// A plain click or Enter follows the row's tab ID even in the New Tab panel.
    /// Explicit new-tab and new-window actions use the address instead.
    pub fn tab_target(self, row: &Suggestion) -> Option<&str> {
        match (self, row) {
            (Self::Current, Suggestion::Page { tab_id, .. }) => tab_id.as_deref(),
            _ => None,
        }
    }
}

fn searchable_tab(b: &Browser, from: &str, tab: &bay_state::model::Tab) -> bool {
    let Some(source) = b.windows.get(from) else {
        return false;
    };
    if tab.peek_of.is_some() {
        return false;
    }
    if source.incognito || source.is_small() {
        return tab.window_id == from && tab.space_id == source.space_id;
    }
    // A sleeping tab can have no owner until it is shown.
    !bay_state::store::is_incognito_space(&tab.space_id)
        && b.windows
            .get(&tab.window_id)
            .is_none_or(|w| !w.incognito && !w.is_small())
}

/// Rank before paging. The tab map contains each identity once, even for shared Spaces.
pub fn matching_tabs<'a>(
    b: &'a Browser,
    window: &str,
    query: &str,
) -> Vec<&'a bay_state::model::Tab> {
    use bay_core::input::suggest::fold_for_match;
    let folded = fold_for_match(query);
    let words: Vec<_> = folded.split_whitespace().collect();
    let mut matches = Vec::new();
    for tab in b.tabs.values() {
        if !searchable_tab(b, window, tab) {
            continue;
        }
        let mut score = 0;
        if !words.is_empty() {
            let title = fold_for_match(&crate::library::lists::tab_title(tab));
            let original = fold_for_match(&tab.title);
            let address = fold_for_match(&tab.url);
            if !words.iter().all(|word| {
                title.contains(word) || original.contains(word) || address.contains(word)
            }) {
                continue;
            }
            score = if title == folded || original == folded {
                3
            } else if title.starts_with(&folded) || original.starts_with(&folded) {
                2
            } else if words
                .iter()
                .all(|word| title.contains(word) || original.contains(word))
            {
                1
            } else {
                0
            };
        }
        matches.push((score, tab));
    }
    matches.sort_by(|(a, left), (b, right)| {
        b.cmp(a)
            .then_with(|| right.last_active_at.0.total_cmp(&left.last_active_at.0))
            .then_with(|| left.id.cmp(&right.id))
    });
    matches.into_iter().map(|(_, tab)| tab).collect()
}

/// Activate the existing page in its owning window, waking it if necessary.
pub fn switch_to_tab(b: &mut Browser, window: &str, target: &str) -> bool {
    let Some(tab) = b.tabs.get(target) else {
        return false;
    };
    let Some(owner) = b.window_for(tab, Some(&tab.window_id)) else {
        return false;
    };
    if !searchable_tab(b, window, tab) {
        return false;
    }
    b.close_panel(window);
    b.activate(target, Some(&owner));
    b.set_focused_window(&owner);
    b.active_tab_id_ref(&owner, None) == Some(target)
}

#[derive(Default, PartialEq)]
struct Context {
    session: Option<String>,
    scope: Option<SearchScope>,
    query: String,
    enabled: bool,
}

/// A reply belongs to one panel session, scope, query and suggestion policy.
#[derive(Default)]
pub struct SuggestionRequests {
    context: Context,
    generation: u64,
    pending: Option<u64>,
    held: Option<(Disposition, bool)>,
}

impl SuggestionRequests {
    pub fn update(
        &mut self,
        session: Option<&str>,
        scope: Option<&SearchScope>,
        query: &str,
        enabled: bool,
    ) -> bool {
        let context = Context {
            session: session.map(str::to_owned),
            scope: scope.cloned(),
            query: query.to_owned(),
            enabled,
        };
        if self.context == context {
            return false;
        }
        self.context = context;
        self.invalidate();
        true
    }

    /// At most one request is sent for the current context while its reply is pending.
    pub fn begin(&mut self) -> Option<u64> {
        if !self.context.enabled
            || self.context.session.is_none()
            || self.pending == Some(self.generation)
        {
            return None;
        }
        // A timed-out attempt may still deliver its cancellation after a retry.
        self.invalidate();
        self.pending = Some(self.generation);
        Some(self.generation)
    }

    pub fn pending(&self) -> Option<u64> {
        self.pending
    }

    pub fn invalidate(&mut self) {
        self.generation += 1;
        self.pending = None;
        self.held = None;
    }

    /// Return pressed while the reply is awaited. Anything that drops the request drops it too.
    pub fn hold(&mut self, disposition: Disposition, background: bool) {
        if self.pending.is_some() {
            self.held = Some((disposition, background));
        }
    }

    /// The Return to carry out now that the reply is here, once.
    pub fn take_held(&mut self) -> Option<(Disposition, bool)> {
        self.held.take()
    }

    pub fn finish(&mut self, generation: u64) -> bool {
        if self.pending != Some(generation)
            || self.generation != generation
            || !self.context.enabled
        {
            return false;
        }
        self.pending = None;
        true
    }
}

/// Where the bar looks for what's typed. A site and a plugin are named as the person knows them.
#[derive(Clone, Copy)]
pub enum Place<'a> {
    Web,
    Tabs,
    Site(&'a str),
    Plugin(&'a str),
}

/// How a site's or a plugin's suggestions for what's typed are doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Asked {
    /// The site offers none, or these words aren't sent.
    #[default]
    Nothing,
    Loading,
    Answered,
    Failed,
}

/// What the bar says where rows would be.
#[derive(Debug, PartialEq, Eq)]
pub enum Message<'a> {
    NothingYet,
    NoTabs,
    NoTabsMatch(&'a str),
    TypeToSearch(&'a str),
    Searching(&'a str),
    NoSuggestions(&'a str),
    Failed(&'a str),
}

impl<'a> Message<'a> {
    /// The row that searches for the typed words themselves is not something found.
    pub fn of(place: Place<'a>, typed: &'a str, rows: &[Suggestion], asked: Asked) -> Option<Self> {
        if !rows.iter().all(is_typed) {
            return None;
        }
        match (place, typed.is_empty()) {
            (Place::Web, true) => Some(Self::NothingYet),
            // Predictions nobody asked for stay out quietly.
            (Place::Web, false) => None,
            (Place::Tabs, true) => Some(Self::NoTabs),
            (Place::Tabs, false) => Some(Self::NoTabsMatch(typed)),
            (Place::Site(name), true) => Some(Self::TypeToSearch(name)),
            (Place::Site(name) | Place::Plugin(name), _) => match asked {
                Asked::Nothing => None,
                Asked::Loading => Some(Self::Searching(name)),
                Asked::Answered => Some(Self::NoSuggestions(name)),
                Asked::Failed => Some(Self::Failed(name)),
            },
        }
    }

    pub fn text(&self) -> String {
        match self {
            Self::NothingYet => "Your recent tabs will show up here".to_owned(),
            Self::NoTabs => "No open tabs".to_owned(),
            Self::NoTabsMatch(typed) => format!("No open tabs match “{typed}”"),
            Self::TypeToSearch(name) => format!("Type to search {name}"),
            Self::Searching(name) => format!("Searching {name}…"),
            Self::NoSuggestions(name) => format!("No suggestions from {name}"),
            Self::Failed(name) => format!("Couldn’t load suggestions from {name}"),
        }
    }
}

/// Whether Search Tabs offers to search the web: when no tab here or on another device matches. Once it's what Return
/// does (`chosen`), a match that arrives late leaves it there.
pub fn offers_web_search(query: &str, tabs: usize, synced: usize, chosen: bool) -> bool {
    !query.is_empty() && (chosen || tabs + synced == 0)
}

pub fn web_search_title(query: &str) -> String {
    format!("Search the web for “{query}”")
}

/// Ordinary submission is available even when a site has no suggestion endpoint.
pub fn scoped_rows(
    scope: &SearchScope,
    query: &str,
    default_engine: &str,
    results: Vec<Suggestion>,
) -> Vec<Suggestion> {
    if query.trim().is_empty() {
        return results;
    }
    let mut rows = vec![Suggestion::Search {
        query: query.trim().to_owned(),
        url: scoped_search_url(
            scope.clone(),
            query.trim().to_owned(),
            default_engine.to_owned(),
        ),
        engine: scope.name.clone(),
        suggested: false,
    }];
    rows.extend(results);
    rows
}

pub fn top_result_url(query: &str) -> String {
    format!(
        "https://duckduckgo.com/?q={}",
        bay_url::encode_component(&format!("\\{}", query.trim()))
    )
}

/// A row's title (SuggestionRow.tsx labels).
pub fn title_of(s: &Suggestion) -> String {
    match s {
        Suggestion::Page { url, title, .. }
            if title.is_empty()
                || title == url
                || title == strip_scheme(url)
                || (title.contains(['?', '#']) && *title == display_url(url)) =>
        {
            page_address(url)
        }
        Suggestion::Page { title, .. }
        | Suggestion::Create { title, .. }
        | Suggestion::Result { title, .. } => title.clone(),
        Suggestion::Search { query, .. } => query.clone(),
        Suggestion::Calc { value, .. } => value.clone(),
        Suggestion::Emoji { name, .. } => name.clone(),
        Suggestion::Scope { scope } => format!("Search {}", scope.name),
    }
}

/// Metadata can change while a request is pending; retain the destination the user picked.
pub fn same_destination(
    left: &Suggestion,
    right: &Suggestion,
    source: Option<&CommandBarSource>,
) -> bool {
    match (left, right) {
        (
            Suggestion::Page {
                url: a,
                tab_id: at,
                cleaned_id: ac,
                ..
            },
            Suggestion::Page {
                url: b,
                tab_id: bt,
                cleaned_id: bc,
                ..
            },
        ) => {
            at == bt
                && ac == bc
                && (at.is_some()
                    || ac.is_some()
                    || a == b
                    || source.is_some_and(|s| {
                        s.search_key(a)
                            .is_some_and(|key| Some(key) == s.search_key(b))
                    }))
        }
        (Suggestion::Search { url: a, .. }, Suggestion::Search { url: b, .. })
        | (Suggestion::Result { url: a, .. }, Suggestion::Result { url: b, .. }) => a == b,
        (Suggestion::Create { id: a, .. }, Suggestion::Create { id: b, .. }) => a == b,
        _ => left == right,
    }
}

/// The row that searches for the typed words themselves.
pub fn typed_row(rows: &[Suggestion]) -> Option<usize> {
    rows.iter().position(is_typed)
}

fn is_typed(row: &Suggestion) -> bool {
    matches!(
        row,
        Suggestion::Search {
            suggested: false,
            ..
        }
    )
}

/// Where a row is after the rows changed under it. The typed words' own search stays itself if the engine changes.
pub fn kept_row(
    rows: &[Suggestion],
    row: Option<&Suggestion>,
    source: Option<&CommandBarSource>,
) -> Option<usize> {
    let row = row?;
    rows.iter()
        .position(|other| same_destination(other, row, source))
        .or_else(|| typed_row(rows).filter(|_| is_typed(row)))
}

/// Adds the selected row back, last, when the new rows leave it out.
pub fn keep_selected(
    rows: &mut Vec<Suggestion>,
    selected: Option<&Suggestion>,
    source: Option<&CommandBarSource>,
) {
    if let Some(selected) = selected
        && kept_row(rows, Some(selected), source).is_none()
    {
        rows.truncate(ROW_LIMIT as usize - 1);
        rows.push(selected.clone());
    }
}

/// A display address never includes credentials, query strings or fragments.
/// Copy and open always use the unmodified destination from the suggestion.
pub fn page_address(url: &str) -> String {
    footer_address(url.split(['?', '#']).next().unwrap_or_default())
}

/// Show the destination of the selected page, including its query, without user information.
pub fn footer_address(url: &str) -> String {
    let Ok(mut page) = url::Url::parse(url) else {
        return String::new();
    };
    let _ = page.set_username("");
    let _ = page.set_password(None);
    display_url(page.as_str())
}

pub struct SearchGroup {
    pub engine: String,
    pub engine_url: String,
    pub filter: Option<&'static str>,
    plain: bool,
    pub urls: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CommandBarSourceStamp {
    space_id: String,
    bookmark_space: String,
    incognito: bool,
    is_small: bool,
    history_rev: u64,
    bookmarks_rev: u64,
    engines_hash: u64,
    tabs_cleaned_hash: u64,
}

/// Whether a cached `CommandBarSource` is still valid for the current browser state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceFreshness {
    /// Neither the heavy pool (history, bookmarks, engines, space) nor open/archived tabs changed.
    Fresh,
    /// History, bookmarks, engines, and space are unchanged; only open or archived tabs changed.
    TabsChanged,
    /// Space, privacy mode, history, bookmarks, or search engines changed; rebuild the source.
    Stale,
}

fn hash_json_value(value: Option<&serde_json::Value>, h: &mut impl Hasher) {
    match value {
        None => 0u8.hash(h),
        Some(serde_json::Value::Null) => 1u8.hash(h),
        Some(serde_json::Value::Bool(b)) => {
            2u8.hash(h);
            b.hash(h);
        }
        Some(serde_json::Value::Number(n)) => {
            3u8.hash(h);
            if let Some(u) = n.as_u64() {
                0u8.hash(h);
                u.hash(h);
            } else if let Some(i) = n.as_i64() {
                1u8.hash(h);
                i.hash(h);
            } else if let Some(f) = n.as_f64() {
                2u8.hash(h);
                f.to_bits().hash(h);
            }
        }
        Some(serde_json::Value::String(s)) => {
            4u8.hash(h);
            s.hash(h);
        }
        Some(serde_json::Value::Array(arr)) => {
            5u8.hash(h);
            arr.len().hash(h);
            for item in arr {
                hash_json_value(Some(item), h);
            }
        }
        Some(serde_json::Value::Object(map)) => {
            6u8.hash(h);
            map.len().hash(h);
            for (k, v) in map {
                k.hash(h);
                hash_json_value(Some(v), h);
            }
        }
    }
}

fn engines_fingerprint(b: &Browser) -> u64 {
    let mut h = DefaultHasher::new();
    for key in [
        "customSearchEngines",
        "customSearchUrl",
        "extensionSearchEngines",
    ] {
        hash_json_value(b.settings.value(key), &mut h);
    }
    h.finish()
}

fn tabs_cleaned_fingerprint(b: &Browser, window_id: &str, space: &str) -> u64 {
    let mut h = DefaultHasher::new();
    let mut tab_count = 0usize;
    for t in b.tabs.values() {
        if t.space_id == space && searchable_tab(b, window_id, t) {
            tab_count += 1;
            t.id.hash(&mut h);
            t.url.hash(&mut h);
            t.title.hash(&mut h);
            t.favicon.hash(&mut h);
            t.custom_title.hash(&mut h);
            t.pinned_url.hash(&mut h);
            t.last_active_at.0.to_bits().hash(&mut h);
        }
    }
    tab_count.hash(&mut h);
    let mut cleaned_count = 0usize;
    for c in b.cleaned_tabs_for(window_id).iter().rev() {
        if c.tab.space_id == space && !c.tab.url.is_empty() {
            cleaned_count += 1;
            c.id.hash(&mut h);
            c.tab.url.hash(&mut h);
            c.tab.custom_title.hash(&mut h);
            c.tab.title.hash(&mut h);
            c.tab.favicon.hash(&mut h);
            c.closed_at.0.to_bits().hash(&mut h);
        }
    }
    cleaned_count.hash(&mut h);
    h.finish()
}

fn collect_tabs_and_cleaned(
    b: &Browser,
    window_id: &str,
    space: &str,
) -> (Vec<SuggestTab>, Vec<SuggestArchived>, u64) {
    let mut h = DefaultHasher::new();
    let mut tabs = Vec::new();
    for t in b.tabs.values() {
        if t.space_id == space && searchable_tab(b, window_id, t) {
            t.id.hash(&mut h);
            t.url.hash(&mut h);
            t.title.hash(&mut h);
            t.favicon.hash(&mut h);
            t.custom_title.hash(&mut h);
            t.pinned_url.hash(&mut h);
            t.last_active_at.0.to_bits().hash(&mut h);
            tabs.push(SuggestTab {
                id: t.id.clone(),
                url: t.url.clone(),
                title: t.title.clone(),
                favicon: t.favicon.clone(),
                custom_title: t.custom_title.clone(),
                pinned_url: t.pinned_url.clone(),
                last_active_at: Some(t.last_active_at.0),
            });
        }
    }
    tabs.len().hash(&mut h);
    let mut cleaned = Vec::new();
    for c in b.cleaned_tabs_for(window_id).iter().rev() {
        if c.tab.space_id == space && !c.tab.url.is_empty() {
            c.id.hash(&mut h);
            c.tab.url.hash(&mut h);
            c.tab.custom_title.hash(&mut h);
            c.tab.title.hash(&mut h);
            c.tab.favicon.hash(&mut h);
            c.closed_at.0.to_bits().hash(&mut h);
            cleaned.push(SuggestArchived {
                id: c.id.clone(),
                url: c.tab.url.clone(),
                title: c
                    .tab
                    .custom_title
                    .clone()
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| c.tab.title.clone()),
                favicon: c.tab.favicon.clone(),
                closed_at: c.closed_at.0,
            });
        }
    }
    cleaned.len().hash(&mut h);
    (tabs, cleaned, h.finish())
}

/// Built per space/history/bookmark snapshot. Collapse tracking variants before applying the row limit.
#[derive(Default)]
pub struct CommandBarSource {
    suggestions: SuggestionSource,
    search_rows: HashMap<String, usize>,
    searches: HashMap<usize, SearchGroup>,
    history_len: usize,
    index: RefCell<Option<SuggestionIndex>>,
    history_hosts: HashSet<String>,
    tab_hosts: HashSet<String>,
    visits: HashMap<String, f64>,
    stamp: Option<CommandBarSourceStamp>,
}

impl CommandBarSource {
    /// The amount of row storage to release when this index is retired.
    pub fn row_count(&self) -> usize {
        self.history_len
            + self.suggestions.tabs.len()
            + self.suggestions.bookmarks.len()
            + self.suggestions.cleaned.len()
    }

    /// Checks whether this source can be reused directly, refreshed for tab changes only, or must be rebuilt.
    pub fn freshness(&self, b: &Browser, window_id: &str) -> SourceFreshness {
        let Some(stamp) = &self.stamp else {
            return SourceFreshness::Stale;
        };
        let Some(w) = b.windows.get(window_id) else {
            return SourceFreshness::Stale;
        };
        let bookmark_space = if w.incognito {
            b.settings.default_space_id()
        } else {
            w.space_id.as_str()
        };
        let pool_same = stamp.space_id == w.space_id
            && stamp.bookmark_space == bookmark_space
            && stamp.incognito == w.incognito
            && stamp.is_small == w.is_small()
            && (w.incognito || stamp.history_rev == b.history_revision(&w.space_id))
            && stamp.bookmarks_rev == b.bookmarks.rev()
            && (w.incognito || stamp.engines_hash == engines_fingerprint(b));
        if !pool_same {
            return SourceFreshness::Stale;
        }
        if stamp.tabs_cleaned_hash == tabs_cleaned_fingerprint(b, window_id, &w.space_id) {
            SourceFreshness::Fresh
        } else {
            SourceFreshness::TabsChanged
        }
    }

    /// Refreshes only open and archived tabs while keeping the history + bookmark pool warm.
    pub fn refresh_tabs(&mut self, b: &Browser, window_id: &str) {
        let Some(w) = b.windows.get(window_id) else {
            return;
        };
        let (tabs, cleaned, tabs_hash) = collect_tabs_and_cleaned(b, window_id, &w.space_id);
        self.tab_hosts.clear();
        for tab in &tabs {
            if let Some(host) = crate::palette_start::fast_web_host(&tab.url) {
                self.tab_hosts.insert(host.into_owned());
            }
        }
        self.suggestions.tabs = tabs;
        self.suggestions.cleaned = cleaned;
        if let Some(stamp) = &mut self.stamp {
            stamp.tabs_cleaned_hash = tabs_hash;
        }
        if let Some(index) = self.index.get_mut().as_mut() {
            let current = index.current_tab_id().map(str::to_owned);
            let search_rows = &self.search_rows;
            let history = &self.suggestions.history;
            index.refresh_tabs(
                &self.suggestions.tabs,
                &self.suggestions.cleaned,
                current.as_deref(),
                |url| {
                    let i = *search_rows.get(url)?;
                    Some(history[i].url.as_str())
                },
            );
        }
    }

    fn add_history(&mut self, history: &[HistoryEntry], templates: &SearchTemplates) {
        self.history_len = history.len();
        let mut ranked = HashMap::<SearchKey, usize>::new();
        let rows = &mut self.suggestions.history;
        rows.reserve(history.len());
        self.visits.reserve(history.len());
        // The store supplies newest first. Keep that URL for Enter and every alias for Forget.
        for h in history {
            self.visits.insert(h.url.clone(), h.last_visit.0);
            if let Some(host) = crate::palette_start::fast_web_host(&h.url) {
                self.history_hosts.insert(host.into_owned());
            }
            let title = if let Some(search) = templates.recognize(&h.url) {
                if let Some(&index) = ranked.get(&search.key) {
                    let row = &mut rows[index];
                    row.visits += h.visits.0;
                    if row.favicon.as_deref().is_none_or(str::is_empty) {
                        row.favicon.clone_from(&h.favicon);
                    }
                    self.search_rows.insert(h.url.clone(), index);
                    self.searches
                        .get_mut(&index)
                        .unwrap()
                        .urls
                        .push(h.url.clone());
                    continue;
                }
                let title = search.words().to_owned();
                let plain = search.plain();
                ranked.insert(search.key, rows.len());
                self.search_rows.insert(h.url.clone(), rows.len());
                self.searches.insert(
                    rows.len(),
                    SearchGroup {
                        urls: vec![h.url.clone()],
                        engine: search.engine,
                        engine_url: search.engine_url,
                        filter: search.filter,
                        plain,
                    },
                );
                title
            } else {
                h.title.clone()
            };
            rows.push(SuggestHistory {
                url: h.url.clone(),
                title,
                favicon: h.favicon.clone(),
                visits: h.visits.0,
                last_visit: h.last_visit.0,
            });
        }
    }

    pub fn history_shrank(&self, b: &Browser, window: &str) -> bool {
        b.windows
            .get(window)
            .filter(|w| !w.incognito)
            .map_or(0, |w| b.history_of(&w.space_id).len())
            < self.history_len
    }

    pub fn suggest(&self, typed: &str, options: &SuggestOptions) -> SuggestionResult {
        let mut slot = self.index.borrow_mut();
        let index = match slot.as_mut() {
            Some(index) => {
                if index.current_tab_id() != options.current_tab_id.as_deref() {
                    index.refresh_tabs(
                        &self.suggestions.tabs,
                        &self.suggestions.cleaned,
                        options.current_tab_id.as_deref(),
                        |url| self.search_key(url),
                    );
                }
                index
            }
            None => slot.insert(SuggestionIndex::new(
                &self.suggestions,
                options.current_tab_id.as_deref(),
                |url| self.search_key(url),
            )),
        };
        index.suggest(
            typed,
            options,
            |url| self.search_key(url),
            |url| {
                self.search_rows
                    .get(url)
                    .and_then(|index| self.searches.get(index))
                    .is_some_and(|group| group.plain && group.engine_url == options.engine.url)
            },
        )
    }

    pub fn knows_host(&self, host: &str) -> bool {
        self.history_hosts.contains(host) || self.tab_hosts.contains(host)
    }

    pub fn last_visit(&self, url: &str) -> Option<f64> {
        self.visits.get(url).copied()
    }

    fn search_key(&self, url: &str) -> Option<&str> {
        let index = *self.search_rows.get(url)?;
        Some(&self.suggestions.history[index].url)
    }

    pub fn search(&self, row: &Suggestion) -> Option<&SearchGroup> {
        let Suggestion::Page {
            url, visited: true, ..
        } = row
        else {
            return None;
        };
        self.searches.get(self.search_rows.get(url)?)
    }

    /// Only the destination at the head of the final list can supply a suffix.
    pub fn with_commands(
        &self,
        result: SuggestionResult,
        lead: Option<&BarAction>,
        after: &[BarAction],
    ) -> SuggestionResult {
        let original = result.items.first().cloned();
        let items = with_actions(result.items, lead, after);
        let completion = match items.first() {
            Some(row @ Suggestion::Page { .. }) if Some(row) == original.as_ref() => {
                result.completion
            }
            _ => String::new(),
        };
        SuggestionResult { items, completion }
    }

    /// A row from before the rows changed, if it can still be offered: its tab is open, its command is there, and it
    /// isn't from history that was just cleared.
    pub fn still_offered(
        &self,
        row: &Suggestion,
        rows: &[Suggestion],
        cleared: bool,
    ) -> Option<Suggestion> {
        let listed = kept_row(rows, Some(row), Some(self)).map(|index| rows[index].clone());
        let gone = match row {
            Suggestion::Page {
                tab_id: Some(id), ..
            } => !self.suggestions.tabs.iter().any(|tab| tab.id == *id),
            Suggestion::Page { .. } => cleared,
            // Synced tabs are rebuilt in their own section from the latest device snapshot.
            Suggestion::Result { .. } => true,
            Suggestion::Create { id, .. } => id.starts_with(ACTION),
            _ => false,
        };
        listed.or_else(|| (!gone).then(|| row.clone()))
    }

    /// Keep the published default and any keyboard preview even if predictions fill the list.
    pub fn preserve_rows(
        &self,
        items: &mut Vec<Suggestion>,
        first: Option<&Suggestion>,
        selected: Option<&Suggestion>,
    ) {
        if let Some(first) = first {
            items.retain(|row| !same_destination(row, first, Some(self)));
            items.insert(0, first.clone());
        }
        items.truncate(ROW_LIMIT as usize);
        keep_selected(items, selected, Some(self));
    }
}

/// A previous search previews the query. Ordinary pages show a readable host and path.
pub fn fill_text(s: &Suggestion, search: Option<&SearchGroup>) -> Option<String> {
    match s {
        Suggestion::Page { title, .. } if search.is_some() => Some(title.clone()),
        Suggestion::Page { url, .. } | Suggestion::Result { url, .. } => Some(page_address(url)),
        Suggestion::Search { query, .. } => Some(query.clone()),
        _ => None,
    }
}

/// An address without its http(s):// (the palette's field shows it so).
pub fn strip_scheme(url: &str) -> &str {
    ["https://", "http://"]
        .iter()
        .find_map(|scheme| {
            url.get(..scheme.len())
                .filter(|head| head.eq_ignore_ascii_case(scheme))
                .map(|_| &url[scheme.len()..])
        })
        .unwrap_or(url)
}

/// What the bar searches: the window's space's tabs, its history, its profile's bookmarks, its cleaned-up tabs.
pub fn suggestion_source(b: &Browser, window_id: &str) -> CommandBarSource {
    let Some(w) = b.windows.get(window_id) else {
        return CommandBarSource::default();
    };
    let space = w.space_id.clone();
    // A peek's page isn't a tab to switch to.
    let (tabs, cleaned, tabs_cleaned_hash) = collect_tabs_and_cleaned(b, window_id, &space);
    let bookmark_space = if w.incognito {
        b.settings.default_space_id().to_owned()
    } else {
        space.clone()
    };
    let bookmarks = b
        .bookmarks
        .by_url(&bookmark_space)
        .into_iter()
        .filter_map(|(url, ids)| match b.bookmarks.nodes.get(*ids.first()?)? {
            bay_state::store::BookmarkNode::Url { title, favicon, .. } => Some(SuggestBookmark {
                url: url.to_owned(),
                title: title.clone(),
                favicon: favicon.clone(),
            }),
            _ => None,
        })
        .collect();
    let stamp = CommandBarSourceStamp {
        space_id: space.clone(),
        bookmark_space,
        incognito: w.incognito,
        is_small: w.is_small(),
        history_rev: if w.incognito {
            0
        } else {
            b.history_revision(&space)
        },
        bookmarks_rev: b.bookmarks.rev(),
        engines_hash: if w.incognito {
            0
        } else {
            engines_fingerprint(b)
        },
        tabs_cleaned_hash,
    };
    let mut source = CommandBarSource {
        suggestions: SuggestionSource {
            tabs,
            bookmarks,
            cleaned,
            ..Default::default()
        },
        stamp: Some(stamp),
        ..Default::default()
    };
    for tab in &source.suggestions.tabs {
        if let Some(host) = crate::palette_start::fast_web_host(&tab.url) {
            source.tab_hosts.insert(host.into_owned());
        }
    }
    if !w.incognito {
        source.add_history(
            b.history_of(&space),
            &SearchTemplates::new(b.settings.search_engines()),
        );
    }
    source
}

/// What the id of a command's row starts with: bay-core's rows have no kind for one.
pub const ACTION: &str = "action:";

pub fn action_row(action: &BarAction) -> Suggestion {
    Suggestion::Create {
        id: format!("{ACTION}{}", action.id),
        title: action.title.clone(),
        url: String::new(),
        site: String::new(),
    }
}

/// The rows with the commands that match (suggest.ts): the one named exactly ahead of the pages, the others after the
/// search.
pub fn with_actions(
    mut items: Vec<Suggestion>,
    lead: Option<&BarAction>,
    after: &[BarAction],
) -> Vec<Suggestion> {
    let first = items
        .iter()
        .position(|s| !matches!(s, Suggestion::Emoji { .. } | Suggestion::Calc { .. }))
        .unwrap_or(items.len());
    let search = items[first..]
        .iter()
        .position(|s| {
            matches!(
                s,
                Suggestion::Search {
                    suggested: false,
                    ..
                }
            )
        })
        // A past search can absorb the typed row. Related actions still go below it.
        .map_or((first + 1).min(items.len()), |i| first + i + 1);
    items.splice(search..search, after.iter().map(action_row));
    items.splice(first..first, lead.map(action_row));
    items.truncate(ROW_LIMIT as usize);
    items
}

/// A link as Markdown (markdownLink).
pub fn markdown_link(title: &str, url: &str) -> String {
    let title = title.replace('[', "\\[").replace(']', "\\]");
    format!("[{title}]({url})")
}

/// A row as a Markdown link, titled as the row shows it.
pub fn row_markdown_link(row: &Suggestion) -> Option<String> {
    row_url(row).map(|url| markdown_link(&title_of(row), &url))
}

/// The address a row opens, when it has one.
pub fn row_url(row: &Suggestion) -> Option<String> {
    match row {
        Suggestion::Create { id, .. } if id.starts_with(ACTION) => None,
        Suggestion::Page { url, .. }
        | Suggestion::Search { url, .. }
        | Suggestion::Create { url, .. }
        | Suggestion::Result { url, .. } => Some(url.clone()),
        _ => None,
    }
}

/// A visited page the bar can forget (rowActions.ts forgettable): open tabs close instead, cleaned up ones restore.
pub fn forgettable(row: &Suggestion) -> bool {
    matches!(
        row,
        Suggestion::Page {
            tab_id: None,
            cleaned_id: None,
            visited: true,
            ..
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use bay_core::input::site_search::find_scope;
    use bay_core::input::suggest::SuggestEngine;
    use bay_state::{
        JsNumber,
        store::{CreateWindow, Settings},
    };

    fn visit(url: &str) -> HistoryEntry {
        HistoryEntry {
            url: url.into(),
            title: String::new(),
            favicon: None,
            visits: JsNumber(3.),
            last_visit: JsNumber(1000.),
            visit_times: None,
        }
    }

    fn options() -> SuggestOptions {
        let engine = Settings::default().search_engine();
        SuggestOptions {
            limit: ROW_LIMIT,
            remote_limit: 8,
            pages_ahead: 8,
            now: 1000.,
            engine: SuggestEngine {
                name: engine.name,
                url: engine.url,
            },
            website_first: true,
            remote: vec![],
            current_tab_id: None,
            current_url: None,
            calculator_enabled: true,
        }
    }

    #[test]
    fn completion_needs_a_clear_recent_prefix() {
        let mut opts = options();
        opts.now = 225. * 86400000.;
        let make = |terms: &[(&str, f64, f64)]| {
            let mut source = CommandBarSource::default();
            let visits: Vec<_> = terms
                .iter()
                .map(|&(query, count, days)| {
                    let mut entry = visit(&format!("https://google.com/search?q={query}"));
                    entry.visits = JsNumber(count);
                    entry.last_visit = JsNumber(opts.now - days * 86400000.);
                    entry
                })
                .collect();
            source.add_history(
                &visits,
                &SearchTemplates::new(Settings::default().search_engines()),
            );
            source
        };
        let old = make(&[("weather+in+tokyo", 1., 224.)]);
        let result = old.suggest("weat", &opts);
        assert!(result.completion.is_empty());
        assert!(result.items.iter().any(|r| old.search(r).is_some()));
        let close = make(&[("weather+in+tokyo", 3., 1.), ("weather+in+paris", 3., 2.)]);
        assert!(close.suggest("weat", &opts).completion.is_empty());
        let clear = make(&[("weather+in+tokyo", 8., 1.), ("weather+in+paris", 1., 2.)]);
        assert_eq!(clear.suggest("weat", &opts).completion, "her in tokyo");
        assert!(clear.suggest("tokyo", &opts).completion.is_empty());
        let accented = make(&[("caf%C3%A9+menu", 8., 1.)]);
        let result = accented.suggest("cafe", &opts);
        assert_eq!(title_of(&result.items[0]), "café menu");
        assert!(result.completion.is_empty());
    }

    #[test]
    fn predictions_are_visible_and_plain_searches_share_one_destination() {
        let mut opts = options();
        opts.remote = vec!["walking dead episode 1".into(), "walking dead cast".into()];
        let mut source = CommandBarSource::default();
        let mut entries: Vec<_> = (1..=9)
            .map(|number| {
                visit(&format!(
                    "https://google.com/search?q=walking+dead+episode+{number}"
                ))
            })
            .collect();
        entries.extend([
            visit("https://google.com/search?q=walking+dead+episode+1&udm=2"),
            visit("https://google.com/search?q=walking+dead+episode+1&filter=0"),
            visit("https://duckduckgo.com/?q=walking+dead+episode+1"),
        ]);
        source.add_history(
            &entries,
            &SearchTemplates::new(Settings::default().search_engines()),
        );
        let rows = source.suggest("walking dea", &opts).items;
        let prediction = rows
            .iter()
            .position(|r| {
                matches!(
                    r,
                    Suggestion::Search {
                        suggested: true,
                        ..
                    }
                )
            })
            .unwrap();
        assert!(prediction <= 3);
        for query in ["walking dea", "walking dead episode 1"] {
            let rows = source.suggest(query, &opts).items;
            assert_eq!(
                rows.iter()
                    .filter(|r| title_of(r) == "walking dead episode 1")
                    .count(),
                4
            );
        }
    }

    #[test]
    fn first_history_search_completes_only_the_missing_words() {
        let url = "https://www.google.com/search?q=walking+dead%20season+11+subtitles&client=old";
        let mut source = CommandBarSource::default();
        source.add_history(
            &[visit(url)],
            &SearchTemplates::new(Settings::default().search_engines()),
        );
        let mut options = options();
        let typed = "Walking dea";
        for remote in [vec![], vec!["walking dead cast".into()]] {
            options.remote = remote;
            let result = source.suggest(typed, &options);
            assert_eq!(row_url(&result.items[0]).as_deref(), Some(url));
            assert_eq!(result.completion, "d season 11 subtitles");
            assert!(source.suggest("season", &options).completion.is_empty());
            assert!(
                source
                    .suggest(&title_of(&result.items[0]), &options)
                    .completion
                    .is_empty()
            );
        }
        options.website_first = false;
        let result = source.suggest(typed, &options);
        assert!(result.completion.is_empty());
        let rows = result.items;
        assert_eq!(
            fill_text(&rows[1], source.search(&rows[1])).as_deref(),
            Some("walking dead season 11 subtitles")
        );
    }

    #[test]
    fn tracking_variants_share_a_row_and_forget_keeps_other_filters_and_engines() {
        let mut b = Browser::new(|raw, _| raw.to_owned(), crate::clock::now_ms);
        let window = b.create_window(CreateWindow::default());
        let space = b.windows[&window].space_id.clone();
        let newest = "https://google.com/search?q=red+pandas&client=chrome";
        let mut visits = vec![visit(newest)];
        for i in 0..30 {
            visits.push(visit(&format!(
                "https://www.google.com/search?utm_source={i}&q=red%20pandas&sclient=test"
            )));
        }
        visits[1].favicon = Some("saved-icon".into());
        visits.extend([
            visit("https://google.com/search?q=red+pandas&udm=2"),
            visit("https://google.com/search?q=red+pandas&tbm=vid"),
            visit("https://duckduckgo.com/?q=red+pandas"),
        ]);
        b.set_history_view(&b.engine_profile(&space), visits);
        let source = suggestion_source(&b, &window);
        let rows = source.suggest("red pan", &options()).items;
        let searches: Vec<_> = rows.iter().filter_map(|row| source.search(row)).collect();
        assert_eq!(searches.len(), 4);
        let group = source.search(&rows[0]).unwrap();
        assert_eq!(group.urls.len(), 31);
        assert!(
            matches!(&rows[0], Suggestion::Page { favicon: Some(icon), .. } if icon == "saved-icon")
        );
        assert_eq!(row_url(&rows[0]).as_deref(), Some(newest));
        assert_eq!(
            row_markdown_link(&rows[0]),
            Some(format!("[red pandas]({newest})"))
        );
        assert_eq!(group.engine, "Google");
        assert_eq!(group.filter, None);
        assert!(searches.iter().any(|g| g.filter == Some("Images")));
        assert!(searches.iter().any(|g| g.filter == Some("Videos")));
        b.remove_history(&space, &group.urls);
        assert!(source.history_shrank(&b, &window));
        let refreshed = suggestion_source(&b, &window);
        assert_eq!(refreshed.searches.len(), 3);
        assert!(refreshed.search_key(newest).is_none());
        let private = b.create_window(CreateWindow {
            incognito: true,
            ..Default::default()
        });
        let private_profile = b.engine_profile(&b.windows[&private].space_id);
        b.set_history_view(&private_profile, vec![visit(newest)]);
        assert!(
            suggestion_source(&b, &private)
                .suggestions
                .history
                .is_empty()
        );
    }

    #[test]
    fn tab_search_folds_all_fields_across_windows_and_excludes_private_tabs() {
        let mut b = Browser::new(|raw, _| raw.to_owned(), crate::clock::now_ms);
        let first = b.create_window(CreateWindow::default());
        let second = b.create_window(CreateWindow::default());
        let private = b.create_window(CreateWindow {
            incognito: true,
            ..Default::default()
        });
        let spaces = [
            b.windows[&first].space_id.clone(),
            b.create_space("Work", None, None, None, None),
            b.create_space("Study", None, None, None, None),
        ];
        for i in 0..81 {
            let window = if i == 80 {
                &private
            } else if i % 2 == 0 {
                &first
            } else {
                &second
            };
            let id = b
                .new_tab(
                    window,
                    bay_state::store::NewTab {
                        url: Some(format!("https://example.org/{i}")),
                        space_id: Some(spaces[i % 3].clone()),
                        background: true,
                        ..Default::default()
                    },
                )
                .unwrap();
            let tab = &mut b.tabs[&id];
            tab.title = "Cafe\u{301} 東京".into();
            tab.custom_title = Some("Résumé 🦊".into());
            tab.last_active_at.0 = i as f64;
            if i == 0 {
                tab.window_id.clear();
            }
        }
        let query = "CAFE 東京 resume 🦊 example";
        let found = matching_tabs(&b, &first, query);
        assert_eq!(found.len(), 80);
        assert_eq!(found[40].last_active_at.0, 39.);
        assert_eq!(found[79].last_active_at.0, 0.);
        let target = found[0].id.clone();
        let hidden = matching_tabs(&b, &private, query);
        assert_eq!(hidden.len(), 1);
        let secret = hidden[0].id.clone();
        assert!(!switch_to_tab(&mut b, &first, &secret));
        assert!(switch_to_tab(&mut b, &first, &target));
        assert_eq!(b.active_tab_id_ref(&second, None), Some(target.as_str()));
    }

    #[test]
    fn new_tab_panel_switches_to_a_folder_pin_in_place() {
        let mut b = Browser::new(|raw, _| raw.to_owned(), crate::clock::now_ms);
        let window = b.create_window(CreateWindow {
            url: Some("https://example.org/tools".into()),
            ..Default::default()
        });
        let pin = b.active_tab_id(&window, None).unwrap();
        let folder = b
            .new_pinned_folder(
                &window,
                std::slice::from_ref(&pin),
                "Tools",
                None,
                None,
                None,
            )
            .unwrap();
        b.tabs[&pin].title = "Karabiner Elements".into();
        b.tabs[&pin].custom_title = Some("Keyboard".into());
        let other = b.new_tab(&window, Default::default()).unwrap();
        let order = b.view_tab_ids(&window, None);
        let opts = SuggestOptions {
            current_tab_id: Some(other.clone()),
            ..options()
        };

        let switch = |b: &mut Browser, query: &str| {
            b.open_new_tab_panel(&window, None);
            let rows = suggestion_source(b, &window).suggest(query, &opts).items;
            let (row, target) = rows
                .iter()
                .find_map(|row| Disposition::Current.tab_target(row).map(|id| (row, id)))
                .expect("Switch to Tab result");
            assert_eq!(target, pin);
            assert_eq!(Disposition::NewTab.tab_target(row), None);
            assert_eq!(Disposition::NewWindow.tab_target(row), None);
            assert!(switch_to_tab(b, &window, target));

            assert!(!b.window_ui[&window].panel.open);
            assert_eq!(b.active_tab_id_ref(&window, None), Some(pin.as_str()));
            assert_eq!(b.tabs.len(), 2);
            assert_eq!(b.view_tab_ids(&window, None), order);
            let tab = &b.tabs[&pin];
            assert!(tab.is_loaded() && !tab.is_unloaded() && tab.is_row());
            assert_eq!(tab.folder_id.as_ref(), Some(&folder));
            assert_eq!(tab.custom_title.as_deref(), Some("Keyboard"));
        };

        let original = b.tabs[&pin].navigation.clone();
        switch(&mut b, "karabiner");
        assert_eq!(b.tabs[&pin].navigation, original);

        b.activate(&other, Some(&window));
        b.close_tab(&pin);
        assert!(b.tabs[&pin].is_unloaded());
        switch(&mut b, "https://example.org/tools");
        let tab = &b.tabs[&pin];
        assert_eq!(tab.navigation.as_ref().unwrap().url, tab.url);

        b.activate(&other, Some(&window));
        b.close_tab(&pin);
        b.tabs[&pin].wake_adopt_id = Some("restore:page".into());
        switch(&mut b, "example.org");
        assert_eq!(b.tabs[&pin].adopt_id.as_deref(), Some("restore:page"));
    }

    #[test]
    fn a_tab_on_an_older_search_variant_keeps_its_identity_and_icon() {
        let older = "https://www.google.com/search?q=red+pandas&client=old";
        let newer = "https://www.google.com/search?q=red%20pandas&client=new";
        let templates = SearchTemplates::new(Settings::default().search_engines());
        let mut source = CommandBarSource::default();
        source.add_history(&[visit(newer), visit(older)], &templates);
        source.suggestions.tabs.push(SuggestTab {
            id: "existing".into(),
            url: older.into(),
            title: "red pandas - Google Search".into(),
            favicon: Some("tab-icon".into()),
            custom_title: None,
            pinned_url: None,
            last_active_at: None,
        });
        let rows = source.suggest("red pan", &options()).items;
        assert_eq!(
            rows.iter()
                .filter(|r| matches!(r, Suggestion::Page { .. }))
                .count(),
            1
        );
        assert!(matches!(&rows[0], Suggestion::Page {
            tab_id: Some(id), favicon: Some(icon), ..
        } if id == "existing" && icon == "tab-icon"));
        assert_eq!(row_url(&rows[0]).as_deref(), Some(newer));
        let pasted = source.suggest(older, &options()).items;
        assert_eq!(row_url(&pasted[0]).as_deref(), Some(older));
        assert!(same_destination(&rows[0], &pasted[0], Some(&source)));
    }

    #[test]
    fn a_search_can_itself_be_an_address_or_end_with_a_slash() {
        let mut source = CommandBarSource::default();
        source.add_history(
            &[
                visit("https://google.com/search?q=https://docs.example/guide"),
                visit("https://google.com/search?q=https://docs.example/guide/"),
                visit("https://secret:password@docs.example/guide?token=unknown"),
            ],
            &SearchTemplates::new(Settings::default().search_engines()),
        );
        let rows = source.suggest("guide", &options()).items;
        let words: Vec<_> = rows
            .iter()
            .filter(|row| source.search(row).is_some())
            .map(title_of)
            .collect();
        assert_eq!(
            words,
            ["https://docs.example/guide", "https://docs.example/guide/"]
        );
        assert!(source.suggest("secr", &options()).completion.is_empty());
        assert_eq!(
            page_address("file:///guide?token=private#section"),
            "/guide"
        );
    }

    #[test]
    fn the_selected_page_shows_its_full_destination_without_credentials() {
        let url = "https://name:password@docs.example:8000/guide?q=rust#part";
        assert_eq!(footer_address(url), "docs.example:8000/guide?q=rust#part");
        assert_eq!(page_address(url), "docs.example:8000/guide");
    }

    #[test]
    fn custom_fragment_searches_are_distinct_and_ordinary_addresses_hide_private_parts() {
        let mut settings = Settings::default();
        settings.set("customSearchUrl", "https://search.example/#find=%s");
        let mut source = CommandBarSource::default();
        let visits = [
            visit("https://search.example/#find=caf%C3%A9%20C%2B%2B"),
            visit("https://search.example/#find=caf%C3%A9%20tea"),
            visit("https://name:pass@docs.example:8000/guide?token=private#part"),
        ];
        source.add_history(&visits, &SearchTemplates::new(settings.search_engines()));
        let rows = source.suggest("café ", &options()).items;
        let terms: Vec<_> = rows
            .iter()
            .filter_map(|r| source.search(r).and_then(|g| fill_text(r, Some(g))))
            .collect();
        assert!(terms.contains(&"café C++".to_string()));
        assert!(terms.contains(&"café tea".to_string()));
        let rows = source.suggest("guide", &options()).items;
        let page = rows
            .iter()
            .find(|r| matches!(r, Suggestion::Page { .. }))
            .unwrap();
        assert_eq!(title_of(page), "docs.example:8000/guide");
        assert_eq!(
            fill_text(page, None).as_deref(),
            Some("docs.example:8000/guide")
        );
        assert_eq!(row_url(page).unwrap(), visits[2].url);
    }

    #[test]
    fn actions_are_inserted_around_the_primary_search_and_have_no_address() {
        let row = Suggestion::Search {
            query: "test".into(),
            url: "https://test.example/".into(),
            engine: "example".into(),
            suggested: false,
        };
        let action = |id: &str| BarAction {
            id: id.into(),
            title: id.into(),
            icon: String::new(),
            hint: None,
            keywords: vec![],
        };
        let rows = with_actions(vec![row.clone()], Some(&action("first")), &[action("last")]);
        assert_eq!(
            rows.iter().map(title_of).collect::<Vec<_>>(),
            ["first", "test", "last"]
        );
        assert_eq!(row_url(&rows[0]), None);
        assert!(same_destination(&rows[1], &row, None));
        assert!(!same_destination(&rows[0], &rows[2], None));
        let many = vec![row; ROW_LIMIT as usize];
        assert_eq!(
            with_actions(many, Some(&action("first")), &[]).len(),
            ROW_LIMIT as usize
        );
    }

    #[test]
    fn completion_strips_web_schemes_and_top_result_escapes_the_query() {
        assert_eq!(strip_scheme("HTTPS://bay.example/a"), "bay.example/a");
        assert_eq!(strip_scheme("bay://history"), "bay://history");
        assert_eq!(
            top_result_url("  a+b & c  "),
            "https://duckduckgo.com/?q=%5Ca%2Bb%20%26%20c"
        );
    }

    #[test]
    fn scoped_submission_does_not_require_remote_suggestions() {
        let scope = find_scope("gh", &[], Vec::new).unwrap();
        let rows = scoped_rows(&scope, "rust", "https://google.com/search?q=%s", Vec::new());
        assert!(
            matches!(&rows[0], Suggestion::Search { query, url, suggested: false, .. }
            if query == "rust" && url == "https://github.com/search?q=rust")
        );
    }

    #[test]
    fn local_commands_replace_the_navigation_completion_and_late_rows_keep_the_default() {
        let mut source = CommandBarSource::default();
        source.add_history(
            &[visit("https://settings.example/")],
            &SearchTemplates::new(vec![]),
        );
        let result = source.suggest("settings", &options());
        assert_eq!(result.completion, ".example");
        let action = BarAction {
            id: "settings".into(),
            title: "Settings".into(),
            icon: String::new(),
            hint: None,
            keywords: vec![],
        };
        let rows = source.with_commands(result.clone(), Some(&action), &[]);
        assert!(rows.completion.is_empty());
        let mut late = result.items.clone();
        source.preserve_rows(&mut late, Some(&rows.items[0]), rows.items.get(2));
        assert_eq!(late, rows.items);
        let merged = with_actions(vec![result.items[0].clone()], None, &[action]);
        assert_eq!(merged[0], result.items[0]);
    }

    #[test]
    fn cancelled_attempt_cannot_finish_a_retry() {
        let mut requests = SuggestionRequests::default();
        requests.update(Some("panel"), None, "test", true);
        let first = requests.begin().unwrap();
        assert!(requests.finish(first));
        let retry = requests.begin().unwrap();
        assert!(!requests.finish(first));
        assert!(requests.finish(retry));
    }

    #[test]
    fn old_scoped_or_disabled_requests_cannot_publish() {
        let wiki = find_scope("wikipedia", &[], Vec::new).unwrap();
        let youtube = find_scope("youtube", &[], Vec::new).unwrap();
        let mut requests = SuggestionRequests::default();
        requests.update(Some("panel"), Some(&wiki), "rust", false);
        assert!(
            requests.begin().is_none(),
            "private or disabled suggestions send nothing"
        );
        requests.update(Some("panel"), Some(&wiki), "rust", true);
        let old = requests.begin().unwrap();
        requests.update(Some("panel"), None, "rust", true);
        requests.update(Some("panel"), Some(&youtube), "rust", true);
        let current = requests.begin().unwrap();
        assert!(!requests.finish(old));
        assert!(
            requests.finish(current),
            "an old reply leaves the newer request intact"
        );
        let old = requests.begin().unwrap();
        requests.update(Some("panel"), Some(&youtube), "rust", false);
        requests.update(Some("panel"), Some(&youtube), "rust", true);
        assert!(
            !requests.finish(old),
            "turning suggestions off invalidates pending answers"
        );
        let old = requests.begin().unwrap();
        requests.update(Some("panel"), None, "rust", true);
        requests.update(Some("panel"), Some(&youtube), "rust", true);
        assert!(
            !requests.finish(old),
            "leaving and reentering the same scope starts a new request"
        );
        let old = requests.begin().unwrap();
        requests.update(Some("new-panel"), Some(&youtube), "rust", true);
        assert!(
            !requests.finish(old),
            "a reopened panel cannot use an old reply"
        );
    }

    #[test]
    fn return_waits_for_suggestions_once_and_only_for_the_same_search() {
        let mut requests = SuggestionRequests::default();
        requests.update(Some("panel"), None, "!wiki rust", true);
        requests.hold(Disposition::Current, false);
        assert_eq!(requests.take_held(), None, "nothing is awaited yet");

        let reply = requests.begin().unwrap();
        requests.hold(Disposition::Current, false);
        requests.hold(Disposition::NewTab, true);
        assert!(!requests.update(Some("panel"), None, "!wiki rust", true));
        assert!(requests.finish(reply));
        assert_eq!(requests.take_held(), Some((Disposition::NewTab, true)));
        assert_eq!(requests.take_held(), None);

        for (session, query, enabled) in [
            (Some("panel"), "!wiki rusty", true),
            (Some("reopened"), "!wiki rust", true),
            (None, "!wiki rust", false),
        ] {
            requests.update(Some("panel"), None, "!wiki rust", true);
            requests.begin().unwrap();
            requests.hold(Disposition::Current, false);
            requests.update(session, None, query, enabled);
            requests.update(Some("panel"), None, "!wiki rust", true);
            let reply = requests.begin().unwrap();
            assert!(requests.finish(reply));
            assert_eq!(requests.take_held(), None);
        }
    }

    #[test]
    fn empty_searching_unmatched_and_failed_each_have_their_own_words() {
        fn say(place: Place, typed: &str, rows: &[Suggestion], asked: Asked) -> Option<String> {
            Message::of(place, typed, rows, asked).map(|message| message.text())
        }
        fn text(place: Place, typed: &str, asked: Asked) -> String {
            say(place, typed, &[], asked).unwrap()
        }
        let (site, plugin) = (Place::Site("YouTube"), Place::Plugin("wiki"));
        assert_eq!(text(Place::Tabs, "", Asked::Nothing), "No open tabs");
        assert_eq!(
            text(Place::Tabs, "zzqq", Asked::Nothing),
            "No open tabs match “zzqq”"
        );
        assert_eq!(text(site, "", Asked::Nothing), "Type to search YouTube");
        for (place, name) in [(site, "YouTube"), (plugin, "wiki")] {
            assert_eq!(
                text(place, "a", Asked::Loading),
                format!("Searching {name}…")
            );
            assert_eq!(
                text(place, "a", Asked::Answered),
                format!("No suggestions from {name}")
            );
            assert_eq!(
                text(place, "a", Asked::Failed),
                format!("Couldn’t load suggestions from {name}")
            );
            let typed = search_row("a", "one.example", false);
            assert_eq!(say(place, "a", &[], Asked::Nothing), None);
            assert!(say(place, "a", std::slice::from_ref(&typed), Asked::Failed).is_some());
            let found = [typed, search_row("ab", "one.example", true)];
            assert_eq!(say(place, "a", &found, Asked::Failed), None);
        }
        assert!(say(Place::Web, "", &[], Asked::Nothing).is_some());
        assert_eq!(
            say(Place::Web, "a", &[], Asked::Failed),
            None,
            "nobody asked for ordinary predictions"
        );
    }

    #[test]
    fn search_tabs_offers_the_web_only_without_a_match_until_it_is_chosen() {
        assert!(offers_web_search("zzqq", 0, 0, false));
        assert!(!offers_web_search("", 0, 0, false));
        assert!(!offers_web_search("zzqq", 1, 0, false));
        assert!(!offers_web_search("zzqq", 0, 1, false));
        assert!(
            offers_web_search("zzqq", 0, 1, true),
            "a late match from another device leaves the selected search"
        );
        assert_eq!(web_search_title("zzqq"), "Search the web for “zzqq”");
    }

    fn search_row(words: &str, engine: &str, suggested: bool) -> Suggestion {
        Suggestion::Search {
            query: words.into(),
            url: format!("https://{engine}/?q={words}"),
            engine: engine.into(),
            suggested,
        }
    }

    fn page(url: &str, tab_id: Option<&str>) -> Suggestion {
        Suggestion::Page {
            url: url.into(),
            title: String::new(),
            favicon: None,
            tab_id: tab_id.map(str::to_owned),
            cleaned_id: None,
            bookmarked: false,
            visited: tab_id.is_none(),
            location: None,
        }
    }

    #[test]
    fn tab_identity_survives_navigation_but_never_transfers_to_a_duplicate_url() {
        let selected = page("https://one.example/", Some("one"));
        let duplicate = page("https://one.example/", Some("two"));
        let moved = page("https://two.example/", Some("one"));
        assert_eq!(
            kept_row(&[duplicate.clone(), moved], Some(&selected), None),
            Some(1)
        );
        assert_eq!(kept_row(&[duplicate], Some(&selected), None), None);
    }

    #[test]
    fn late_rows_keep_what_return_opens() {
        let source = CommandBarSource::default();
        let typed = search_row("rust", "one.example", false);
        let prediction = search_row("rust book", "one.example", true);
        let better = page("https://rust.example/", None);

        // A page that now ranks first goes under the row Return already opens.
        let mut rows = vec![better.clone(), typed.clone()];
        source.preserve_rows(&mut rows, Some(&typed), Some(&typed));
        assert_eq!(rows, [typed.clone(), better.clone()]);
        assert_eq!(kept_row(&rows, Some(&typed), None), Some(0));

        // A selected prediction the new answer leaves out stays, even when the list is full.
        let mut rows = vec![better.clone(); ROW_LIMIT as usize];
        keep_selected(&mut rows, Some(&prediction), None);
        assert_eq!(rows.len(), ROW_LIMIT as usize);
        assert_eq!(
            kept_row(&rows, Some(&prediction), None),
            Some(ROW_LIMIT as usize - 1)
        );

        // Nothing selected stays so, and a row that's gone never hands Return to its neighbor.
        assert_eq!(kept_row(&rows, None, None), None);
        assert_eq!(
            kept_row(std::slice::from_ref(&better), Some(&prediction), None),
            None
        );

        // Another engine: the typed words are still what's searched for.
        let other = search_row("rust", "two.example", false);
        let rows = [better, other];
        assert_eq!(kept_row(&rows, Some(&typed), None), Some(1));
        assert_eq!(typed_row(&rows), Some(1));
    }

    #[test]
    fn a_kept_row_must_still_lead_somewhere() {
        let mut source = CommandBarSource::default();
        source.suggestions.tabs.push(SuggestTab {
            id: "open".into(),
            url: "https://tab.example/".into(),
            title: String::new(),
            favicon: None,
            custom_title: None,
            pinned_url: None,
            last_active_at: None,
        });
        let kept = |row: &Suggestion, rows: &[Suggestion], cleared| {
            source.still_offered(row, rows, cleared).is_some()
        };
        let tab = |id| page("https://tab.example/", Some(id));
        assert!(kept(&tab("open"), &[], false));
        assert!(!kept(&tab("closed"), &[], false));
        let visited = page("https://seen.example/", None);
        assert!(kept(&visited, &[], false));
        assert!(
            !kept(&visited, &[], true),
            "cleared history isn't shown again"
        );
        assert!(kept(&visited, std::slice::from_ref(&visited), true));
        let action = action_row(&BarAction {
            id: "extension:gone".into(),
            title: "Gone".into(),
            icon: String::new(),
            hint: None,
            keywords: vec![],
        });
        assert!(!kept(&action, &[], false));
        assert!(kept(&action, std::slice::from_ref(&action), false));
        let remote = Suggestion::Result {
            title: "Reader".into(),
            detail: "Laptop".into(),
            image: None,
            url: "https://reader.example/".into(),
        };
        assert!(!kept(&remote, &[], false), "a removed peer stays gone");
    }

    #[test]
    fn source_freshness_reuses_pool_across_unrelated_edits_and_refreshes_tabs() {
        let mut b = Browser::new(|raw, _| raw.to_owned(), crate::clock::now_ms);
        let window = b.create_window(CreateWindow::default());
        let space = b.windows[&window].space_id.clone();
        let profile = b.engine_profile(&space);
        b.set_history_view(&profile, vec![visit("https://rust-lang.org/learn")]);
        let mut source = suggestion_source(&b, &window);
        assert_eq!(source.freshness(&b, &window), SourceFreshness::Fresh);
        let first_rows = source.suggest("rust", &options()).items;
        assert!(
            first_rows
                .iter()
                .any(|row| row_url(row).as_deref() == Some("https://rust-lang.org/learn"))
        );

        // Unrelated live/UI state changes keep the source completely Fresh.
        b.window_ui
            .entry(window.clone())
            .or_default()
            .downloads_open = true;
        assert_eq!(source.freshness(&b, &window), SourceFreshness::Fresh);

        // Opening or updating a tab in the space only marks TabsChanged and refreshes tabs without losing history.
        let tab_id = b
            .new_tab(
                &window,
                bay_state::store::NewTab {
                    url: Some("https://docs.rs/gpui".into()),
                    space_id: Some(space.clone()),
                    background: true,
                    ..Default::default()
                },
            )
            .unwrap();
        b.tabs[&tab_id].title = "gpui docs".into();
        assert_eq!(source.freshness(&b, &window), SourceFreshness::TabsChanged);
        source.refresh_tabs(&b, &window);
        assert_eq!(source.freshness(&b, &window), SourceFreshness::Fresh);
        assert!(source.knows_host("docs.rs"));
        assert!(source.knows_host("rust-lang.org"));
        let refreshed_rows = source.suggest("gpui", &options()).items;
        assert!(refreshed_rows.iter().any(|row| matches!(
            row,
            Suggestion::Page {
                tab_id: Some(id), ..
            } if id == &tab_id
        )));

        // Switching current_tab_id reuses the pool via in-place refresh_tabs.
        let mut current_opts = options();
        current_opts.current_tab_id = Some(tab_id.clone());
        let without_current = source.suggest("gpui", &current_opts).items;
        assert!(!without_current.iter().any(|row| matches!(
            row,
            Suggestion::Page {
                tab_id: Some(id), ..
            } if id == &tab_id
        )));

        // History, bookmark, or custom search engine edits mark the pool Stale.
        b.remove_history(&space, &["https://rust-lang.org/learn".into()]);
        assert_eq!(source.freshness(&b, &window), SourceFreshness::Stale);

        let source = suggestion_source(&b, &window);
        assert_eq!(source.freshness(&b, &window), SourceFreshness::Fresh);
        b.add_bookmark(&space, "https://example.org/bm", "BM", None, None, None);
        assert_eq!(source.freshness(&b, &window), SourceFreshness::Stale);

        let source = suggestion_source(&b, &window);
        assert_eq!(source.freshness(&b, &window), SourceFreshness::Fresh);
        b.update_settings([(
            "customSearchUrl".into(),
            serde_json::json!("https://custom.example/?q=%s"),
        )]);
        assert_eq!(source.freshness(&b, &window), SourceFreshness::Stale);
    }
}
