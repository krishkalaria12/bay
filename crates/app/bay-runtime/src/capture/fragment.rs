//! Shortest text fragment (`#:~:text=`) that uniquely locates a selection on its page.

use std::sync::LazyLock;

use bay_core::js::encode_uri_component;
use regex::Regex;
use serde::Deserialize;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextFragment {
    pub prefix: Option<String>,
    pub start: String,
    pub end: Option<String>,
    pub suffix: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectionContext {
    pub selected: String,
    pub before: String,
    pub after: String,
    pub page_text: String,
}

const MAX_EXACT_WORDS: usize = 10;
const RANGE_WORDS: usize = 3;
const MAX_CONTEXT_WORDS: usize = 5;

static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
static LINES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\n\s*").unwrap());
static WORD_END: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}\p{N}_]+$").unwrap());
static WORD_START: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\p{L}\p{N}_]+").unwrap());

fn normalize(s: &str) -> String {
    SPACES.replace_all(s, " ").trim().to_owned()
}

fn words_of(s: &str) -> Vec<String> {
    normalize(s)
        .split(' ')
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

fn occurrences(haystack: &str, needle: &str) -> usize {
    if needle.is_empty() {
        return 0;
    }
    let (mut count, mut from) = (0, 0);
    while let Some(at) = haystack[from..].find(needle) {
        count += 1;
        let i = from + at;
        from = i + haystack[i..].chars().next().map_or(1, char::len_utf8);
    }
    count
}

fn last_words(words: &[String], n: usize) -> &[String] {
    if n == 0 {
        words
    } else {
        &words[words.len().saturating_sub(n)..]
    }
}

fn to_word_boundaries(c: &SelectionContext) -> (String, String, String) {
    let head = if WORD_START.is_match(&c.selected) {
        WORD_END.find(&c.before).map_or("", |m| m.as_str())
    } else {
        ""
    };
    let tail = if WORD_END.is_match(&c.selected) {
        WORD_START.find(&c.after).map_or("", |m| m.as_str())
    } else {
        ""
    };
    (
        format!("{head}{}{tail}", c.selected),
        c.before[..c.before.len() - head.len()].to_owned(),
        c.after[tail.len()..].to_owned(),
    )
}

pub fn choose_text_fragment(context: &SelectionContext) -> Option<TextFragment> {
    let (selected, before, after) = to_word_boundaries(context);
    let blocks: Vec<String> = LINES
        .split(&selected)
        .map(normalize)
        .filter(|b| !b.is_empty())
        .collect();
    if blocks.is_empty() {
        return None;
    }
    let page = normalize(&context.page_text).to_lowercase();
    let count = |text: &str| occurrences(&page, &text.to_lowercase());
    let all: Vec<String> = blocks.iter().flat_map(|b| words_of(b)).collect();
    let (before_words, after_words) = (words_of(&before), words_of(&after));
    let some = |s: String| (!s.is_empty()).then_some(s);

    if blocks.len() == 1 && all.len() <= MAX_EXACT_WORDS {
        let start = all.join(" ");
        if count(&start) <= 1 {
            return Some(TextFragment {
                start,
                ..Default::default()
            });
        }
        for n in 1.. {
            let prefix = last_words(&before_words, n).join(" ");
            let suffix = after_words[..n.min(after_words.len())].join(" ");
            let joined = [prefix.as_str(), start.as_str(), suffix.as_str()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if n >= MAX_CONTEXT_WORDS
                || n >= before_words.len().max(after_words.len())
                || count(&joined) <= 1
            {
                return Some(TextFragment {
                    prefix: some(prefix),
                    start,
                    end: None,
                    suffix: some(suffix),
                });
            }
        }
    }

    let (first, last) = (words_of(&blocks[0]), words_of(&blocks[blocks.len() - 1]));
    let most = if blocks.len() == 1 {
        all.len() / 2
    } else {
        first.len().min(last.len())
    };
    let mut n = RANGE_WORDS.min(most);
    if n < most && count(&first[..n].join(" ")) > 1 {
        let (mut lo, mut hi) = (n + 1, most);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if count(&first[..mid].join(" ")) > 1 {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        n = lo;
    }
    let start = first[..n.min(first.len())].join(" ");
    let end = Some(last_words(&last, n).join(" "));
    let prefix = (count(&start) > 1 && !before_words.is_empty())
        .then(|| last_words(&before_words, RANGE_WORDS).join(" "));
    Some(TextFragment {
        prefix,
        start,
        end,
        suffix: None,
    })
}

fn encode_term(s: &str) -> String {
    encode_uri_component(s).replace('-', "%2D")
}

pub fn text_directive(f: &TextFragment) -> String {
    let parts: Vec<String> = [
        f.prefix.as_ref().map(|p| format!("{}-", encode_term(p))),
        Some(encode_term(&f.start)),
        f.end.as_ref().map(|e| encode_term(e)),
        f.suffix.as_ref().map(|s| format!("-{}", encode_term(s))),
    ]
    .into_iter()
    .flatten()
    .filter(|p| !p.is_empty())
    .collect();
    format!("text={}", parts.join(","))
}

pub fn with_text_fragment(url: &str, fragment: &TextFragment) -> String {
    let (base, mut anchor) = url.split_once('#').unwrap_or((url, ""));
    if let Some(at) = anchor.find(":~:") {
        anchor = &anchor[..at];
    }
    format!("{base}#{anchor}:~:{}", text_directive(fragment))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(selected: &str, before: &str, page_text: &str) -> SelectionContext {
        SelectionContext {
            selected: selected.into(),
            before: before.into(),
            after: String::new(),
            page_text: page_text.into(),
        }
    }

    #[test]
    fn exact_range_disambiguation_multi_paragraph_and_boundaries() {
        let f = choose_text_fragment(&ctx("a meaningful quote", "", "a meaningful quote")).unwrap();
        assert_eq!(
            with_text_fragment("https://example.com/#section:~:text=old", &f),
            "https://example.com/#section:~:text=a%20meaningful%20quote"
        );

        let words = vec!["a"; 2000].join(" ");
        let thousand = vec!["a"; 1000].join(" ");
        assert_eq!(
            choose_text_fragment(&ctx(&words, "intro ", &format!("intro {words}"))),
            Some(TextFragment {
                prefix: Some("intro".into()),
                start: thousand.clone(),
                end: Some(thousand),
                suffix: None
            })
        );

        let sel = "one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen";
        let w: Vec<&str> = sel.split(' ').collect();
        for u in 4..=8 {
            let f = choose_text_fragment(&ctx(
                sel,
                "",
                &format!("{sel}\n{} different", w[..u - 1].join(" ")),
            ))
            .unwrap();
            assert_eq!(
                (f.start.as_str(), f.end.as_deref()),
                (
                    w[..u].join(" ").as_str(),
                    Some(w[w.len() - u..].join(" ").as_str())
                )
            );
        }

        let mp = "the first paragraph has enough words\nthe final paragraph ends here";
        assert_eq!(
            choose_text_fragment(&ctx(mp, "", mp)),
            Some(TextFragment {
                start: "the first paragraph".into(),
                end: Some("paragraph ends here".into()),
                ..Default::default()
            })
        );

        let c = SelectionContext {
            selected: "ell".into(),
            before: "say h".into(),
            after: "o there".into(),
            page_text: "say hello there and hello again".into(),
        };
        assert_eq!(
            text_directive(&choose_text_fragment(&c).unwrap()),
            "text=say-,hello,-there"
        );
        assert!(choose_text_fragment(&ctx("  \n ", "", "x")).is_none());
        assert_eq!(
            text_directive(&TextFragment {
                start: "re-use".into(),
                ..Default::default()
            }),
            "text=re%2Duse"
        );
    }
}
