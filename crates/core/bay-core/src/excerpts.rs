//! Local excerpts. Hosts own DNS, TLS and cancellation. Neither tool persists page text or requests.
use std::collections::HashSet;
use std::net::IpAddr;

use scraper::{ElementRef, Html, Selector};
use serde::Deserialize;
use unicode_segmentation::UnicodeSegmentation;
use url::{Position, Url};

#[derive(Deserialize)]
struct Article {
    token: String,
    title: String,
    paragraphs: Vec<String>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ReaderPassage {
    pub paragraph: u32,
    pub text: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ReaderHighlights {
    pub token: String,
    pub title: String,
    pub passages: Vec<ReaderPassage>,
}

// Preserve punctuation, case and word boundaries. Never cut a sentence to fit the sheet.
fn sentences(text: &str) -> impl Iterator<Item = &str> {
    text.unicode_sentences().map(str::trim).filter(|s| {
        (28..=360).contains(&s.chars().count())
            && s.chars().filter(|c| c.is_alphabetic()).take(12).count() == 12
    })
}

/// Select at most one sentence per paragraph. Spread the choices over the whole article.
#[uniffi::export]
pub fn reader_highlights(document: String) -> Option<ReaderHighlights> {
    if document.len() > 512 * 1024 {
        return None;
    }
    let article: Article = serde_json::from_str(&document).ok()?;
    if article.token.is_empty()
        || article.paragraphs.len() > 400
        || article
            .paragraphs
            .iter()
            .flat_map(|p| p.chars())
            .take(400)
            .count()
            < 400
    {
        return None;
    }
    let mut seen = HashSet::new();
    let rows: Vec<_> = article
        .paragraphs
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let text = sentences(p).find(|s| {
                seen.insert(
                    s.split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .to_lowercase(),
                )
            })?;
            Some(ReaderPassage {
                paragraph: i as u32,
                text: text.to_owned(),
            })
        })
        .collect();
    if rows.len() < 2 {
        return None;
    }
    let count = rows.len().min(4);
    let passages = (0..count)
        .map(|i| rows[i * (rows.len() - 1) / (count - 1)].clone())
        .collect();
    Some(ReaderHighlights {
        token: article.token,
        title: article.title,
        passages,
    })
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ComparisonSource {
    pub url: String,
    pub host: String,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct ComparisonRequest {
    pub request: String,
    pub byte_limit: u32,
}

const RESPONSE_LIMIT: usize = 1024 * 1024;

/// Only direct HTTPS article links. Exclude IP literals, intranet names, userinfo, alternate
/// ports and query strings (which can carry search terms, signed URLs or session credentials).
fn candidate(raw: &str) -> Option<ComparisonSource> {
    if raw.len() > 2048 || raw.contains(['\\', '\r', '\n', '\t']) {
        return None;
    }
    let mut url = Url::parse(raw).ok()?;
    url.set_fragment(None);
    let host = url.domain()?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.query().is_some()
        || host.len() > 253
        || !host.contains('.')
        || host.split('.').any(|part| {
            part.is_empty()
                || part.len() > 63
                || part.starts_with('-')
                || part.ends_with('-')
                || !part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        || matches!(
            host.rsplit('.').next()?,
            "localhost"
                | "localdomain"
                | "local"
                | "lan"
                | "internal"
                | "intranet"
                | "corp"
                | "home"
                | "arpa"
                | "onion"
                | "test"
                | "invalid"
                | "example"
        )
    {
        return None;
    }
    Some(ComparisonSource {
        url: url.to_string(),
        host: host.to_owned(),
    })
}

/// The chooser receives canonical URLs only, never labels a site can use to disguise a destination.
#[uniffi::export]
pub fn comparison_sources(document: String, privately: bool) -> Vec<ComparisonSource> {
    if privately || document.len() > 512 * 1024 {
        return vec![];
    }
    let links: Vec<String> = serde_json::from_str(&document).unwrap_or_default();
    let mut seen = HashSet::new();
    links
        .iter()
        .filter_map(|link| candidate(link))
        .filter(|source| seen.insert(source.url.clone()))
        .take(16)
        .collect()
}

/// Selection order is page order. Revalidate the chosen set at the point of consent.
#[uniffi::export]
pub fn comparison_selection(
    sources: Vec<ComparisonSource>,
    privately: bool,
) -> Vec<ComparisonSource> {
    if privately || !(2..=3).contains(&sources.len()) {
        return vec![];
    }
    let mut seen = HashSet::new();
    if sources
        .iter()
        .any(|s| candidate(&s.url).as_ref() != Some(s) || !seen.insert(&s.url))
    {
        return vec![];
    }
    sources
}

// Conservatively exclude special-use space, including IPv4 translations and IPv6 tunnels.
// Hosts connect to the checked numeric endpoint directly, without a second DNS lookup.
fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => !matches!(
            ip.octets(),
            [0 | 10 | 127 | 224..=255, ..]
                | [100, 64..=127, ..]
                | [169, 254, ..]
                | [172, 16..=31, ..]
                | [192, 0, 0 | 2, _]
                | [192, 88, 99, _]
                | [192, 168, ..]
                | [198, 18 | 19, ..]
                | [198, 51, 100, _]
                | [203, 0, 113, _]
        ),
        IpAddr::V6(ip) => {
            let [a, b, ..] = ip.segments();
            (0x2000..=0x3fff).contains(&a)
                && !matches!(
                    (a, b),
                    (0x2001, 0..=0x1ff | 0xdb8) | (0x2002, _) | (0x3fff, 0..=0xfff)
                )
        }
    }
}

/// No cookie jar, referrer, auth headers, HTTP proxy, cached redirects or subresources.
#[uniffi::export]
pub fn comparison_request(
    source: ComparisonSource,
    addresses: Vec<String>,
    privately: bool,
) -> Option<ComparisonRequest> {
    if privately
        || candidate(&source.url)? != source
        || addresses.is_empty()
        || !addresses.iter().all(|s| s.parse().is_ok_and(public_ip))
    {
        return None;
    }
    let url = Url::parse(&source.url).ok()?;
    let path = &url[Position::BeforePath..];
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {}\r\nAccept: text/html\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n",
        source.host
    );
    Some(ComparisonRequest {
        request,
        byte_limit: RESPONSE_LIMIT as u32,
    })
}

fn unchunk(mut bytes: &[u8]) -> Option<Vec<u8>> {
    let mut body = vec![];
    loop {
        let httparse::Status::Complete((offset, size)) = httparse::parse_chunk_size(bytes).ok()?
        else {
            return None;
        };
        bytes = bytes.get(offset..)?;
        if size == 0 {
            return (bytes == b"\r\n").then_some(body);
        }
        let (data, rest) = bytes.split_at_checked(usize::try_from(size).ok()?)?;
        body.extend_from_slice(data);
        bytes = rest.strip_prefix(b"\r\n")?;
    }
}

// One complete response only. All redirects fail closed, including same-site redirects.
// Parsing HTML here keeps scripts, tracking pixels and other network loads out of the browser.
fn html_body(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut headers = [httparse::EMPTY_HEADER; 128];
    let mut response = httparse::Response::new(&mut headers);
    let httparse::Status::Complete(start) = response.parse(bytes).ok()? else {
        return None;
    };
    if start > 32768 || response.code != Some(200) {
        return None;
    }
    let mut length = None;
    let mut chunked = false;
    let mut html = false;
    for header in response.headers.iter() {
        let value = std::str::from_utf8(header.value).ok()?.trim();
        match header.name.to_ascii_lowercase().as_str() {
            "content-type" => {
                let mut fields = value.split(';').map(str::trim);
                if html || !fields.next()?.eq_ignore_ascii_case("text/html") {
                    return None;
                }
                for field in fields {
                    if let Some((name, encoding)) = field.split_once('=')
                        && name.trim().eq_ignore_ascii_case("charset")
                        && !encoding
                            .trim()
                            .trim_matches('"')
                            .eq_ignore_ascii_case("utf-8")
                    {
                        return None;
                    }
                }
                html = true;
            }
            "content-length" => {
                if length.is_some() {
                    return None;
                }
                length = Some(value.parse::<usize>().ok()?);
            }
            "transfer-encoding" => {
                if chunked || !value.eq_ignore_ascii_case("chunked") {
                    return None;
                }
                chunked = true;
            }
            "content-encoding" if !value.eq_ignore_ascii_case("identity") => return None,
            _ => {}
        }
    }
    let body = &bytes[start..];
    if !html || length.is_some_and(|size| size != body.len() || chunked) {
        return None;
    }
    if chunked {
        unchunk(body)
    } else {
        Some(body.to_vec())
    }
}

/// Return just one intact quotation, or a per-source failure. Prefer article text over page chrome.
#[uniffi::export]
pub fn comparison_excerpt(response: Vec<u8>) -> Option<String> {
    if response.len() > RESPONSE_LIMIT {
        return None;
    }
    let body = html_body(&response)?;
    let document = Html::parse_document(std::str::from_utf8(&body).ok()?);
    for pattern in ["article p, main p", "p"] {
        let selector = Selector::parse(pattern).ok()?;
        for paragraph in document.select(&selector).take(400) {
            if paragraph
                .ancestors()
                .chain(paragraph.descendants())
                .filter_map(ElementRef::wrap)
                .any(|e| {
                    matches!(
                        e.value().name(),
                        "nav"
                            | "aside"
                            | "header"
                            | "footer"
                            | "form"
                            | "script"
                            | "style"
                            | "template"
                            | "noscript"
                            | "svg"
                            | "button"
                    ) || e.attr("hidden").is_some()
                        || e.attr("aria-hidden") == Some("true")
                })
            {
                continue;
            }
            let text = paragraph.text().collect::<String>();
            if let Some(sentence) = sentences(&text).next() {
                return Some(sentence.to_owned());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const QUOTE: &str = "The coast was still visible from the hill above the harbour.";

    fn article(paragraphs: &[String]) -> Option<ReaderHighlights> {
        reader_highlights(
            json!({"title": "Story", "token": "here", "paragraphs": paragraphs}).to_string(),
        )
    }

    #[test]
    fn reader_accepts_bounded_titles_and_rejects_malformed_utf16() {
        let paragraphs: Vec<_> = (0..8)
            .map(|i| {
                format!("Island {i}. {QUOTE} {i} has a different harbour on its northern coast.")
            })
            .collect();
        for n in [238, 239, 240] {
            let title = crate::js::slice(&format!("{}😀", "a".repeat(n)), 240);
            let document =
                json!({"title": title, "token": "here", "paragraphs": paragraphs}).to_string();
            assert_eq!(reader_highlights(document.clone()).unwrap().title, title);
            assert!(reader_highlights(document.replace(&title, r"\ud800")).is_none());
        }
    }

    #[test]
    fn highlights_are_distinct_in_order_and_address_the_original_paragraph() {
        let mut paragraphs = vec![QUOTE.to_owned(), QUOTE.repeat(2), QUOTE.to_lowercase()];
        paragraphs.extend(
            (0..8).map(|i| format!("This is a different paragraph about island number {i}.")),
        );
        let highlights = article(&paragraphs).unwrap();
        assert_eq!(highlights.title, "Story");
        assert_eq!(highlights.token, "here");
        assert_eq!(highlights.passages.len(), 4);
        let mut seen = HashSet::new();
        for p in &highlights.passages {
            assert!(paragraphs[p.paragraph as usize].contains(&p.text));
            assert!(seen.insert(p.text.to_lowercase()));
        }
        assert!(
            highlights
                .passages
                .windows(2)
                .all(|pair| pair[0].paragraph < pair[1].paragraph)
        );
        assert_eq!(highlights.passages.first().unwrap().paragraph, 0);
        assert_eq!(highlights.passages.last().unwrap().paragraph, 10);
    }

    #[test]
    fn short_or_repetitive_articles_keep_reader() {
        assert!(article(&[QUOTE.to_owned(), QUOTE.to_lowercase()]).is_none());
        assert!(article(&vec![QUOTE.to_owned(); 12]).is_none());
        assert!(reader_highlights("null".into()).is_none());
    }

    #[test]
    fn chooser_requires_distinct_explicit_public_links_and_a_regular_session() {
        let mut links = vec!["https://news.example.com/one#top".to_string()];
        links.extend((0..32).map(|i| format!("https://site{i}.com/article")));
        let json = serde_json::to_string(&links).unwrap();
        assert!(comparison_sources(json.clone(), true).is_empty());
        let links = comparison_sources(json, false);
        assert_eq!(links.len(), 16);
        assert_eq!(links[0].url, "https://news.example.com/one");
        for n in [0, 1, 4] {
            assert!(comparison_selection(links[..n].to_vec(), false).is_empty());
        }
        assert!(comparison_selection(links[..2].to_vec(), true).is_empty());
        assert!(comparison_selection(vec![links[0].clone(); 2], false).is_empty());
        assert_eq!(
            comparison_selection(links[..3].to_vec(), false),
            &links[..3]
        );
        for raw in [
            "http://example.com/a",
            "https://a:b@example.com/",
            "https://example.com/?token=h",
            "https://example.com:8080/",
            "https://localhost/",
            "https://laptop.local/",
            "https://router.home.arpa",
            "https://printer.lan.",
            "https://metadata.google.internal/",
            "https://2130706433/",
            "https://127.1/",
            "https://[::ffff:127.0.0.1]/",
            "file:///tmp",
        ] {
            assert!(candidate(raw).is_none(), "{raw}");
        }
    }

    #[test]
    fn check_every_address_before_building_a_credential_free_request() {
        let source = candidate("https://example.com/story#here").unwrap();
        let public = vec![
            "93.184.216.34".to_string(),
            "2606:4700:4700::1111".to_string(),
        ];
        assert!(comparison_request(source.clone(), public.clone(), true).is_none());
        assert!(comparison_request(source.clone(), vec![], false).is_none());
        for blocked in [
            "bad",
            "0.0.0.0",
            "127.0.0.1",
            "10.0.0.2",
            "100.64.0.1",
            "169.254.169.254",
            "172.16.1.1",
            "192.168.0.1",
            "192.0.2.1",
            "198.18.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "fd00::1",
            "fe80::11",
            "::ffff:192.168.0.1",
            "64:ff9b::a00:1",
            "2001:db8::1",
            "2002:a00:1::",
            "3fff::1",
            "ff02::1",
        ] {
            let mut mixed = public.clone();
            mixed.push(blocked.to_owned());
            assert!(
                comparison_request(source.clone(), mixed, false).is_none(),
                "{blocked}"
            );
        }
        let request = comparison_request(source, public, false).unwrap();
        assert_eq!(
            request.request,
            "GET /story HTTP/1.1\r\nHost: example.com\r\nAccept: text/html\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n"
        );
    }

    fn response(status: u16, headers: &str, body: &str) -> Option<String> {
        comparison_excerpt(format!("HTTP/1.1 {status} OK\r\nContent-Type: text/html; charset=UTF-8\r\n{headers}\r\n{body}").into_bytes())
    }

    #[test]
    fn each_source_succeeds_or_fails_independently_and_redirects_are_never_followed() {
        let body = format!(
            "<article><p hidden>Hidden paragraph that should not be selected.</p><p><script>ignore()</script>{QUOTE}</p><p>{QUOTE} Another sentence about the harbour.</p></article>"
        );
        assert_eq!(response(200, "", &body).as_deref(), Some(QUOTE));
        assert_eq!(
            response(
                200,
                "Transfer-Encoding: chunked\r\n",
                &format!("{:x}\r\n{body}\r\n0\r\n\r\n", body.len())
            )
            .as_deref(),
            Some(QUOTE)
        );
        for status in [301, 302, 303, 307, 308, 401, 403, 500] {
            assert!(response(status, "Location: https://127.0.0.1/\r\n", &body).is_none());
        }
        for headers in [
            "Content-Length: 1\r\n",
            "Transfer-Encoding: chunked\r\n",
            "Content-Encoding: gzip\r\n",
        ] {
            assert!(response(200, headers, &body).is_none());
        }
        assert!(response(200, "", "<script>ignored</script>").is_none());
        assert!(response(200, "", &body.repeat(5000)).is_none());
        assert_eq!(
            response(
                200,
                "",
                "<main><p>A <b>bright</b> day brought the ships &amp; their crews home.</p></main>"
            )
            .as_deref(),
            Some("A bright day brought the ships & their crews home.")
        );
    }
}
