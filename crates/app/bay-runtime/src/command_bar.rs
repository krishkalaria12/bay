//! Command bar suggestions, row ordering, destinations and remote request lifetimes.

use crate::bar_actions::BarAction;
use bay_core::input::site_search::{SearchScope, scoped_search_url};
use bay_core::input::suggest::{
    SuggestArchived, SuggestBookmark, SuggestHistory, SuggestTab, Suggestion, SuggestionSource,
    display_url,
};
use bay_state::Browser;

/// Maximum rows in the command bar, including matched actions.
pub const ROW_LIMIT: u32 = 20;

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
        self.generation += 1;
        self.pending = None;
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
        self.pending = Some(self.generation);
        Some(self.generation)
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
        urlencoding(&format!("\\{}", query.trim()))
    )
}

/// A row's title (SuggestionRow.tsx labels).
pub fn title_of(s: &Suggestion) -> String {
    match s {
        Suggestion::Page { url, title, .. } if title.is_empty() => display_url(url),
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
pub fn same_destination(left: &Suggestion, right: &Suggestion) -> bool {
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
        ) => a == b && at == bt && ac == bc,
        (Suggestion::Search { url: a, .. }, Suggestion::Search { url: b, .. })
        | (Suggestion::Result { url: a, .. }, Suggestion::Result { url: b, .. }) => a == b,
        (Suggestion::Create { id: a, .. }, Suggestion::Create { id: b, .. }) => a == b,
        _ => left == right,
    }
}

/// What the field shows for an arrowed-to row (CommandBar.tsx fillText).
pub fn fill_text(s: &Suggestion) -> Option<String> {
    match s {
        Suggestion::Page { url, .. } | Suggestion::Result { url, .. } => {
            Some(strip_scheme(url).to_owned())
        }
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

fn urlencoding(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// What the bar searches: the window's space's tabs, its history, its profile's bookmarks, its cleaned-up tabs.
pub fn suggestion_source(b: &Browser, window_id: &str) -> SuggestionSource {
    let Some(w) = b.windows.get(window_id) else {
        return SuggestionSource::default();
    };
    let space = w.space_id.clone();
    // A peek's page isn't a tab to switch to.
    let tabs = b
        .tabs
        .values()
        .filter(|t| t.space_id == space && t.peek_of.is_none())
        .map(|t| SuggestTab {
            id: t.id.clone(),
            url: t.url.clone(),
            title: t.title.clone(),
            favicon: t.favicon.clone(),
            custom_title: t.custom_title.clone(),
            pinned_url: t.pinned_url.clone(),
            last_active_at: Some(t.last_active_at.0),
        })
        .collect();
    let history = b
        .history
        .get(&space)
        .into_iter()
        .flatten()
        .map(|h| SuggestHistory {
            url: h.url.clone(),
            title: h.title.clone(),
            favicon: h.favicon.clone(),
            visits: h.visits.0,
            last_visit: h.last_visit.0,
        })
        .collect();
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
    let cleaned = b
        .cleaned_tabs_for(window_id)
        .iter()
        .rev()
        .filter(|c| c.tab.space_id == space && !c.tab.url.is_empty())
        .map(|c| SuggestArchived {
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
        })
        .collect();
    SuggestionSource {
        tabs,
        history,
        bookmarks,
        cleaned,
    }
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
        .map_or(first, |i| first + i + 1);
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
        assert!(same_destination(&rows[1], &row));
        assert!(!same_destination(&rows[0], &rows[2]));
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
}
