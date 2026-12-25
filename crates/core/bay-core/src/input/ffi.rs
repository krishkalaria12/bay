//! The input functions the apps call, with owned arguments as UniFFI takes them.

use super::address;
use super::engines::{self, SearchEngine};
use super::scope_suggest;
use super::site_search::SearchScope;
use super::suggest_privacy::words_to_send;

/// The chosen search engine: a built-in one by id, or the custom address when the id is "custom".
#[uniffi::export]
pub fn search_engine(id: String, custom_url: Option<String>) -> SearchEngine {
    address::engine_for(&id, custom_url.as_deref())
}

/// What typed text opens: a website address, or otherwise a search with `engine`.
#[uniffi::export]
pub fn address_for(input: String, engine: SearchEngine) -> Option<String> {
    address::resolve_address(&input, &engine)
}

/// Where to ask `engine` for suggestions for `query`, if it offers them and nothing in it should stay on the phone.
#[uniffi::export]
pub fn suggestions_request_url(engine: SearchEngine, query: String) -> Option<String> {
    engines::suggest_request_url(&engine, words_to_send(&query)?)
}

/// Where to ask the site for results for `query`, when Bay knows how to read its answer and nothing in it should
/// stay on the phone.
#[uniffi::export]
pub fn scope_suggest_request(scope: SearchScope, query: String) -> Option<String> {
    scope_suggest::scope_suggest_request(scope, words_to_send(&query)?.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::bangs::{bang_named, current_bangs};
    use crate::input::site_search::bang_scope;

    #[test]
    fn neither_suggestion_request_sends_what_should_stay_on_the_phone() {
        let engine = search_engine("google".into(), None);
        let youtube = bang_scope(&bang_named("!yt", &current_bangs()).unwrap());
        for held in ["me@example.com", "http://nas/", "Summer2024!", "kX9mQ2pL"] {
            assert_eq!(suggestions_request_url(engine.clone(), held.into()), None);
            assert_eq!(scope_suggest_request(youtube.clone(), held.into()), None);
        }
        for url in [
            suggestions_request_url(engine, " ? red pandas ".into()),
            scope_suggest_request(youtube, "red pandas".into()),
        ] {
            assert!(url.unwrap().ends_with("q=red%20pandas"));
        }
    }
}
