//! Recognize result pages using configured engine templates. Display and grouping never rewrite a destination.
use std::borrow::Cow;

use super::{clean::is_tracking_param, engines::SearchEngine};
use crate::js;
use url::Url;

struct CompiledTemplate {
    engine: SearchEngine,
    template: Url,
    bare_host: String,
    query_pairs: Vec<(String, String)>,
    /// Set when the template matches a standard query-param search (`https://host/path?param=%s`)
    /// with no port, no path placeholder, and no fragment.
    simple_query_param: Option<String>,
}

pub struct SearchTemplates {
    templates: Vec<CompiledTemplate>,
    /// Bitmask of lowercase ASCII first bytes of all compiled templates' `bare_host`s.
    first_byte_mask: u128,
}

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

#[inline]
fn strip_www_ascii_ci(host: &str) -> &str {
    host.get(..4)
        .filter(|p| p.eq_ignore_ascii_case("www."))
        .map_or(host, |_| &host[4..])
}

#[inline]
fn valid_search_words(words: &str) -> Option<&str> {
    let trimmed = js::trim(words);
    if trimmed.is_empty()
        || words.contains(char::is_control)
        || words.contains(['\u{fffd}', '\u{2028}', '\u{2029}'])
        || words.contains(|c| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
    {
        return None;
    }
    Some(trimmed)
}

#[inline]
fn decode_form_component(raw: &str) -> Cow<'_, str> {
    if !raw.contains(['%', '+']) {
        return Cow::Borrowed(raw);
    }
    let mut pairs = url::form_urlencoded::parse(raw.as_bytes());
    match pairs.next() {
        Some((k, _)) => Cow::Owned(k.into_owned()),
        None => Cow::Borrowed(""),
    }
}

struct FastWebParts<'a> {
    authority: &'a str,
    bare: &'a str,
    path: &'a str,
    query: Option<&'a str>,
    query_has_percent: bool,
    fragment: Option<&'a str>,
}

/// Extract canonical ASCII `http(s)` parts guaranteed unchanged by WHATWG `Url::parse`.
fn try_fast_web_parts(url: &str) -> Option<FastWebParts<'_>> {
    let rest = if url.len() >= 8 && url.as_bytes()[..8].eq_ignore_ascii_case(b"https://") {
        &url[8..]
    } else if url.len() >= 7 && url.as_bytes()[..7].eq_ignore_ascii_case(b"http://") {
        &url[7..]
    } else {
        return None;
    };
    let auth_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..auth_end];
    if authority.is_empty()
        || !authority
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
    {
        return None;
    }
    let bare = strip_www_ascii_ci(authority);
    let tail = &rest[auth_end..];
    let (before_hash, fragment) = match tail.find('#') {
        Some(i) => (&tail[..i], Some(&tail[i + 1..])),
        None => (tail, None),
    };
    let (path, query) = match before_hash.find('?') {
        Some(i) => (&before_hash[..i], Some(&before_hash[i + 1..])),
        None => (before_hash, None),
    };
    let mut query_has_percent = false;
    if let Some(q) = query {
        for b in q.bytes() {
            if !b.is_ascii_graphic() || matches!(b, b'\\' | b'"' | b'<' | b'>' | b'`' | b'\'') {
                return None;
            }
            if b == b'%' {
                query_has_percent = true;
            }
        }
    }
    if let Some(f) = fragment
        && !f
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'\\' | b'"' | b'<' | b'>' | b'`'))
    {
        return None;
    }
    Some(FastWebParts {
        authority,
        bare,
        path,
        query,
        query_has_percent,
        fragment,
    })
}

#[inline]
fn path_matches_template(raw_path: &str, template_path: &str) -> bool {
    raw_path == template_path || (raw_path.is_empty() && template_path == "/")
}

/// Zero-alloc check for whether a fast-path ASCII query matches `param` with valid non-empty words.
fn simple_query_matches(query: &str, query_has_percent: bool, param: &str) -> bool {
    let mut found_raw: Option<(&str, &str)> = None;
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (raw_name, raw_value) = pair.split_once('=').unwrap_or((pair, ""));
        let name_matches = if !raw_name.contains(['%', '+']) {
            raw_name == param
        } else {
            decode_form_component(raw_name).as_ref() == param
        };
        if !name_matches {
            continue;
        }
        if found_raw.is_some() {
            return false;
        }
        found_raw = Some((pair, raw_value));
    }
    let Some((pair, raw_value)) = found_raw else {
        return false;
    };
    if query_has_percent && !js::is_valid_uri_component(query) {
        return false;
    }
    if !raw_value.as_bytes().contains(&b'%') {
        // Every byte in `query` is already ASCII graphic (`0x21..=0x7E`), so `'+'` decodes to `' '`
        // and all other bytes are valid printable non-whitespace ASCII.
        return raw_value.bytes().any(|b| b != b'+');
    }
    url::form_urlencoded::parse(pair.as_bytes())
        .next()
        .is_some_and(|(_, v)| valid_search_words(&v).is_some())
}

/// Decode a fast-path ASCII query value (replacing `+` with `' '` without `form_urlencoded` when no `%`).
fn decode_simple_words(pair: &str, raw_value: &str) -> Option<String> {
    if !raw_value.as_bytes().contains(&b'%') {
        let trimmed = raw_value.trim_matches('+');
        if trimmed.is_empty() {
            return None;
        }
        let mut out = String::with_capacity(trimmed.len());
        for b in trimmed.bytes() {
            out.push(if b == b'+' { ' ' } else { b as char });
        }
        return Some(out);
    }
    let (_, value) = url::form_urlencoded::parse(pair.as_bytes()).next()?;
    valid_search_words(&value).map(str::to_owned)
}

impl SearchTemplates {
    pub fn new(engines: Vec<SearchEngine>) -> Self {
        let mut first_byte_mask = 0u128;
        let templates: Vec<CompiledTemplate> = engines
            .into_iter()
            .filter_map(|engine| {
                let template = Url::parse(&engine.url).ok()?;
                if engine.url.matches("%s").count() != 1 || !web_page(&template) {
                    return None;
                }
                let host = template.host_str()?;
                let bare_host = host.strip_prefix("www.").unwrap_or(host).to_owned();
                if let Some(&b) = bare_host.as_bytes().first()
                    && b < 128
                {
                    first_byte_mask |= 1u128 << b.to_ascii_lowercase();
                }
                let query_pairs: Vec<(String, String)> = template
                    .query_pairs()
                    .map(|(k, v)| (k.into_owned(), v.into_owned()))
                    .collect();
                let simple_query_param = if template.port().is_none()
                    && !template.path().contains("%s")
                    && template.fragment().is_none()
                    && query_pairs.len() == 1
                    && query_pairs[0].1 == "%s"
                {
                    Some(query_pairs[0].0.clone())
                } else {
                    None
                };
                Some(CompiledTemplate {
                    engine,
                    template,
                    bare_host,
                    query_pairs,
                    simple_query_param,
                })
            })
            .collect();
        Self {
            templates,
            first_byte_mask,
        }
    }

    #[inline]
    fn host_may_match(&self, url: &str) -> bool {
        let Some((_, after)) = url.split_once("://") else {
            return false;
        };
        let Some(authority) = after.split(['/', '?', '#']).next() else {
            return false;
        };
        if authority.is_ascii() && !authority.contains([':', '@', '%', '\\']) {
            let bare = strip_www_ascii_ci(authority);
            let Some(&first) = bare.as_bytes().first() else {
                return false;
            };
            if (self.first_byte_mask & (1u128 << first.to_ascii_lowercase())) == 0 {
                return false;
            }
            return self
                .templates
                .iter()
                .any(|t| t.bare_host.eq_ignore_ascii_case(bare));
        }
        true
    }

    /// Lightweight equivalent of `self.recognize(url).is_some()` that skips parameter collection,
    /// tracking-parameter classification, sorting, and `PastSearch` allocations.
    pub fn is_search(&self, url: &str) -> bool {
        if !self.host_may_match(url) {
            return false;
        }
        if let Some(parts) = try_fast_web_parts(url) {
            let mut parsed: Option<Url> = None;
            for compiled in &self.templates {
                if !compiled.bare_host.eq_ignore_ascii_case(parts.bare) {
                    continue;
                }
                if let Some(param) = compiled.simple_query_param.as_deref() {
                    if !path_matches_template(parts.path, compiled.template.path()) {
                        continue;
                    }
                    let Some(q) = parts.query else {
                        continue;
                    };
                    if simple_query_matches(q, parts.query_has_percent, param) {
                        return true;
                    }
                } else {
                    let page = match parsed.as_ref() {
                        Some(page) => page,
                        None => {
                            let Ok(page) = Url::parse(url) else {
                                return false;
                            };
                            if !web_page(&page) {
                                return false;
                            }
                            parsed.insert(page)
                        }
                    };
                    if searched_words_compiled(page, compiled).is_some() {
                        return true;
                    }
                }
            }
            return false;
        }
        let Ok(page) = Url::parse(url) else {
            return false;
        };
        if !web_page(&page) {
            return false;
        }
        self.templates
            .iter()
            .any(|compiled| searched_words_compiled(&page, compiled).is_some())
    }

    pub fn recognize(&self, url: &str) -> Option<PastSearch> {
        if !self.host_may_match(url) {
            return None;
        }
        if let Some(parts) = try_fast_web_parts(url) {
            let mut parsed: Option<Url> = None;
            let mut query_valid: Option<bool> = None;
            for (index, compiled) in self.templates.iter().enumerate() {
                if !compiled.bare_host.eq_ignore_ascii_case(parts.bare) {
                    continue;
                }
                if let Some(param) = compiled.simple_query_param.as_deref() {
                    if !path_matches_template(parts.path, compiled.template.path()) {
                        continue;
                    }
                    let Some(q) = parts.query else {
                        continue;
                    };
                    // Single pass over `q.split('&')` for both `param` extraction and non-tracking params.
                    let mut found_pair: Option<(&str, &str)> = None;
                    let mut duplicate_param = false;
                    let mut filter = None;
                    let mut parameters = Vec::new();
                    for pair in q.split('&') {
                        if pair.is_empty() {
                            continue;
                        }
                        let (raw_name, raw_val) = pair.split_once('=').unwrap_or((pair, ""));
                        if !raw_name.contains(['%', '+']) {
                            if raw_name == param {
                                if found_pair.is_some() {
                                    duplicate_param = true;
                                    break;
                                }
                                found_pair = Some((pair, raw_val));
                                continue;
                            }
                            if tracking(&compiled.engine.id, raw_name)
                                || is_tracking_param(raw_name, parts.authority)
                            {
                                continue;
                            }
                            let value = if !raw_val.contains(['%', '+']) {
                                Cow::Borrowed(raw_val)
                            } else {
                                url::form_urlencoded::parse(pair.as_bytes())
                                    .next()
                                    .map(|(_, v)| Cow::Owned(v.into_owned()))
                                    .unwrap_or(Cow::Borrowed(""))
                            };
                            filter =
                                filter.or_else(|| section(&compiled.engine.id, raw_name, &value));
                            parameters.push((raw_name.to_owned(), value.into_owned()));
                        } else if let Some((name, value)) =
                            url::form_urlencoded::parse(pair.as_bytes()).next()
                        {
                            if name == param {
                                if found_pair.is_some() {
                                    duplicate_param = true;
                                    break;
                                }
                                found_pair = Some((pair, raw_val));
                                continue;
                            }
                            if tracking(&compiled.engine.id, &name)
                                || is_tracking_param(&name, parts.authority)
                            {
                                continue;
                            }
                            filter = filter.or_else(|| section(&compiled.engine.id, &name, &value));
                            parameters.push((name.into_owned(), value.into_owned()));
                        }
                    }
                    if duplicate_param {
                        continue;
                    }
                    let Some((pair, raw_val)) = found_pair else {
                        continue;
                    };
                    if parts.query_has_percent {
                        let valid =
                            *query_valid.get_or_insert_with(|| js::is_valid_uri_component(q));
                        if !valid {
                            continue;
                        }
                    }
                    let Some(words) = decode_simple_words(pair, raw_val) else {
                        continue;
                    };
                    if parameters.len() > 1 {
                        parameters.sort();
                    }
                    let fragment = parts
                        .fragment
                        .filter(|_| compiled.engine.custom)
                        .map(str::to_owned);
                    return Some(PastSearch {
                        key: SearchKey {
                            engine: index,
                            words,
                            parameters,
                            fragment,
                        },
                        engine: compiled.engine.name.clone(),
                        engine_url: compiled.engine.url.clone(),
                        filter,
                    });
                } else {
                    let page = match parsed.as_ref() {
                        Some(page) => page,
                        None => {
                            let page = Url::parse(url).ok()?;
                            if !web_page(&page) {
                                return None;
                            }
                            parsed.insert(page)
                        }
                    };
                    if let Some(found) = recognize_parsed(index, page, compiled) {
                        return Some(found);
                    }
                }
            }
            return None;
        }
        let page = Url::parse(url).ok()?;
        if !web_page(&page) {
            return None;
        }
        self.templates
            .iter()
            .enumerate()
            .find_map(|(index, compiled)| recognize_parsed(index, &page, compiled))
    }
}

fn recognize_parsed(index: usize, page: &Url, compiled: &CompiledTemplate) -> Option<PastSearch> {
    let words = searched_words_compiled(page, compiled)?;
    let host = page.host_str()?;
    let mut filter = None;
    let mut parameters = Vec::new();
    for (name, value) in page.query_pairs() {
        if compiled.query_pairs.iter().any(|(key, _)| key == &name)
            || tracking(&compiled.engine.id, &name)
            || is_tracking_param(&name, host)
        {
            continue;
        }
        filter = filter.or_else(|| section(&compiled.engine.id, &name, &value));
        parameters.push((name.into_owned(), value.into_owned()));
    }
    if parameters.len() > 1 {
        parameters.sort();
    }
    let fragment = page
        .fragment()
        .filter(|_| compiled.template.fragment().is_none() && compiled.engine.custom)
        .map(str::to_owned);
    Some(PastSearch {
        key: SearchKey {
            engine: index,
            words,
            parameters,
            fragment,
        },
        engine: compiled.engine.name.clone(),
        engine_url: compiled.engine.url.clone(),
        filter,
    })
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

fn searched_words_compiled(page: &Url, compiled: &CompiledTemplate) -> Option<String> {
    fn bare(host: &str) -> &str {
        host.strip_prefix("www.").unwrap_or(host)
    }
    if bare(page.host_str()?) != compiled.bare_host || page.port() != compiled.template.port() {
        return None;
    }
    let mut words = None;
    let template = &compiled.template;
    if template.path().contains("%s") {
        let encoded = extract(page.path(), template.path())?;
        if encoded.contains('/') {
            return None;
        }
        words = Some(js::decode_uri_component(&encoded)?);
    } else if page.path() != template.path() {
        return None;
    }
    for (param, pattern) in &compiled.query_pairs {
        let mut matches = page.query_pairs().filter(|(name, _)| *name == *param);
        let (_, value) = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        if pattern.contains("%s") {
            words = Some(extract(&value, pattern)?);
        } else if value != *pattern {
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
    if page.query().is_some_and(|q| !js::is_valid_uri_component(q)) {
        return None;
    }
    valid_search_words(&words).map(str::to_owned)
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
    if page.query().is_some_and(|q| !js::is_valid_uri_component(q)) {
        return None;
    }
    valid_search_words(&words).map(str::to_owned)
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
            assert!(!templates.is_search(url), "{url}");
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
        assert!(templates.is_search(
            "https://search.example/find?term=caf%C3%A9+%26+C%2B%2B+%F0%9F%A5%90&type=web"
        ));
        assert_eq!(
            templates
                .recognize("https://search.example/topics/C++%20%2520")
                .unwrap()
                .words(),
            "C++ %20"
        );
        assert!(templates.is_search("https://search.example/topics/C++%20%2520"));
        assert!(
            templates
                .recognize("https://search.example/find?term=cats&type=users")
                .is_none()
        );
        assert!(!templates.is_search("https://search.example/find?term=cats&type=users"));
    }

    #[test]
    fn is_search_matches_recognize_across_fast_and_fallback_paths() {
        let mut engines = built_in_engines();
        engines.push(engine_for(
            "custom",
            Some("https://www.google.com/custom?kind=docs&q=%s"),
        ));
        engines.push(engine_for(
            "custom",
            Some("https://frag.example/search#query=%s"),
        ));
        let templates = SearchTemplates::new(engines);
        let cases = [
            "https://www.google.com/search?q=rust+async&client=chrome&utm_source=x&udm=2",
            "https://WWW.GOOGLE.COM/search?q=rust&client=chrome",
            "http://google.com/search?q=caf%C3%A9&ved=123#section",
            "https://duckduckgo.com?q=rust",
            "https://duckduckgo.com/?q=rust&t=h_&ia=images",
            "https://www.google.com/search?%71=encoded+key&client=chrome",
            "https://www.google.com/search?q=hello&%71=dup",
            "https://www.google.com/search?q=+++&client=chrome",
            "https://www.google.com/search?q=rust&bad=%FF",
            "https://www.google.com/search?q=rust&bad=%E0%A4%A",
            "https://www.google.com/search?q=rust%E2%80%AEbidi",
            "https://www.google.com/search?q=rust'quote",
            "https://www.google.com/search?q=rust space",
            "https://www.google.com/search?q=café",
            "https://www.google.com/custom?kind=docs&q=traits&extra=1",
            "https://www.google.com/custom?kind=other&q=traits",
            "https://frag.example/search#query=rust%20lang",
            "https://frag.example/search#other=rust",
            "https://example.com/search?q=not-an-engine",
            "about:blank",
            "not a url",
        ];
        for url in cases {
            let rec = templates.recognize(url);
            assert_eq!(
                templates.is_search(url),
                rec.is_some(),
                "mismatch for {url}"
            );
        }
        // Verify fast-path recognize matches full Url::parse recognize_parsed on tricky Google URLs.
        let tricky = "https://WWW.GOOGLE.COM/search?q=caf%C3%A9+%26+C%2B%2B&client=chrome&utm_source=abc&udm=2&z=2&a=1#frag";
        let fast = templates.recognize(tricky).unwrap();
        let parsed = Url::parse(tricky).unwrap();
        let slow = recognize_parsed(0, &parsed, &templates.templates[0]).unwrap();
        assert_eq!(fast.key, slow.key);
        assert_eq!(fast.engine, slow.engine);
        assert_eq!(fast.engine_url, slow.engine_url);
        assert_eq!(fast.filter, slow.filter);
    }
}
