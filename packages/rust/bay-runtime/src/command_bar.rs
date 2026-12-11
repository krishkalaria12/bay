//! Scoped search rows and the lifetime of remote suggestion requests.

use bay_core::input::site_search::{SearchScope, scoped_search_url};
use bay_core::input::suggest::Suggestion;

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

#[cfg(test)]
mod tests {
    use super::*;
    use bay_core::input::site_search::find_scope;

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
