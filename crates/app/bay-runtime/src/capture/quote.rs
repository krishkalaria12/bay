//! Quote cards: selected text rendered on a gradient card with a text-fragment link.

use super::fragment::{SelectionContext, choose_text_fragment, with_text_fragment};

pub const QUOTE_MAX_CHARS: usize = 4000;

pub const SELECTION_CONTEXT: &str = r#"(() => {
  const sel = getSelection();
  if (!sel || sel.isCollapsed || !sel.rangeCount) return post("result", "null");
  const range = sel.getRangeAt(0);
  const block = (node) => {
    let el = node.nodeType === 1 ? node : node.parentElement;
    while (el && el !== document.body && !/^(block|list-item|table|table-cell|flex|grid)$/.test(getComputedStyle(el).display)) el = el.parentElement;
    return el || document.body;
  };
  const text = (from, to) => {
    const r = document.createRange();
    try { r.setStart(...from); r.setEnd(...to); } catch (e) { return ""; }
    return r.toString();
  };
  const startBlock = block(range.startContainer), endBlock = block(range.endContainer);
  post("result", JSON.stringify({
    selected: sel.toString(),
    before: text([startBlock, 0], [range.startContainer, range.startOffset]),
    after: text([range.endContainer, range.endOffset], [endBlock, endBlock.childNodes.length]),
    pageText: (document.body.innerText || "").slice(0, 3000000),
  }));
})()"#;

#[derive(Clone, Debug, PartialEq)]
pub struct QuoteCard {
    pub text: String,
    pub title: String,
    pub url: String,
    pub colors: Vec<String>,
    pub dark: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuoteProblem {
    NoSelection,
    TooLong,
}

impl QuoteProblem {
    pub fn message(self) -> &'static str {
        match self {
            Self::NoSelection => "Select text on the page and try again.",
            Self::TooLong => "Select up to 4,000 characters to fit on a card.",
        }
    }
}

fn hex_color(c: &str) -> bool {
    c.strip_prefix('#')
        .is_some_and(|h| matches!(h.len(), 6 | 8) && h.chars().all(|c| c.is_ascii_hexdigit()))
}

pub fn quote_card(
    context: &SelectionContext,
    page_url: &str,
    title: &str,
    colors: &[String],
    dark: bool,
) -> Result<QuoteCard, QuoteProblem> {
    let text = context.selected.trim();
    if text.chars().count() > QUOTE_MAX_CHARS {
        return Err(QuoteProblem::TooLong);
    }
    let fragment = choose_text_fragment(context).ok_or(QuoteProblem::NoSelection)?;
    let card = QuoteCard {
        text: text.to_owned(),
        title: if title.is_empty() { page_url } else { title }.to_owned(),
        url: with_text_fragment(&bay_core::input::clean::clean_url(page_url), &fragment),
        colors: colors
            .iter()
            .filter(|c| hex_color(c))
            .take(8)
            .cloned()
            .collect(),
        dark,
    };
    renderable(&card)
        .then_some(card)
        .ok_or(QuoteProblem::NoSelection)
}

pub fn renderable(card: &QuoteCard) -> bool {
    let n = card.text.trim().chars().count();
    (1..=QUOTE_MAX_CHARS).contains(&n)
        && url::Url::parse(&card.url).is_ok_and(|u| {
            matches!(u.scheme(), "http" | "https") && u.host_str().is_some_and(|h| !h.is_empty())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_card_validation_and_creation() {
        let mk = |t: &str, u: &str| QuoteCard {
            text: t.into(),
            title: "T".into(),
            url: u.into(),
            colors: vec!["#31587a".into()],
            dark: false,
        };
        let ok = "https://example.test/page#:~:text=Selected";
        assert!(
            renderable(&mk("Selected", ok))
                && !renderable(&mk("  ", ok))
                && !renderable(&mk(&"x".repeat(4001), ok))
        );
        for url in ["file:///tmp/secret", "javascript:alert(1)", "https://"] {
            assert!(!renderable(&mk("Selected", url)));
        }

        let c = SelectionContext {
            selected: " Selected passage ".into(),
            before: "A ".into(),
            after: " here".into(),
            page_text: "A Selected passage here".into(),
        };
        let made = quote_card(
            &c,
            "https://example.test/page?utm_source=x",
            "",
            &["#31587a".into(), "bad".into()],
            true,
        )
        .unwrap();
        assert_eq!(
            (
                made.text.as_str(),
                made.url.as_str(),
                made.title.as_str(),
                made.colors.as_slice()
            ),
            (
                "Selected passage",
                "https://example.test/page#:~:text=Selected%20passage",
                "https://example.test/page?utm_source=x",
                &["#31587a".to_string()][..]
            )
        );
        assert_eq!(
            quote_card(
                &SelectionContext {
                    selected: "x".repeat(4001),
                    ..c.clone()
                },
                "https://example.test",
                "T",
                &[],
                false
            ),
            Err(QuoteProblem::TooLong)
        );
        assert_eq!(
            quote_card(
                &SelectionContext {
                    selected: " ".into(),
                    ..c
                },
                "https://example.test",
                "T",
                &[],
                false
            ),
            Err(QuoteProblem::NoSelection)
        );
    }
}
