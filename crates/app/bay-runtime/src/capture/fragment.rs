//! Links to selected text (packages/core textFragment.ts): the shortest text fragment (`#:~:text=`) that finds the
//! selection on its page, from the words round it.

use std::sync::LazyLock;

use bay_core::js::encode_uri_component;
use regex::Regex;
use serde::Deserialize;

/// A text directive's parts (TextFragment).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextFragment {
    pub prefix: Option<String>,
    pub start: String,
    pub end: Option<String>,
    pub suffix: Option<String>,
}

/// The selection and what surrounds it, as the page reports it (SelectionContext).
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

static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").expect("a regex"));
static LINES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\n\s*").expect("a regex"));
static WORD_END: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\p{L}\p{N}_]+$").expect("a regex"));
static WORD_START: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\p{L}\p{N}_]+").expect("a regex"));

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

/// How many times `needle` is in `haystack`, overlapping.
fn occurrences(haystack: &str, needle: &str) -> usize {
    if needle.is_empty() {
        return 0;
    }
    let mut count = 0;
    let mut from = 0;
    while let Some(at) = haystack[from..].find(needle) {
        count += 1;
        let i = from + at;
        from = i + haystack[i..].chars().next().map_or(1, char::len_utf8);
    }
    count
}

/// The last `n` words (`slice(-n)`: all of them for 0).
fn last_words(words: &[String], n: usize) -> &[String] {
    if n == 0 {
        words
    } else {
        &words[words.len().saturating_sub(n)..]
    }
}

/// The selection grown to whole words at its ends.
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

/// The fragment that finds the selection (chooseTextFragment): its exact words when they're few, else its first and
/// last words, with words before or after it until it's the only match on the page.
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
    let before_words = words_of(&before);
    let after_words = words_of(&after);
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
            let exhausted =
                n >= MAX_CONTEXT_WORDS || n >= before_words.len().max(after_words.len());
            let joined = [prefix.as_str(), start.as_str(), suffix.as_str()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if exhausted || count(&joined) <= 1 {
                return Some(TextFragment {
                    prefix: some(prefix),
                    start,
                    end: None,
                    suffix: some(suffix),
                });
            }
        }
    }

    let first = words_of(&blocks[0]);
    let last = words_of(&blocks[blocks.len() - 1]);
    let most = if blocks.len() == 1 {
        all.len() / 2
    } else {
        first.len().min(last.len())
    };
    let mut n = RANGE_WORDS.min(most);
    if n < most && count(&first[..n].join(" ")) > 1 {
        // Adding words can't add occurrences: the first unique prefix, without searching every length.
        let (mut low, mut high) = (n + 1, most);
        while low < high {
            let middle = (low + high) / 2;
            if count(&first[..middle].join(" ")) > 1 {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        n = low;
    }
    let start = first[..n.min(first.len())].join(" ");
    let end = last_words(&last, n).join(" ");
    if count(&start) <= 1 || before_words.is_empty() {
        return Some(TextFragment {
            start,
            end: Some(end),
            ..Default::default()
        });
    }
    Some(TextFragment {
        prefix: Some(last_words(&before_words, RANGE_WORDS).join(" ")),
        start,
        end: Some(end),
        suffix: None,
    })
}

fn encode_term(s: &str) -> String {
    encode_uri_component(s).replace('-', "%2D")
}

/// `text=prefix-,start,end,-suffix` (textDirective).
pub fn text_directive(f: &TextFragment) -> String {
    let parts = [
        f.prefix.as_ref().map(|p| format!("{}-", encode_term(p))),
        Some(encode_term(&f.start)),
        f.end.as_ref().map(|e| encode_term(e)),
        f.suffix.as_ref().map(|s| format!("-{}", encode_term(s))),
    ];
    let parts: Vec<String> = parts
        .into_iter()
        .flatten()
        .filter(|p| !p.is_empty())
        .collect();
    format!("text={}", parts.join(","))
}

/// The address with the fragment in place of any it had, keeping its own anchor (withTextFragment).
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

    fn context(selected: &str, before: &str, page_text: &str) -> SelectionContext {
        SelectionContext {
            selected: selected.into(),
            before: before.into(),
            after: String::new(),
            page_text: page_text.into(),
        }
    }

    #[test]
    fn a_short_quote_uses_an_exact_encoded_fragment_and_preserves_the_page_anchor() {
        let fragment =
            choose_text_fragment(&context("a meaningful quote", "", "a meaningful quote"))
                .expect("a fragment");
        assert_eq!(
            fragment,
            TextFragment {
                start: "a meaningful quote".into(),
                ..Default::default()
            }
        );
        assert_eq!(
            with_text_fragment("https://example.com/#section:~:text=old", &fragment),
            "https://example.com/#section:~:text=a%20meaningful%20quote"
        );
    }

    #[test]
    fn long_repetitive_selections_retain_their_range_and_context() {
        let words = vec!["a"; 2000].join(" ");
        let thousand = vec!["a"; 1000].join(" ");
        assert_eq!(
            choose_text_fragment(&context(&words, "intro ", &format!("intro {words}"))),
            Some(TextFragment {
                prefix: Some("intro".into()),
                start: thousand.clone(),
                end: Some(thousand),
                suffix: None,
            })
        );
    }

    #[test]
    fn range_disambiguation_still_chooses_the_first_unique_prefix() {
        let selected = "one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen";
        let words: Vec<&str> = selected.split(' ').collect();
        for unique_at in 4..=8 {
            let repeated = words[..unique_at - 1].join(" ");
            let fragment = choose_text_fragment(&context(
                selected,
                "",
                &format!("{selected}\n{repeated} different"),
            ));
            assert_eq!(
                fragment,
                Some(TextFragment {
                    start: words[..unique_at].join(" "),
                    end: Some(words[words.len() - unique_at..].join(" ")),
                    ..Default::default()
                })
            );
        }
    }

    #[test]
    fn multi_paragraph_quotes_choose_start_and_end_from_their_respective_blocks() {
        let selected = "the first paragraph has enough words\nthe final paragraph ends here";
        assert_eq!(
            choose_text_fragment(&context(selected, "", selected)),
            Some(TextFragment {
                start: "the first paragraph".into(),
                end: Some("paragraph ends here".into()),
                ..Default::default()
            })
        );
    }

    #[test]
    fn a_repeated_short_quote_takes_words_round_it_and_a_partial_word_grows_whole() {
        let c = SelectionContext {
            selected: "ell".into(),
            before: "say h".into(),
            after: "o there".into(),
            page_text: "say hello there and hello again".into(),
        };
        let fragment = choose_text_fragment(&c).expect("a fragment");
        assert_eq!(
            fragment,
            TextFragment {
                prefix: Some("say".into()),
                start: "hello".into(),
                end: None,
                suffix: Some("there".into()),
            }
        );
        assert_eq!(text_directive(&fragment), "text=say-,hello,-there");
        assert!(choose_text_fragment(&context("  \n ", "", "x")).is_none());
        assert_eq!(
            text_directive(&TextFragment {
                start: "re-use".into(),
                ..Default::default()
            }),
            "text=re%2Duse"
        );
    }
}
