//! Recognize result pages using configured engine templates. Display and grouping never rewrite a destination.
use super::{clean::is_tracking_param, engines::SearchEngine};
use crate::js;
use url::Url;

pub struct SearchTemplates(Vec<(SearchEngine, Url)>);

#[derive(Debug, PartialEq, Eq, Hash)]
pub struct SearchKey {
    engine: usize,
    words: String,
    parameters: Vec<(String, String)>,
    fragment: Option<String>,
}

pub struct PastSearch {
    pub key: SearchKey,
    pub engine: String,
    pub engine_url: String,
    pub filter: Option<&'static str>,
}

impl PastSearch {
    pub fn plain(&self) -> bool {
        self.key.parameters.is_empty() && self.key.fragment.is_none()
    }

    pub fn words(&self) -> &str {
        &self.key.words
    }
}

impl SearchTemplates {
    pub fn new(engines: Vec<SearchEngine>) -> Self {
        Self(
            engines
                .into_iter()
                .filter_map(|engine| {
                    let url = Url::parse(&engine.url).ok()?;
                    (engine.url.matches("%s").count() == 1 && web_page(&url))
                        .then_some((engine, url))
                })
                .collect(),
        )
    }

    pub fn recognize(&self, url: &str) -> Option<PastSearch> {
        // Most visits are not to a search host. Leave IDNs, ports and noncanonical
        // authorities to Url so the fast path cannot change how they are interpreted.
        let authority = url.split_once("://")?.1.split(['/', '?', '#']).next()?;
        if authority.is_ascii() && !authority.contains([':', '@', '%', '\\']) {
            let bare = authority
                .get(..4)
                .filter(|p| p.eq_ignore_ascii_case("www."))
                .map_or(authority, |_| &authority[4..]);
            if !self.0.iter().any(|(_, template)| {
                template.host_str().is_some_and(|host| {
                    host.strip_prefix("www.")
                        .unwrap_or(host)
                        .eq_ignore_ascii_case(bare)
                })
            }) {
                return None;
            }
        }
        let page = Url::parse(url).ok()?;
        if !web_page(&page) {
            return None;
        }
        self.0
            .iter()
            .enumerate()
            .find_map(|(index, (engine, template))| {
                let words = searched_words(&page, template)?;
                let host = page.host_str()?;
                let mut filter = None;
                let mut parameters = Vec::new();
                for (name, value) in page.query_pairs() {
                    if template.query_pairs().any(|(key, _)| key == name)
                        || is_tracking_param(&name, host)
                        || tracking(&engine.id, &name)
                    {
                        continue;
                    }
                    filter = filter.or_else(|| section(&engine.id, &name, &value));
                    parameters.push((name.into_owned(), value.into_owned()));
                }
                parameters.sort();
                let fragment = page
                    .fragment()
                    .filter(|_| template.fragment().is_none() && engine.custom)
                    .map(str::to_owned);
                Some(PastSearch {
                    key: SearchKey {
                        engine: index,
                        words,
                        parameters,
                        fragment,
                    },
                    engine: engine.name.clone(),
                    engine_url: engine.url.clone(),
                    filter,
                })
            })
    }
}

fn web_page(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
}

fn tracking(engine: &str, name: &str) -> bool {
    match engine {
        "google" => matches!(
            name,
            "client"
                | "sclient"
                | "source"
                | "sourceid"
                | "sca_esv"
                | "ei"
                | "ved"
                | "oq"
                | "gs_lcrp"
                | "gs_lp"
                | "gs_l"
                | "gs_lcp"
                | "gs_ri"
                | "gs_ivs"
                | "gs_sm"
                | "aqs"
                | "uact"
                | "rlz"
                | "iflsig"
                | "biw"
                | "bih"
                | "dpr"
                | "sxsrf"
                | "ie"
                | "oe"
        ),
        "bing" => matches!(name, "form" | "FORM" | "cvid" | "pq" | "qs" | "sp" | "sc"),
        "duckduckgo" => matches!(name, "t" | "atb"),
        _ => false,
    }
}

fn section(engine: &str, name: &str, value: &str) -> Option<&'static str> {
    Some(match (engine, name, value) {
        ("google", "tbm", "isch") | ("google", "udm", "2") | ("duckduckgo", "ia", "images") => {
            "Images"
        }
        ("google", "tbm", "vid") | ("google", "udm", "7") | ("duckduckgo", "ia", "videos") => {
            "Videos"
        }
        ("google", "tbm", "nws") | ("duckduckgo", "ia", "news") => "News",
        ("google", "tbm", "shop") | ("google", "udm", "28") => "Shopping",
        ("google", "udm", "14") => "Web",
        ("google", "tbs", _) => "Filtered",
        _ => return None,
    })
}

fn extract(value: &str, template: &str) -> Option<String> {
    let (prefix, suffix) = template.split_once("%s")?;
    Some(value.strip_prefix(prefix)?.strip_suffix(suffix)?.to_owned())
}

/// Match the engine's endpoint and fixed parameters, decoding its placeholder exactly once.
pub(super) fn searched_words(page: &Url, template: &Url) -> Option<String> {
    fn bare(host: &str) -> &str {
        host.strip_prefix("www.").unwrap_or(host)
    }
    if bare(page.host_str()?) != bare(template.host_str()?) || page.port() != template.port() {
        return None;
    }
    let mut words = None;
    if template.path().contains("%s") {
        let encoded = extract(page.path(), template.path())?;
        if encoded.contains('/') {
            return None;
        }
        words = Some(js::decode_uri_component(&encoded)?);
    } else if page.path() != template.path() {
        return None;
    }
    for (param, pattern) in template.query_pairs() {
        let mut matches = page.query_pairs().filter(|(name, _)| *name == param);
        let (_, value) = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        if pattern.contains("%s") {
            words = Some(extract(&value, &pattern)?);
        } else if value != pattern {
            return None;
        }
    }
    if let Some(fragment) = template.fragment() {
        if fragment.contains("%s") {
            words = Some(js::decode_uri_component(&extract(
                page.fragment()?,
                fragment,
            )?)?);
        } else if page.fragment()? != fragment {
            return None;
        }
    }
    let words = words?;
    if page
        .query()
        .is_some_and(|q| js::decode_uri_component(q).is_none())
    {
        return None;
    }
    let trimmed = js::trim(&words);
    if trimmed.is_empty()
        || words.contains(char::is_control)
        || words.contains(['\u{fffd}', '\u{2028}', '\u{2029}'])
        || words.contains(|c| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
    {
        return None;
    }
    Some(trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{address::engine_for, engines::built_in_engines};

    #[test]
    fn ambiguous_or_untrusted_pages_are_not_searches() {
        let templates = SearchTemplates::new(built_in_engines());
        for url in [
            "https://google.com/search?q=",
            "https://google.com/search?q=red+pandas&q=other",
            "https://google.com/search?q=red%0Apandas",
            "https://google.com/search?q=red%FF",
            "https://google.com/search?q=red%ZZ",
            "https://google.com/maps?q=red+pandas",
            "https://google.com.example/search?q=red+pandas",
            "https://google.com:8080/search?q=red+pandas",
            "https://user@google.com/search?q=red+pandas",
            "ftp://google.com/search?q=pandas",
        ] {
            assert!(templates.recognize(url).is_none(), "{url}");
        }
    }

    #[test]
    fn custom_templates_match_their_fixed_parts_and_decode_once() {
        let templates = SearchTemplates::new(vec![
            engine_for(
                "custom",
                Some("https://search.example/find?type=web&term=%s"),
            ),
            engine_for("custom", Some("https://search.example/topics/%s")),
        ]);
        let q = templates
            .recognize(
                "https://search.example/find?term=caf%C3%A9+%26+C%2B%2B+%F0%9F%A5%90&type=web",
            )
            .unwrap();
        assert_eq!(q.words(), "café & C++ 🥐");
        assert_eq!(
            templates
                .recognize("https://search.example/topics/C++%20%2520")
                .unwrap()
                .words(),
            "C++ %20"
        );
        assert!(
            templates
                .recognize("https://search.example/find?term=cats&type=users")
                .is_none()
        );
    }
}
