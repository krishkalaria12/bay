//! Quote cards (site/selection.ts shareSelectionQuote, QuoteCard.swift): the selected text on a card in its space's
//! colours with the page's title and host, rendered locally at 2× and copied together with a link to the passage.

use super::fragment::{SelectionContext, choose_text_fragment, with_text_fragment};

/// The most characters a card holds.
pub const QUOTE_MAX_CHARS: usize = 4000;

/// Reads the selection and the text round it in the page (SELECTION_CONTEXT): `null` without one.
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

/// A card to render (QuoteCard).
#[derive(Clone, Debug, PartialEq)]
pub struct QuoteCard {
    pub text: String,
    pub title: String,
    /// The page with a text fragment to the passage.
    pub url: String,
    /// The backdrop's colours, as "#RRGGBB" or "#RRGGBBAA".
    pub colors: Vec<String>,
    pub dark: bool,
}

/// Why a selection can't go on a card, as its toast says.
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

/// A backdrop colour the card can draw: "#RRGGBB" or "#RRGGBBAA".
fn hex_color(c: &str) -> bool {
    c.strip_prefix('#')
        .is_some_and(|h| matches!(h.len(), 6 | 8) && h.chars().all(|c| c.is_ascii_hexdigit()))
}

/// The card for a page's selection (shareSelectionQuote): its trimmed text and a link that finds it; `page_url` is the
/// tab's address, cleaned of trackers before the fragment goes on.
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
    let url = with_text_fragment(&bay_core::input::clean::clean_url(page_url), &fragment);
    let card = QuoteCard {
        text: text.to_owned(),
        title: if title.is_empty() { page_url } else { title }.to_owned(),
        url,
        colors: colors
            .iter()
            .filter(|c| hex_color(c))
            .take(8)
            .cloned()
            .collect(),
        dark,
    };
    if renderable(&card) {
        Ok(card)
    } else {
        Err(QuoteProblem::NoSelection)
    }
}

/// What the renderer takes (renderQuoteCard's checks): some text, no more than the most, from a web page with a host.
pub fn renderable(card: &QuoteCard) -> bool {
    let n = card.text.trim().chars().count();
    n > 0
        && n <= QUOTE_MAX_CHARS
        && url::Url::parse(&card.url).is_ok_and(|u| {
            matches!(u.scheme(), "http" | "https") && u.host_str().is_some_and(|h| !h.is_empty())
        })
}

/// The passage's size in points, by its length.
pub fn quote_font_size(text: &str) -> f64 {
    match text.trim().chars().count() {
        0..=220 => 34.,
        221..=700 => 28.,
        _ => 24.,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(text: &str, url: &str) -> QuoteCard {
        QuoteCard {
            text: text.into(),
            title: "Source title".into(),
            url: url.into(),
            colors: vec!["#31587a".into()],
            dark: false,
        }
    }

    #[test]
    fn quote_cards_reject_empty_oversized_and_non_web_sources() {
        let ok = "https://example.test/page#:~:text=Selected";
        assert!(renderable(&card("Selected passage", ok)));
        assert!(!renderable(&card("  ", ok)));
        assert!(!renderable(&card(&"x".repeat(4001), ok)));
        for url in ["file:///tmp/secret", "javascript:alert(1)", "https://"] {
            assert!(!renderable(&card("Selected passage", url)), "{url}");
        }
    }

    #[test]
    fn a_selection_becomes_a_card_with_a_link_to_the_passage() {
        let c = SelectionContext {
            selected: " Selected passage ".into(),
            before: "A ".into(),
            after: " here".into(),
            page_text: "A Selected passage here".into(),
        };
        let colors = vec!["#31587a".to_owned(), "invalid CSS".to_owned()];
        let made = quote_card(
            &c,
            "https://example.test/page?utm_source=x",
            "",
            &colors,
            true,
        )
        .expect("a card");
        assert_eq!(made.text, "Selected passage");
        assert_eq!(
            made.url,
            "https://example.test/page#:~:text=Selected%20passage"
        );
        assert_eq!(
            made.title, "https://example.test/page?utm_source=x",
            "untitled pages use their address"
        );
        assert_eq!(made.colors, ["#31587a"]);
        let long = SelectionContext {
            selected: "x".repeat(4001),
            ..c.clone()
        };
        assert_eq!(
            quote_card(&long, "https://example.test", "T", &[], false),
            Err(QuoteProblem::TooLong)
        );
        let none = SelectionContext {
            selected: " ".into(),
            ..c
        };
        assert_eq!(
            quote_card(&none, "https://example.test", "T", &[], false),
            Err(QuoteProblem::NoSelection)
        );
    }

    #[test]
    fn the_passage_gets_smaller_as_it_grows() {
        assert_eq!(quote_font_size("short"), 34.);
        assert_eq!(quote_font_size(&"x".repeat(500)), 28.);
        assert_eq!(quote_font_size(&"x".repeat(900)), 24.);
    }
}
