//! The link preview (components/site/previewService.ts summary, LinkPreviewCard.tsx): what the page at a link held
//! with ⇧ says about itself, fetched without the user's cookies, and where its card sits.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use super::selection::Rect;

/// How long a preview waits for the page (PREVIEW_TIMEOUT_MS).
pub const PREVIEW_TIMEOUT_MS: u64 = 8_000;
/// The card's width.
pub const CARD_WIDTH: f64 = 320.;

pub const NO_SUMMARY: &str = "No summary available.";
pub const UNREACHABLE: &str = "Couldn’t load a preview for this link.";
pub const LOADING: &str = "Loading preview…";

// Links to files, which a preview would download whole.
static FILE_LINK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\.(?:zip|dmg|pkg|exe|msi|iso|img|tar|gz|tgz|bz2|xz|7z|rar|pdf|mp4|mov|mkv|webm|avi|mp3|m4a|wav|flac|apk|ipa)$").unwrap()
});
static TITLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<title[^>]*>(.*?)</title>").unwrap());
static DESCRIPTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<meta[^>]+name=["']description["'][^>]+content=(?:"([^"]*)"|'([^']*)')"#)
        .unwrap()
});
static DESCRIPTION_AFTER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<meta[^>]+content=(?:"([^"]*)"|'([^']*)')[^>]+name=["']description["']"#)
        .unwrap()
});
static PARAGRAPH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<p[^>]*>(.*?)</p>").unwrap());
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
static ENTITY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)&(#x[0-9a-f]+|#\d+|[a-z]+);").unwrap());
static SPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

fn decode_entities(text: &str) -> String {
    ENTITY
        .replace_all(text, |c: &regex::Captures| {
            let code = &c[1];
            let named = match code.to_lowercase().as_str() {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                _ => None,
            };
            let numeric = || {
                let digits = code.strip_prefix('#')?;
                let n = match digits.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                    None => digits.parse().ok()?,
                };
                char::from_u32(n).filter(|_| n > 0)
            };
            named
                .or_else(numeric)
                .map_or_else(|| c[0].to_owned(), String::from)
        })
        .into_owned()
}

/// What the card says of a page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    /// The page's own title; empty without one.
    pub title: String,
    pub text: String,
}

impl Summary {
    /// Words of Bay's about a page that says nothing of itself.
    pub fn note(text: &str) -> Self {
        Self {
            title: String::new(),
            text: text.to_owned(),
        }
    }
}

fn tidied(text: &str, longest: usize) -> String {
    let text = decode_entities(text);
    let text = SPACE.replace_all(&text, " ");
    let text = text.trim();
    let mut short: String = text.chars().take(longest).collect();
    if short.len() < text.len() {
        short.truncate(short.trim_end().len());
        short.push('…');
    }
    short
}

/// The summary of a page: its title, and its description or else its first paragraph.
pub fn summarise(html: &str) -> Summary {
    let stripped = |s: &str| TAG.replace_all(s, "").trim().to_owned();
    let title = TITLE.captures(html).map(|c| stripped(&c[1]));
    let title = tidied(&title.unwrap_or_default(), 120);
    let description = DESCRIPTION
        .captures(html)
        .or_else(|| DESCRIPTION_AFTER.captures(html))
        .and_then(|c| c.get(1).or_else(|| c.get(2)))
        .map(|m| tidied(m.as_str(), 300))
        .filter(|text| !text.is_empty());
    let text = description
        .or_else(|| {
            let paragraphs = PARAGRAPH.captures_iter(html);
            paragraphs
                .map(|c| tidied(&stripped(&c[1]), 300))
                .find(|text| !text.is_empty())
        })
        .unwrap_or_else(|| NO_SUMMARY.to_owned());
    Summary { title, text }
}

/// The request for a link's page (no cookies: the app's requests keep none), or the answer at once for a link
/// that isn't fetched: a file, or no address at all.
pub fn request(url: &str) -> Result<Value, &'static str> {
    let parsed = url::Url::parse(url).map_err(|_| UNREACHABLE)?;
    if FILE_LINK.is_match(parsed.path()) {
        return Err(NO_SUMMARY);
    }
    Ok(json!({ "url": url, "method": "GET", "headers": [["Accept", "text/html"]] }))
}

/// The summary from the engine's answer ({status, headers, body}, or {error}; None when it never came).
pub fn summary_from_answer(answer: Option<&Value>) -> Summary {
    let Some(answer) = answer.filter(|a| a.get("error").is_none()) else {
        return Summary::note(UNREACHABLE);
    };
    let html = answer
        .get("headers")
        .and_then(|h| h.get("content-type"))
        .and_then(Value::as_str)
        .is_some_and(|t| t.to_lowercase().contains("html"));
    if !html {
        return Summary::note(NO_SUMMARY);
    }
    summarise(
        answer
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    )
}

/// Where the card sits in the page's area: beside the link (CSS px, scaled by the zoom), kept inside.
pub fn card_origin(rect: Rect, zoom: f64, area: (f64, f64)) -> (f64, f64) {
    let left = ((rect.x + rect.width) * zoom + 8.)
        .min(area.0 - CARD_WIDTH - 8.)
        .max(8.);
    let top = (rect.y * zoom).min(area.1 - 180.).max(8.);
    (left, top)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_description_can_contain_the_other_quote() {
        for html in [
            r#"<meta name="description" content="It's ready">"#,
            r#"<meta content="It's ready" name="description">"#,
        ] {
            assert_eq!(super::summarise(html).text, "It's ready");
        }
    }
    use super::*;

    fn html(body: &str) -> Value {
        json!({"status": 200, "headers": {"content-type": "text/html; charset=utf-8"}, "body": body})
    }

    #[test]
    fn a_page_goes_by_its_title_and_its_description_or_first_words() {
        let summary = summary_from_answer(Some(&html(
            "<html><head><title>Example</title><meta name='description' content='A page about examples'></head><body><p>The body of the page.</p></body></html>",
        )));
        assert_eq!(summary, said("Example", "A page about examples"));
        assert_eq!(
            summarise("<title>Example</title><p> </p><p>The body.</p>"),
            said("Example", "The body.")
        );
        assert_eq!(
            summarise("<title>Example</title>"),
            said("Example", NO_SUMMARY)
        );
    }

    fn said(title: &str, text: &str) -> Summary {
        Summary {
            title: title.into(),
            text: text.into(),
        }
    }

    #[test]
    fn a_page_that_is_not_html_has_no_summary() {
        assert_eq!(
            request("https://example.com/thing.pdf"),
            Err(NO_SUMMARY),
            "a file is never fetched"
        );
        let pdf =
            json!({"status": 200, "headers": {"content-type": "application/pdf"}, "body": "%PDF"});
        assert_eq!(summary_from_answer(Some(&pdf)), said("", NO_SUMMARY));
        assert_eq!(
            summary_from_answer(Some(&json!({"status": 200, "body": "<title>x</title>"}))),
            said("", NO_SUMMARY)
        );
    }

    #[test]
    fn a_page_that_cannot_be_reached_says_so() {
        assert_eq!(
            summary_from_answer(Some(&json!({"error": "no answer"}))),
            said("", UNREACHABLE)
        );
        assert_eq!(summary_from_answer(None), said("", UNREACHABLE));
        assert_eq!(request("not a link"), Err(UNREACHABLE));
    }

    #[test]
    fn the_preview_asks_for_html_and_sends_no_cookies() {
        let spec = request("https://example.com/").unwrap();
        assert_eq!(spec["headers"], json!([["Accept", "text/html"]]));
        assert!(spec.get("credentials").is_none());
        assert!(
            spec["headers"]
                .as_array()
                .unwrap()
                .iter()
                .all(|h| h[0] != "Cookie")
        );
    }

    #[test]
    fn entities_tags_and_space_are_tidied() {
        assert_eq!(
            summarise("<title>A &amp; B &#8212; &#x41;</title><p>one\n  <b>two</b></p>"),
            said("A & B — A", "one two")
        );
        assert_eq!(summarise("<div></div>"), said("", NO_SUMMARY));
        let long = summarise(&format!("<p>{}</p>", "a".repeat(600))).text;
        assert_eq!(long, format!("{}…", "a".repeat(300)));
        assert_eq!(
            summarise("<title>&bogus; &#0;</title>").title,
            "&bogus; &#0;"
        );
    }
}
