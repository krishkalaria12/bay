//! Share Quote (site/selection.ts shareSelectionQuote): the page's selection on a card in its space's colours, copied
//! with a link straight to the passage. The selection popover (page chrome) calls `share_selection_quote`.

use bay_platform::capture as engine;
use bay_runtime::capture::fragment::SelectionContext;
use bay_runtime::capture::quote::{QuoteCard, QuoteProblem, SELECTION_CONTEXT, quote_card};
use bay_runtime::capture::session::CapturedImage;
use bay_theme::LightPalette;
use gpui::App;

use super::CapturePages;
use super::Reply;
use bay_host::Toast;

fn failed(cx: &mut App, window: &str, message: &str) {
    bay_host::host(cx).toast(
        cx,
        window,
        Toast::new("quote.bubble", "Couldn’t share the quote")
            .message(message)
            .key("share-quote"),
    );
}

/// Reads the selection and the text round it from the same page, for its card and its link.
pub fn share_selection_quote(pages: &dyn CapturePages, tab_id: &str, _cx: &mut App) {
    let Some(tab) = pages.browser().tabs.get(tab_id) else {
        return;
    };
    if !(tab.url.starts_with("http:") || tab.url.starts_with("https:")) {
        return;
    }
    let (queue, tab_id, url) = (pages.send_reply(), tab_id.to_owned(), tab.url.clone());
    let Some(document) = super::Document::of(pages, &tab_id) else {
        return;
    };
    let asked = tab_id.clone();
    pages.evaluate(&asked, SELECTION_CONTEXT, move |answer| {
        queue(Reply::Quote {
            tab_id,
            document,
            url,
            answer,
        });
    });
}

/// The card's colours and look: the space's theme (a private window's dark one), its own palette else its tint.
fn card_look(pages: &dyn CapturePages, tab_id: &str, cx: &App) -> (Vec<String>, bool) {
    let b = pages.browser();
    let Some(tab) = b.tabs.get(tab_id) else {
        return (Vec::new(), false);
    };
    let dark = matches!(
        cx.window_appearance(),
        gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
    );
    let key = if b.windows.get(&tab.window_id).is_some_and(|w| w.incognito) {
        "incognito:dark".to_owned()
    } else {
        bay_theme::space_theme_key(b.spaces.get(&tab.space_id), dark, false)
    };
    let theme = bay_theme::theme_for(&key);
    let colors = match theme.light_palette {
        Some(LightPalette::Colors(colors)) => colors,
        _ => theme.window_tint.to_vec(),
    };
    (colors, theme.dark)
}

/// The card rendered: its picture, or None when it couldn't be drawn.
pub fn render(card: &QuoteCard) -> Option<CapturedImage> {
    engine::quote_card(&card.text, &card.title, &card.url, &card.colors, card.dark)
        .as_ref()
        .and_then(CapturedImage::from_json)
}

/// The page answered with its selection (`url`: the address it was asked at); whether its card was copied.
pub(super) fn selection_read(
    pages: &dyn CapturePages,
    tab_id: &str,
    url: &str,
    answer: Option<&str>,
    cx: &mut App,
) -> bool {
    let Some(tab) = pages.browser().tabs.get(tab_id) else {
        return false;
    };
    let window = tab.window_id.clone();
    let context: Option<SelectionContext> = answer
        .filter(|_| tab.url == url)
        .and_then(|a| serde_json::from_str(a).ok());
    let Some(context) = context else {
        failed(cx, &window, QuoteProblem::NoSelection.message());
        return false;
    };
    let title = if tab.title.is_empty() {
        tab.url.clone()
    } else {
        tab.title.clone()
    };
    let (colors, dark) = card_look(pages, tab_id, cx);
    let card = match quote_card(&context, url, &title, &colors, dark) {
        Ok(card) => card,
        Err(problem) => {
            failed(cx, &window, problem.message());
            return false;
        }
    };
    let Some(image) = render(&card).map(CapturedImage::own_file) else {
        failed(
            cx,
            &window,
            "The card couldn’t be drawn. Try a shorter selection.",
        );
        return false;
    };
    let path = image.path.clone();
    let link = card.url.clone();
    bay_platform::answer(
        cx,
        |done| super::copy_to_clipboard(&path, Some(&link), done),
        move |copied, cx| {
            if !copied {
                return failed(
                    cx,
                    &window,
                    "The card couldn’t be copied. Try a shorter selection.",
                );
            }
            let image = Some(image);
            let at = window.clone();
            bay_host::host(cx).toast(
                cx,
                &window,
                Toast::new("quote.bubble.fill", "Copied quote")
                    .message("Paste the card or its link into another app.")
                    .key("share-quote")
                    .action("Share…", move |cx| {
                        let shared = image.as_ref().is_some_and(|image| {
                            bay_library::sharing::sheet::share_file(
                                &image.path,
                                &card.title,
                                Some(&card.url),
                                &at,
                            )
                        });
                        if !shared {
                            failed(
                                cx,
                                &at,
                                "The share menu couldn’t be opened. You can still paste the quote.",
                            );
                        }
                    }),
            );
        },
    );
    true
}
