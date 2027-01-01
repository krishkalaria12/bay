//! The rows under the search field, ranked as the desktop ranks them: the typed address or a matching site first,
//! the search, open tabs, history, bookmarks and archived tabs by match and frecency, the engine's suggestions, and
//! the calculator, emoji and quick-create rows. Sites to search and bangs are added over these by the phone's
//! search field (`search_field.rs`). Phone commands are matched separately in `mobile_commands.rs`.

use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use super::calc::calculate;
use super::emoji::find_emoji;
use super::engines::search_url;
use super::quick_create::{QuickCreate, match_quick_create};
use super::url::{fixup_url, host_of, url_for_display};
use super::{Pattern, pattern};
use crate::js;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct SuggestTab {
    pub id: String,
    pub url: String,
    pub title: String,
    pub favicon: Option<String>,
    #[serde(default)]
    pub custom_title: Option<String>,
    #[serde(default)]
    pub pinned_url: Option<String>,
    #[serde(default)]
    pub last_active_at: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct SuggestHistory {
    pub url: String,
    pub title: String,
    pub favicon: Option<String>,
    pub visits: f64,
    pub last_visit: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Record)]
pub struct SuggestBookmark {
    pub url: String,
    pub title: String,
    pub favicon: Option<String>,
}

/// A tab put away in the archive: a row for one restores it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct SuggestArchived {
    pub id: String,
    pub url: String,
    pub title: String,
    pub favicon: Option<String>,
    pub closed_at: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, uniffi::Record)]
pub struct SuggestionSource {
    pub tabs: Vec<SuggestTab>,
    pub history: Vec<SuggestHistory>,
    #[serde(default)]
    pub bookmarks: Vec<SuggestBookmark>,
    #[serde(default)]
    pub cleaned: Vec<SuggestArchived>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Record)]
pub struct SuggestEngine {
    pub name: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SuggestOptions {
    pub limit: u32,
    /// The engine's suggestions, at most.
    pub remote_limit: u32,
    /// Upper bound on local pages before predictions. Search-like queries use at most two.
    pub pages_ahead: u32,
    pub now: f64,
    pub engine: SuggestEngine,
    /// Whether a matching page comes before the search (`true`) or after it.
    pub website_first: bool,
    pub remote: Vec<String>,
    pub current_tab_id: Option<String>,
    pub current_url: Option<String>,
    pub calculator_enabled: bool,
}

/// A bookmark's place: its space, and the folder it's in ("" at the top of the space's bookmarks).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct BookmarkPlace {
    pub space_id: String,
    pub folder: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, uniffi::Enum)]
#[serde(
    tag = "kind",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub enum Suggestion {
    Page {
        url: String,
        title: String,
        favicon: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        tab_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        cleaned_id: Option<String>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        bookmarked: bool,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        visited: bool,
        /// Where the page is saved as a bookmark, filled in by the phone's search field.
        #[serde(skip_serializing_if = "Option::is_none")]
        location: Option<BookmarkPlace>,
    },
    Search {
        query: String,
        url: String,
        engine: String,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        suggested: bool,
    },
    Calc {
        expression: String,
        value: String,
        url: String,
    },
    Emoji {
        value: String,
        name: String,
    },
    Create {
        id: String,
        title: String,
        url: String,
        site: String,
    },
    /// "Search IMDb": a site the typed text names. Choosing it turns the field into the site's chip.
    Scope {
        scope: super::site_search::SearchScope,
    },
    /// A result from the site being searched (an IMDb title, a Wikipedia article), opened directly.
    Result {
        title: String,
        detail: String,
        image: Option<String>,
        url: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, uniffi::Record)]
pub struct SuggestionResult {
    pub items: Vec<Suggestion>,
    /// What the field fills in after the typed text, selected.
    pub completion: String,
}

const DAY: f64 = 86_400_000.0;

#[inline]
fn http_origin(url: &str) -> Option<&str> {
    let prefix_len = ["https://", "http://"]
        .into_iter()
        .find(|scheme| {
            url.get(..scheme.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
        })?
        .len();
    let rest = &url[prefix_len..];
    let host_len = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    (host_len > 0).then(|| &url[..prefix_len + host_len])
}

/// An address as the rows show it.
#[uniffi::export]
pub fn display_url(url: &str) -> String {
    let mut shown = url_for_display(url);
    if shown.ends_with('/') {
        shown.pop();
    }
    shown
}

fn page_key(url: &str) -> String {
    page_key_ref(url).to_owned()
}

fn page_key_ref(url: &str) -> &str {
    let without_hash = match url.find('#') {
        Some(at) if !url[at..].contains('\n') => &url[..at],
        _ => url,
    };
    without_hash.strip_suffix('/').unwrap_or(without_hash)
}

/// Addresses the rows show alike: `page_key` without its http(s):// and "www.". A typed address and what opens stay
/// exact; this only folds rows that can't be told apart.
fn look_key(url: &str) -> String {
    look_key_ref(url).to_owned()
}

fn look_key_ref(url: &str) -> &str {
    let key = page_key_ref(url);
    http_origin(key).map_or(key, |_| {
        let rest = key.split_once("://").map_or("", |(_, rest)| rest);
        rest.strip_prefix("www.").unwrap_or(rest)
    })
}

/// Matching may ignore accents. Display and inline completion always use the original string.
pub fn fold_for_match(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    text.nfkd()
        .flat_map(char::to_lowercase)
        .filter(|c| !is_combining_mark(*c))
        .collect()
}

struct PageText {
    key: String,
    shown: String,
    shown_lower: String,
    title_lower: String,
    host: String,
    origin: Option<String>,
}

impl PageText {
    fn new(url: &str, title: &str, key: String) -> Self {
        let shown = display_url(url);
        let shown_lower = fold_for_match(&shown);
        let host = if shown.is_ascii() {
            host_part(&shown_lower).to_owned()
        } else {
            host_part(&shown).to_lowercase()
        };
        Self {
            key,
            shown_lower,
            host,
            origin: http_origin(url).map(str::to_owned),
            shown,
            title_lower: fold_for_match(title),
        }
    }
}

struct Candidate {
    url: String,
    title: String,
    favicon: Option<String>,
    visits: f64,
    last_visit: f64,
    bookmarked: bool,
    tab_id: Option<String>,
    cleaned_id: Option<String>,
    text: PageText,
}

struct Pool {
    list: Vec<Candidate>,
    by_key: HashMap<String, usize>,
    /// The first page of each `look_key`.
    by_look: HashMap<String, usize>,
}

/// History first (each page once), then bookmarks not in the history.
fn pool(
    history: &[SuggestHistory],
    bookmarks: &[SuggestBookmark],
    key: &dyn Fn(&str) -> String,
) -> Pool {
    use std::collections::hash_map::Entry;
    // Build in display order. Overlapping bookmarks only mark the winning
    // history row, so they don't need another normalized title, URL or icon.
    let capacity = history.len().max(bookmarks.len());
    let mut list: Vec<Candidate> = Vec::with_capacity(capacity);
    let mut by_key: HashMap<String, usize> = HashMap::with_capacity(capacity);
    let mut by_look = HashMap::with_capacity(capacity);
    let visits = history.iter().map(|row| {
        (
            &row.url,
            &row.title,
            &row.favicon,
            row.visits,
            row.last_visit,
            false,
        )
    });
    let saved = bookmarks
        .iter()
        .map(|row| (&row.url, &row.title, &row.favicon, 0.0, 0.0, true));
    for (url, title, favicon, visits, last_visit, bookmarked) in visits.chain(saved) {
        let vacant = match by_key.entry(key(url)) {
            Entry::Occupied(row) => {
                if bookmarked {
                    list[*row.get()].bookmarked = true;
                }
                continue;
            }
            Entry::Vacant(row) => row,
        };
        let text = PageText::new(url, title, vacant.key().clone());
        vacant.insert(list.len());
        by_look.entry(look_key(url)).or_insert(list.len());
        list.push(Candidate {
            url: url.clone(),
            title: title.clone(),
            favicon: favicon.clone(),
            visits,
            last_visit,
            bookmarked,
            tab_id: None,
            cleaned_id: None,
            text,
        });
    }
    Pool {
        list,
        by_key,
        by_look,
    }
}

struct TabsOver {
    tab_ids: HashMap<String, String>,
    /// The same tabs by `look_key`.
    tab_looks: HashMap<String, String>,
    /// The tabs whose address has a fragment, by that whole address.
    tab_fragments: HashMap<String, String>,
    cleaned_ids: HashMap<String, String>,
    /// Favicons from open or archived tabs that override a pooled candidate's icon, keyed by `text.key`.
    icons: HashMap<String, String>,
    extra: Vec<Candidate>,
}

impl TabsOver {
    #[inline]
    fn favicon_of(&self, c: &Candidate) -> Option<String> {
        if !self.icons.is_empty()
            && let Some(icon) = self.icons.get(&c.text.key)
        {
            return Some(icon.clone());
        }
        c.favicon.clone()
    }
}

// Open tabs, then archived ones, over the pool: a page open in a tab switches to it rather than restoring a copy.
// A pooled page shows its open tab's icon, the one the page reported (its history or bookmark row may have none yet),
// else an archived copy's when it has none.
fn tabs_over(
    pool: &Pool,
    tabs: &[SuggestTab],
    cleaned: &[SuggestArchived],
    current_tab_id: Option<&str>,
    key: &dyn Fn(&str) -> String,
) -> TabsOver {
    let mut over = TabsOver {
        tab_ids: HashMap::new(),
        tab_looks: HashMap::new(),
        tab_fragments: HashMap::new(),
        cleaned_ids: HashMap::new(),
        icons: HashMap::new(),
        extra: Vec::new(),
    };
    for tab in tabs {
        if tab.url.is_empty() || Some(tab.id.as_str()) == current_tab_id {
            continue;
        }
        if tab.url.contains('#') {
            over.tab_fragments
                .entry(tab.url.clone())
                .or_insert_with(|| tab.id.clone());
        }
        let text_key = key(&tab.url);
        if over.tab_ids.contains_key(&text_key) {
            continue;
        }
        over.tab_ids.insert(text_key.clone(), tab.id.clone());
        over.tab_looks
            .entry(look_key(&tab.url))
            .or_insert_with(|| tab.id.clone());
        if pool.by_key.contains_key(&text_key) {
            if let Some(icon) = tab.favicon.as_ref().filter(|i| !i.is_empty()) {
                over.icons.insert(text_key, icon.clone());
            }
        } else {
            let text = PageText::new(&tab.url, &tab.title, text_key);
            over.extra.push(Candidate {
                url: tab.url.clone(),
                title: tab.title.clone(),
                favicon: tab.favicon.clone(),
                visits: 0.0,
                last_visit: tab.last_active_at.unwrap_or_default(),
                bookmarked: false,
                tab_id: Some(tab.id.clone()),
                cleaned_id: None,
                text,
            });
        }
    }
    for row in cleaned {
        if row.url.is_empty() {
            continue;
        }
        let text_key = key(&row.url);
        if over.tab_ids.contains_key(&text_key) || over.cleaned_ids.contains_key(&text_key) {
            continue;
        }
        over.cleaned_ids.insert(text_key.clone(), row.id.clone());
        if let Some(&i) = pool.by_key.get(&text_key) {
            if !over.icons.contains_key(&text_key)
                && pool.list[i].favicon.as_ref().is_none_or(String::is_empty)
                && let Some(icon) = row.favicon.as_ref().filter(|i| !i.is_empty())
            {
                over.icons.insert(text_key, icon.clone());
            }
        } else {
            let text = PageText::new(&row.url, &row.title, text_key);
            over.extra.push(Candidate {
                url: row.url.clone(),
                title: row.title.clone(),
                favicon: row.favicon.clone(),
                visits: 0.0,
                last_visit: row.closed_at,
                bookmarked: false,
                tab_id: None,
                cleaned_id: Some(row.id.clone()),
                text,
            });
        }
    }
    over
}

// The tab a site's address goes to when none is on that very page: one pinned to the site, else the one used last.
fn tabs_by_host(tabs: &[SuggestTab], current: Option<&str>) -> HashMap<String, SuggestTab> {
    let mut best = HashMap::<String, (bool, &SuggestTab)>::new();
    for tab in tabs {
        if tab.url.is_empty() || Some(tab.id.as_str()) == current {
            continue;
        }
        let pinned = tab.pinned_url.as_deref().filter(|u| !u.is_empty());
        for (url, is_pin) in [(Some(tab.url.as_str()), false), (pinned, true)] {
            let Some(host) = url.map(host_of).filter(|host| !host.is_empty()) else {
                continue;
            };
            let slot = best.entry(host).or_insert((is_pin, tab));
            if (is_pin, tab.last_active_at.unwrap_or_default())
                > (slot.0, slot.1.last_active_at.unwrap_or_default())
            {
                *slot = (is_pin, tab);
            }
        }
    }
    best.into_iter()
        .map(|(host, (_, tab))| (host, tab.clone()))
        .collect()
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_digit() || c.is_ascii_lowercase()
}

fn word_starts_with(text: &str, word: &str) -> bool {
    let mut from = 0;
    while let Some(found) = text.get(from..).and_then(|rest| rest.find(word)) {
        let at = from + found;
        if at == 0 || !text[..at].chars().next_back().is_some_and(is_word_char) {
            return true;
        }
        from = at + text[at..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

struct Query {
    q: String,
    long: bool,
    segment_starts: Option<(String, String)>,
    word: bool,
    tokens: Vec<(String, bool, bool)>,
    needle: String,
}

fn is_word(text: &str) -> bool {
    !text.is_empty() && text.chars().all(is_word_char)
}

fn parse_query(q: &str, tokens: &[String]) -> Query {
    Query {
        q: q.into(),
        long: js::utf16_len(q) >= 2,
        segment_starts: (!q.contains(['.', '/'])).then(|| (format!(".{q}"), format!("/{q}"))),
        word: is_word(q),
        tokens: tokens
            .iter()
            .map(|token| (token.clone(), is_word(token), js::utf16_len(token) >= 3))
            .collect(),
        needle: tokens.iter().fold(String::new(), |a, b| {
            if js::utf16_len(b) > js::utf16_len(&a) {
                b.clone()
            } else {
                a
            }
        }),
    }
}

fn match_score(text: &PageText, query: &Query) -> f64 {
    let (shown, title, q) = (&text.shown_lower, &text.title_lower, &query.q);
    let single_token = query.tokens.len() < 2;
    let in_shown = shown.contains(query.needle.as_str());
    let in_title = title.contains(query.needle.as_str());
    if !in_shown && !in_title {
        return 0.0;
    }
    let mut score = if shown.starts_with(q.as_str()) {
        100.0
    } else if (!single_token || in_shown)
        && query
            .segment_starts
            .as_ref()
            .is_some_and(|(dot, slash)| shown.contains(dot) || shown.contains(slash))
    {
        60.0
    } else if query.long
        && (if single_token {
            in_shown
        } else {
            shown.contains(q.as_str())
        })
    {
        30.0
    } else {
        0.0
    };
    if title.starts_with(q.as_str()) {
        score += 40.0;
    } else if if query.long {
        if single_token {
            in_title
        } else {
            title.contains(q.as_str())
        }
    } else {
        query.word && (!single_token || in_title) && word_starts_with(title, q)
    } {
        score += 20.0;
    }
    if score > 0.0 || single_token {
        return score;
    }
    for (token, word, long_token) in &query.tokens {
        if *word && word_starts_with(title, token) {
            score += 15.0;
        } else if *word && word_starts_with(shown, token) {
            score += 10.0;
        } else if *long_token && (title.contains(token.as_str()) || shown.contains(token.as_str()))
        {
            score += 5.0;
        } else {
            return 0.0;
        }
    }
    score
}

/// The visit contribution halves every 30 days, with no cutoff for older pages.
#[inline]
fn visit_score(visits: f64, last_visit: f64, now: f64) -> f64 {
    if visits <= 0.0 {
        return 0.0;
    }
    let days = ((now - last_visit) / DAY).max(0.);
    (1. + visits).log2() * 8. * (-days / 30.).exp2()
}

fn frecency(c: &Candidate, tab_id: bool, cleaned_id: bool, now: f64) -> f64 {
    visit_score(c.visits, c.last_visit, now)
        + if c.bookmarked { 20.0 } else { 0.0 }
        + if tab_id {
            6.0
        } else if cleaned_id {
            4.0
        } else {
            0.0
        }
}

#[derive(Clone, Copy)]
struct Ranked<'a> {
    c: &'a Candidate,
    tab_id: Option<&'a str>,
    cleaned_id: Option<&'a str>,
    m: f64,
    s: f64,
}

impl Ranked<'_> {
    fn confident(&self, now: f64, runner_up: Option<&Self>) -> bool {
        (self.tab_id.is_some()
            || self.c.bookmarked
            || visit_score(self.c.visits, self.c.last_visit, now) >= 7.)
            && runner_up.is_none_or(|next| self.s - next.s >= 4.)
    }
}

struct TopList<'a> {
    items: Vec<Ranked<'a>>,
    size: usize,
}

impl<'a> TopList<'a> {
    fn offer(&mut self, ranked: Ranked<'a>) {
        if self.items.len() == self.size && self.items.last().is_some_and(|last| last.s >= ranked.s)
        {
            return;
        }
        let mut i = self.items.len();
        while i > 0 && self.items[i - 1].s < ranked.s {
            i -= 1;
        }
        self.items.insert(i, ranked);
        if self.items.len() > self.size {
            self.items.pop();
        }
    }
}

fn page_suggestion(
    c: &Candidate,
    over: &TabsOver,
    tab_id: Option<String>,
    cleaned_id: Option<String>,
) -> Suggestion {
    // Like JavaScript's default parameters: a missing id falls back to the candidate's own.
    let tab_id = tab_id.or_else(|| c.tab_id.clone());
    let cleaned_id = cleaned_id.or_else(|| c.cleaned_id.clone());
    Suggestion::Page {
        url: c.url.clone(),
        title: c.title.clone(),
        favicon: over.favicon_of(c),
        cleaned_id: if tab_id.is_some() { None } else { cleaned_id },
        tab_id,
        bookmarked: c.bookmarked,
        visited: c.visits > 0.0,
        location: None,
    }
}

fn suggestion_key(
    s: &Suggestion,
    key: &dyn Fn(&str) -> String,
    plain: &dyn Fn(&str) -> bool,
) -> String {
    match s {
        Suggestion::Page { url, title, .. } if plain(url) => {
            format!("search:{}", title.to_lowercase())
        }
        // An address typed apart from the open tab it looks like still opens, so that tab keeps its row.
        Suggestion::Page {
            tab_id: Some(id), ..
        } => format!("tab:{id}"),
        Suggestion::Page { url, .. } => format!("page:{}", key(url)),
        Suggestion::Search { query, .. } => format!("search:{}", query.trim().to_lowercase()),
        Suggestion::Calc { expression, .. } => format!("calc:{expression}"),
        Suggestion::Emoji { value, .. } => format!("emoji:{value}"),
        Suggestion::Create { id, .. } => format!("create:{id}"),
        Suggestion::Scope { scope } => format!("scope:{}", scope.host),
        Suggestion::Result { url, .. } => format!("result:{url}"),
    }
}

struct Output<'a> {
    page_key: &'a dyn Fn(&str) -> String,
    plain: &'a dyn Fn(&str) -> bool,
    items: Vec<Suggestion>,
    seen: HashSet<String>,
    limit: usize,
}

impl<'a> Output<'a> {
    fn new(
        limit: usize,
        page_key: &'a dyn Fn(&str) -> String,
        plain: &'a dyn Fn(&str) -> bool,
    ) -> Self {
        Self {
            page_key,
            plain,
            items: Vec::new(),
            seen: HashSet::new(),
            limit,
        }
    }

    fn push(&mut self, rows: impl IntoIterator<Item = Suggestion>) {
        for row in rows {
            let key = suggestion_key(&row, self.page_key, self.plain);
            if self.items.len() >= self.limit || self.seen.contains(&key) {
                continue;
            }
            self.seen.insert(key);
            self.items.push(row);
        }
    }
}

/// The engine's suggestions once each, without the typed words.
pub(super) fn dedupe_suggestions(remote: &[String], query: &str) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::from([js::trim(query).to_lowercase()]);
    remote
        .iter()
        .filter(|s| {
            let key = js::trim(s).to_lowercase();
            !key.is_empty() && seen.insert(key)
        })
        .cloned()
        .collect()
}

struct Site {
    origin: String,
    prefix: bool,
    visits: f64,
    last_visit: f64,
    bookmarked: bool,
    favicon: Option<String>,
}

fn host_part(shown: &str) -> &str {
    &shown[..shown.find(['/', '?', '#']).unwrap_or(shown.len())]
}

// A page counts toward its site when the query starts the site's address, or (three letters or more) one of its
// names before the domain's end ("cloud" in dash.cloudflare.com, not "com").
fn add_site(sites: &mut IndexMap<String, Site>, c: &Candidate, over: &TabsOver, q: &str) {
    let Some(origin) = c.text.origin.as_ref() else {
        return;
    };
    let host = &c.text.host;
    let prefix = host.starts_with(q);
    if !prefix
        && (q.chars().count() < 3 || !host.rsplit('.').skip(1).any(|label| label.starts_with(q)))
    {
        return;
    }
    match sites.get_mut(origin) {
        None => {
            sites.insert(
                origin.clone(),
                Site {
                    origin: origin.clone(),
                    prefix,
                    visits: c.visits,
                    last_visit: c.last_visit,
                    bookmarked: c.bookmarked,
                    favicon: over.favicon_of(c),
                },
            );
        }
        Some(site) => {
            site.visits += c.visits;
            site.last_visit = site.last_visit.max(c.last_visit);
            site.bookmarked |= c.bookmarked;
            if site.favicon.is_none() {
                site.favicon = over.favicon_of(c);
            }
        }
    }
}

fn top_sites(sites: IndexMap<String, Site>, now: f64, count: usize) -> Vec<Site> {
    let score = |site: &Site| {
        (if site.prefix { 40.0 } else { 0.0 })
            + visit_score(site.visits, site.last_visit, now)
            + if site.bookmarked { 20.0 } else { 0.0 }
    };
    let mut sites: Vec<Site> = sites.into_values().collect();
    sites.sort_by(|a, b| {
        score(b)
            .partial_cmp(&score(a))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    sites.truncate(count);
    sites
}

fn site_row(site: &Site) -> Suggestion {
    Suggestion::Page {
        url: format!("{}/", site.origin),
        title: String::new(),
        favicon: site.favicon.clone(),
        tab_id: None,
        cleaned_id: None,
        bookmarked: false,
        visited: true,
        location: None,
    }
}

fn inline_match(text: &PageText, q: &str) -> bool {
    if text.host.contains('@') {
        return false;
    }
    if text.host.starts_with(q) && text.origin.is_some() {
        return true;
    }
    q.contains('/') && !text.shown.contains(['?', '#']) && text.shown_lower.starts_with(q)
}

struct InlineTarget {
    text: String,
    url: String,
    favicon: Option<String>,
}

fn inline_target(q: &str, c: &Candidate, over: &TabsOver) -> InlineTarget {
    let host = host_part(&c.text.shown);
    match c.text.origin.as_ref() {
        Some(origin) if host.to_lowercase().starts_with(q) => InlineTarget {
            text: host.to_owned(),
            url: format!("{origin}/"),
            favicon: over.favicon_of(c),
        },
        _ => InlineTarget {
            text: c.text.shown.clone(),
            url: c.url.clone(),
            favicon: over.favicon_of(c),
        },
    }
}

/// Match folded characters, but slice at a character boundary in the original target.
/// A prefix ending partway through a lowercase expansion is not a completion.
pub fn completion_suffix<'a>(typed: &str, target: &'a str) -> Option<&'a str> {
    if typed.trim().is_empty() || typed.trim_start() != typed {
        return None;
    }
    let mut prefix = typed.chars().flat_map(char::to_lowercase);
    for (offset, ch) in target.char_indices() {
        for folded in ch.to_lowercase() {
            if prefix.next()? != folded {
                return None;
            }
        }
        if prefix.clone().next().is_none() {
            let suffix = &target[offset + ch.len_utf8()..];
            return (!suffix.is_empty()).then_some(suffix);
        }
    }
    None
}

static BARE_HOST: Pattern = Pattern::new(|| pattern(r"^[^/?#]+$"));
static TWO_WORDS: Pattern = Pattern::new(|| pattern(r"^\S+\s+\S"));

fn create_row(create: QuickCreate) -> Suggestion {
    Suggestion::Create {
        id: create.id,
        title: create.title,
        url: create.url,
        site: create.site,
    }
}

/// The rows for typed text.
pub fn build_suggestions(
    raw: &str,
    source: &SuggestionSource,
    options: &SuggestOptions,
) -> SuggestionResult {
    SuggestionIndex::new(source, options.current_tab_id.as_deref(), |_| None).suggest(
        raw,
        options,
        |_| None,
        |_| false,
    )
}

/// Precomputed per store revision and active tab. Time and predictions stay query-local.
pub struct SuggestionIndex {
    pool: Pool,
    over: TabsOver,
    tabs: HashMap<String, SuggestTab>,
    current_tab_id: Option<String>,
}

impl SuggestionIndex {
    pub fn new<'a>(
        source: &SuggestionSource,
        current_tab_id: Option<&str>,
        search_key: impl Fn(&str) -> Option<&'a str>,
    ) -> Self {
        let key = |url: &str| search_key(url).map_or_else(|| page_key(url), str::to_owned);
        let pool = pool(&source.history, &source.bookmarks, &key);
        let over = tabs_over(&pool, &source.tabs, &source.cleaned, current_tab_id, &key);
        Self {
            pool,
            over,
            tabs: tabs_by_host(&source.tabs, current_tab_id),
            current_tab_id: current_tab_id.map(str::to_owned),
        }
    }

    /// Recompute only the lightweight open/archived tab overlay while preserving the history + bookmark pool.
    pub fn refresh_tabs<'a>(
        &mut self,
        tabs: &[SuggestTab],
        cleaned: &[SuggestArchived],
        current_tab_id: Option<&str>,
        search_key: impl Fn(&str) -> Option<&'a str>,
    ) {
        let key = |url: &str| search_key(url).map_or_else(|| page_key(url), str::to_owned);
        self.over = tabs_over(&self.pool, tabs, cleaned, current_tab_id, &key);
        self.tabs = tabs_by_host(tabs, current_tab_id);
        self.current_tab_id = current_tab_id.map(str::to_owned);
    }

    pub fn current_tab_id(&self) -> Option<&str> {
        self.current_tab_id.as_deref()
    }

    pub fn suggest<'a>(
        &self,
        raw: &str,
        options: &SuggestOptions,
        search_key: impl Fn(&str) -> Option<&'a str>,
        plain_search: impl Fn(&str) -> bool,
    ) -> SuggestionResult {
        let key = |url: &str| search_key(url).map_or_else(|| page_key(url), str::to_owned);
        let limit = options.limit as usize;
        let query = js::trim(raw);
        let empty = SuggestionResult {
            items: Vec::new(),
            completion: String::new(),
        };
        if query.is_empty() {
            return empty;
        }
        let q = fold_for_match(query);
        if q.is_empty() {
            return empty;
        }
        let tokens: Vec<String> = q
            .split(|c: char| c.is_whitespace() || c == '\u{feff}')
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
            .collect();
        let engine = &options.engine;
        let remote_rows = |text: &str| -> Vec<Suggestion> {
            dedupe_suggestions(&options.remote, text)
                .into_iter()
                .take(options.remote_limit as usize)
                .map(|t| Suggestion::Search {
                    url: search_url(&engine.url, &t),
                    query: t,
                    engine: engine.name.clone(),
                    suggested: true,
                })
                .collect()
        };

        if let Some(rest) = query.strip_prefix('?') {
            let text = js::trim(rest);
            if text.is_empty() {
                return empty;
            }
            let mut out = Output::new(limit, &key, &plain_search);
            out.push([Suggestion::Search {
                query: text.into(),
                url: search_url(&engine.url, text),
                engine: engine.name.clone(),
                suggested: false,
            }]);
            out.push(remote_rows(text));
            return SuggestionResult {
                items: out.items,
                completion: String::new(),
            };
        }

        let pool = &self.pool;
        let over = &self.over;
        let current_key = options.current_url.as_deref().map(&key);
        let known = |url: &str| -> Option<Suggestion> {
            let key = key(url);
            let c = pool
                .by_key
                .get(&key)
                .map(|&i| &pool.list[i])
                .or_else(|| over.extra.iter().find(|x| x.text.key == key))?;
            let mut row = page_suggestion(
                c,
                over,
                over.tab_ids.get(&key).cloned(),
                over.cleaned_ids.get(&key).cloned(),
            );
            if c.url != url
                && let Suggestion::Page {
                    url: target,
                    tab_id,
                    cleaned_id,
                    ..
                } = &mut row
            {
                // An explicitly entered search URL keeps its exact parameters, and a fragment its place in the page:
                // only a tab at that very place answers for it.
                if url.contains('#') {
                    *target = url.to_owned();
                    *tab_id = over.tab_fragments.get(url).cloned();
                    *cleaned_id = None;
                } else if search_key(url).is_some() {
                    *target = url.to_owned();
                }
            }
            Some(row)
        };
        // Only a bare host as typed looks for the site's tab: a scheme or a path asks for that address.
        let to_address = |url: &str, favicon: Option<String>| -> Suggestion {
            let row = known(url);
            if let Some(
                row @ Suggestion::Page {
                    tab_id: Some(_), ..
                },
            ) = &row
            {
                return row.clone();
            }
            let tab = if BARE_HOST.is_match(query) && query.eq_ignore_ascii_case(&host_of(url)) {
                self.tabs.get(&host_of(url))
            } else {
                None
            };
            if let Some(tab) = tab {
                let title = tab
                    .custom_title
                    .clone()
                    .filter(|title| !title.is_empty())
                    .unwrap_or_else(|| tab.title.clone());
                return Suggestion::Page {
                    url: tab.url.clone(),
                    title,
                    favicon: tab.favicon.clone(),
                    tab_id: Some(tab.id.clone()),
                    cleaned_id: None,
                    bookmarked: false,
                    visited: false,
                    location: None,
                };
            }
            // The page it looks like names it, and folds into it.
            let twin = pool.by_look.get(look_key_ref(url)).map(|&i| &pool.list[i]);
            row.unwrap_or_else(|| Suggestion::Page {
                url: url.into(),
                title: twin.map(|c| c.title.clone()).unwrap_or_default(),
                favicon: favicon.or_else(|| twin.and_then(|c| over.favicon_of(c))),
                tab_id: None,
                cleaned_id: None,
                bookmarked: false,
                visited: false,
                location: None,
            })
        };

        let one_word = tokens.len() == 1;
        let completes = options.website_first && one_word;
        let parsed = parse_query(&q, &tokens);
        let mut top = TopList {
            items: Vec::new(),
            size: limit + 1,
        };
        // One word that isn't a path: the sites whose address it starts, each counted over all its pages.
        let mut sites: Option<IndexMap<String, Site>> =
            (one_word && !q.contains(['/', '?', '#', ':'])).then(IndexMap::new);
        let mut inline: Option<Ranked> = None;

        let has_tab_ids = !over.tab_ids.is_empty();
        let has_cleaned_ids = !over.cleaned_ids.is_empty();
        for c in pool.list.iter().chain(&over.extra) {
            let m = match_score(&c.text, &parsed);
            if m <= 0.0 {
                continue;
            }
            let tab_id = c.tab_id.as_deref().or_else(|| {
                if !has_tab_ids {
                    return None;
                }
                over.tab_ids
                    .get(&c.text.key)
                    .map(String::as_str)
                    .or_else(|| over.tab_looks.get(look_key_ref(&c.url)).map(String::as_str))
            });
            let cleaned_id = if tab_id.is_some() {
                None
            } else {
                c.cleaned_id.as_deref().or_else(|| {
                    has_cleaned_ids
                        .then(|| over.cleaned_ids.get(&c.text.key).map(String::as_str))
                        .flatten()
                })
            };
            let derank = if current_key.as_deref() == Some(c.text.key.as_str()) {
                80.0
            } else {
                0.0
            };
            let s = m + frecency(c, tab_id.is_some(), cleaned_id.is_some(), options.now) - derank;
            let ranked = Ranked {
                c,
                tab_id,
                cleaned_id,
                m,
                s,
            };
            if let Some(sites) = sites.as_mut() {
                add_site(sites, c, over, &q);
            }
            if completes
                && inline.as_ref().is_none_or(|inline| ranked.s > inline.s)
                && inline_match(&c.text, &q)
            {
                inline = Some(ranked);
            }
            top.offer(ranked);
        }
        let ranked = top.items;

        let search = Suggestion::Search {
            query: query.into(),
            url: search_url(&engine.url, query),
            engine: engine.name.clone(),
            suggested: false,
        };
        let typed_url = fixup_url(query);
        let answer = if options.calculator_enabled {
            calculate(query)
        } else {
            None
        };
        let emoji: Vec<Suggestion> = find_emoji(query, 5)
            .into_iter()
            .map(|m| Suggestion::Emoji {
                value: m.value,
                name: m.name,
            })
            .collect();
        let creates = match_quick_create(raw.trim_start(), 3);

        let target = inline
            .as_ref()
            .filter(|best| {
                let other = ranked.iter().find(|row| {
                    row.c.text.key != best.c.text.key
                        && (q.contains('/') || row.c.text.host != best.c.text.host)
                });
                best.confident(options.now, other)
            })
            .map(|inline| inline_target(&q, inline.c, over));
        let completion = target
            .as_ref()
            .and_then(|target| completion_suffix(raw, &target.text))
            .map(str::to_owned)
            .unwrap_or_default();

        let navigation = typed_url.is_some() || inline.is_some();
        let first = if !creates.is_empty() && TWO_WORDS.is_match(query) {
            create_row(creates[0].clone())
        } else if let Some(target) = target.as_ref().filter(|_| !completion.is_empty()) {
            to_address(&target.url, target.favicon.clone())
        } else if let Some(url) = &typed_url {
            to_address(url, None)
        } else if let Some(best) = ranked
            .first()
            .filter(|best| options.website_first && best.m >= 40.0)
        {
            page_suggestion(
                best.c,
                over,
                best.tab_id.map(str::to_owned),
                best.cleaned_id.map(str::to_owned),
            )
        } else {
            search.clone()
        };

        let look = |url: &str| search_key(url).map_or_else(|| look_key(url), str::to_owned);
        let mut out = Output::new(limit, &look, &plain_search);
        out.push(emoji);
        if let Some(answer) = &answer {
            out.push([Suggestion::Calc {
                expression: answer.expression.clone(),
                value: answer.display.clone(),
                url: search_url(&engine.url, &answer.expression),
            }]);
        }
        out.push([first, search]);
        out.push(creates.into_iter().map(create_row));
        // The sites themselves, as Chrome's omnibox lists them, ahead of the engine's suggestions, with the best pages.
        let pages_ahead = (options.pages_ahead as usize).min(if navigation { 8 } else { 2 });
        let shown_sites = sites
            .map(|sites| top_sites(sites, options.now, if pages_ahead > 3 { 4 } else { 2 }))
            .unwrap_or_default();
        let site_rows: Vec<Suggestion> = shown_sites
            .iter()
            .map(|site| known(&format!("{}/", site.origin)).unwrap_or_else(|| site_row(site)))
            .map(|mut row| {
                if let Suggestion::Page { url, tab_id, .. } = &mut row
                    && tab_id.is_none()
                {
                    *tab_id = over.tab_looks.get(look_key_ref(url)).cloned();
                }
                row
            })
            .collect();
        let site_origins: HashSet<&str> = shown_sites
            .iter()
            .map(|site| site.origin.as_str())
            .collect();
        let page_rows: Vec<Suggestion> = ranked
            .iter()
            .map(|x| {
                page_suggestion(
                    x.c,
                    over,
                    x.tab_id.map(str::to_owned),
                    x.cleaned_id.map(str::to_owned),
                )
            })
            .collect();
        let deeper = |row: &Suggestion| matches!(row, Suggestion::Page { url, .. } if site_origins.contains(http_origin(url).unwrap_or("")));
        // Other sites' pages first; a shown site's deeper pages fill what room is left.
        // Count emitted destinations, including the default. Duplicates never consume a slot.
        let mut pages = out
            .items
            .iter()
            .filter(|r| matches!(r, Suggestion::Page { .. }))
            .count();
        let is_past = |r: &Suggestion| matches!(r, Suggestion::Page {url, ..} if plain_search(url));
        let mut past = out.items.iter().filter(|r| is_past(r)).count();
        for row in site_rows
            .iter()
            .chain(page_rows.iter().filter(|row| !deeper(row)))
            .chain(page_rows.iter().filter(|row| deeper(row)))
        {
            if pages >= pages_ahead {
                break;
            }
            if is_past(row) && past >= 2 {
                continue;
            }
            let before = out.items.len();
            out.push([row.clone()]);
            if out.items.len() > before {
                pages += 1;
                past += usize::from(is_past(row));
            }
        }
        out.push(remote_rows(query));
        out.push(site_rows);
        out.push(page_rows);
        let completion = match out.items.first() {
            Some(Suggestion::Page { url, title, .. }) if search_key(url).is_some() => ranked
                .first()
                .filter(|best| best.c.url == *url && best.confident(options.now, ranked.get(1)))
                .and_then(|_| completion_suffix(raw, title))
                .unwrap_or_default()
                .to_owned(),
            Some(Suggestion::Page { .. }) => completion,
            _ => String::new(),
        };
        SuggestionResult {
            items: out.items,
            completion,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_bookmarks_keep_the_first_history_row_and_the_first_unvisited_bookmark() {
        let history = ["https://a.test/#new", "https://a.test/#old"].map(|url| SuggestHistory {
            url: url.into(),
            title: url.into(),
            favicon: Some("visited".into()),
            visits: 3.,
            last_visit: 42.,
        });
        let bookmarks = [
            "https://b.test/",
            "https://a.test",
            "https://b.test/#dup",
            "https://a.test/",
        ]
        .map(|url| SuggestBookmark {
            url: url.into(),
            title: "saved".into(),
            favicon: None,
        });
        let rows = pool(&history, &bookmarks, &page_key);
        assert_eq!(rows.list.len(), 2);
        assert!(rows.list.iter().all(|r| r.bookmarked));
        assert_eq!(rows.list[0].title, history[0].title);
        assert_eq!(rows.list[0].visits, 3.);
        assert_eq!(rows.list[0].favicon, history[0].favicon);
        assert_eq!(rows.list[1].url, bookmarks[0].url);
        assert_eq!(rows.by_look["a.test"], 0);
        assert_eq!(rows.by_key["https://b.test"], 1);
    }

    #[test]
    fn visit_evidence_halves_continuously_and_bookmarks_and_tabs_stay_eligible() {
        assert_eq!(visit_score(3., DAY, 31. * DAY), 8.);
        assert_eq!(visit_score(3., DAY, 61. * DAY), 4.);
        let mut options = options();
        options.now = DAY * 225.;
        let mut source = SuggestionSource::default();
        source.history.push(SuggestHistory {
            url: "https://github.com/".into(),
            title: "GitHub".into(),
            favicon: None,
            visits: 1.,
            last_visit: DAY,
        });
        assert!(
            build_suggestions("git", &source, &options)
                .completion
                .is_empty()
        );
        source.bookmarks.push(SuggestBookmark {
            url: "https://github.com/".into(),
            title: "GitHub".into(),
            favicon: None,
        });
        assert_eq!(
            build_suggestions("git", &source, &options).completion,
            "hub.com"
        );
        source.bookmarks.clear();
        source.tabs.push(SuggestTab {
            id: "tab".into(),
            url: "https://github.com/".into(),
            title: "GitHub".into(),
            favicon: None,
            custom_title: None,
            pinned_url: None,
            last_active_at: Some(options.now),
        });
        assert_eq!(
            build_suggestions("git", &source, &options).completion,
            "hub.com"
        );
        options.current_tab_id = Some("tab".into());
        assert!(
            build_suggestions("git", &source, &options)
                .completion
                .is_empty()
        );
    }

    #[test]
    fn completed_origin_does_not_switch_to_an_unrelated_path() {
        let mut source = SuggestionSource::default();
        source.tabs.push(SuggestTab {
            id: "tab".into(),
            url: "https://github.com/org/repo".into(),
            title: "Repository".into(),
            favicon: None,
            custom_title: None,
            pinned_url: None,
            last_active_at: None,
        });
        let result = build_suggestions("git", &source, &options());
        assert_eq!(result.completion, "hub.com");
        assert!(
            matches!(&result.items[0], Suggestion::Page { url, tab_id: None, .. } if url.trim_end_matches('/') == "https://github.com")
        );
        assert!(result.items.iter().any(|row| matches!(
            row,
            Suggestion::Page {
                tab_id: Some(_),
                ..
            }
        )));
    }

    #[test]
    fn pages_that_look_alike_are_one_row_and_a_typed_address_stays_exact() {
        let visit = |url: &str| SuggestHistory {
            url: url.into(),
            title: "Reading list".into(),
            favicon: None,
            visits: 2.,
            last_visit: 900.,
        };
        let mut source = SuggestionSource::default();
        source.history.push(visit("https://example.com/reading"));
        source
            .history
            .push(visit("http://www.example.com/reading/"));
        let pages = |typed: &str, source: &SuggestionSource| -> Vec<(String, Option<String>)> {
            let result = build_suggestions(typed, source, &options());
            let page = |row: Suggestion| match row {
                Suggestion::Page {
                    url, tab_id, title, ..
                } if title == "Reading list" => Some((url, tab_id)),
                _ => None,
            };
            result.items.into_iter().filter_map(page).collect()
        };
        assert_eq!(
            pages("read", &source),
            [("https://example.com/reading".to_owned(), None)]
        );
        source.tabs.push(SuggestTab {
            id: "tab".into(),
            url: "https://www.example.com/reading".into(),
            title: "Reading list".into(),
            favicon: None,
            custom_title: None,
            pinned_url: None,
            last_active_at: None,
        });
        let rows = pages("read", &source);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].1.as_deref(), Some("tab"));
        assert_eq!(
            pages("http://example.com/reading", &source),
            [("http://example.com/reading".to_owned(), None)]
        );
        let rows = pages("example.com/reading", &source);
        assert_eq!(rows[0], ("https://example.com/reading".to_owned(), None));
        assert_eq!(rows.len(), 2, "the open tab keeps its row: {rows:?}");
        assert_eq!(rows[1].1.as_deref(), Some("tab"));
    }

    #[test]
    fn only_a_web_address_looks_alike_without_its_start() {
        let look = |url| look_key(url);
        assert_eq!(look("https://www.a.test/x/"), "a.test/x");
        assert_eq!(look("http://a.test/x#part"), "a.test/x");
        assert_eq!(look("https://a.test:8443/"), "a.test:8443");
        assert_ne!(look("https://a.test/x?a"), look("https://a.test/x?b"));
        assert_eq!(look("bay://history"), "bay://history");
    }

    #[test]
    fn completion_uses_the_actual_prefix_and_original_character_boundaries() {
        assert_eq!(completion_suffix(" git", "github.com"), None);
        assert_eq!(completion_suffix("git ", "github.com"), None);
        assert_eq!(completion_suffix("GIT", "github.com"), Some("hub.com"));
        assert_eq!(completion_suffix("k", "Köln"), Some("öln"));
        assert_eq!(completion_suffix("i", "İstanbul"), None);
        assert_eq!(completion_suffix("i\u{307}", "İstanbul"), Some("stanbul"));
    }

    fn options() -> SuggestOptions {
        SuggestOptions {
            limit: 8,
            remote_limit: 0,
            pages_ahead: 4,
            now: 1_000.0,
            engine: SuggestEngine {
                name: "Google".into(),
                url: "https://www.google.com/search?q=%s".into(),
            },
            website_first: true,
            remote: Vec::new(),
            current_tab_id: None,
            current_url: None,
            calculator_enabled: false,
        }
    }

    fn page_icon(result: &SuggestionResult, url: &str) -> Option<Option<String>> {
        result.items.iter().find_map(|s| match s {
            Suggestion::Page {
                url: u, favicon, ..
            } if u == url => Some(favicon.clone()),
            _ => None,
        })
    }

    #[test]
    fn a_visited_page_open_in_a_tab_shows_the_tab_icon() {
        let url = "https://en.wikipedia.org/wiki/Bay";
        let history = |favicon: Option<&str>| SuggestHistory {
            url: url.into(),
            title: "Bay - Wikipedia".into(),
            favicon: favicon.map(Into::into),
            visits: 1.0,
            last_visit: 900.0,
        };
        let tab = SuggestTab {
            id: "t1".into(),
            url: url.into(),
            title: "Bay - Wikipedia".into(),
            favicon: Some("https://en.wikipedia.org/favicon.ico".into()),
            custom_title: None,
            pinned_url: None,
            last_active_at: Some(950.0),
        };
        let mut source = SuggestionSource {
            tabs: vec![tab],
            history: vec![history(None)],
            ..Default::default()
        };
        let icon = Some("https://en.wikipedia.org/favicon.ico".to_owned());
        assert_eq!(
            page_icon(&build_suggestions("bay wiki", &source, &options()), url),
            Some(icon.clone())
        );
        // The open tab's icon is the page's latest, over an older one in its history.
        source.history = vec![history(Some("https://old.example/icon.png"))];
        assert_eq!(
            page_icon(&build_suggestions("bay wiki", &source, &options()), url),
            Some(icon)
        );
    }

    #[test]
    fn an_archived_copy_only_fills_a_missing_icon() {
        let url = "https://example.com/page";
        let archived = SuggestArchived {
            id: "c1".into(),
            url: url.into(),
            title: "Example page".into(),
            favicon: Some("https://example.com/archived.png".into()),
            closed_at: 900.0,
        };
        let history = |favicon: Option<&str>| SuggestHistory {
            url: url.into(),
            title: "Example page".into(),
            favicon: favicon.map(Into::into),
            visits: 1.0,
            last_visit: 900.0,
        };
        let mut source = SuggestionSource {
            history: vec![history(None)],
            cleaned: vec![archived],
            ..Default::default()
        };
        let found = |source: &SuggestionSource| {
            page_icon(&build_suggestions("example page", source, &options()), url)
        };
        assert_eq!(
            found(&source),
            Some(Some("https://example.com/archived.png".into()))
        );
        source.history = vec![history(Some("https://example.com/own.png"))];
        assert_eq!(
            found(&source),
            Some(Some("https://example.com/own.png".into()))
        );
    }

    #[test]
    fn a_typed_fragment_opens_its_place_in_the_page() {
        let tab = |id: &str, url: &str| SuggestTab {
            id: id.into(),
            url: url.into(),
            title: "Docs".into(),
            favicon: None,
            custom_title: None,
            pinned_url: None,
            last_active_at: Some(1.),
        };
        let first = |tabs: Vec<SuggestTab>| {
            let source = SuggestionSource {
                tabs,
                ..Default::default()
            };
            let typed = "https://docs.example.com/guide#install";
            match build_suggestions(typed, &source, &options()).items.first() {
                Some(Suggestion::Page { url, tab_id, .. }) => (url.clone(), tab_id.clone()),
                other => panic!("{other:?}"),
            }
        };
        let page = tab("page", "https://docs.example.com/guide");
        let place = tab("place", "https://docs.example.com/guide#install");
        let typed = "https://docs.example.com/guide#install".to_owned();
        assert_eq!(first(vec![page.clone()]), (typed.clone(), None));
        assert_eq!(first(vec![page, place]), (typed, Some("place".into())));
    }
}
