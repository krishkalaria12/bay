//! The selection popover (components/site/SelectionPopover.tsx, selection.ts): where its bar sits over the page's
//! selection, what Search asks for and where it opens it.

use serde::Deserialize;
use serde_json::Value;

use crate::capture::fragment::{SelectionContext, choose_text_fragment, with_text_fragment};
use crate::open::{OpenMode, open_mode_for};

/// The bar's height, its gap from the selection and how long a selection waits before it shows (constants.ts).
pub const POPOVER_HEIGHT: f64 = 32.;
pub const POPOVER_GAP: f64 = 6.;
pub const SHOW_DELAY_MS: f64 = 150.;

/// A rectangle in the page's CSS pixels.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// The page's text selection as its script reports it (the "selection" page message).
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct PageSelection {
    pub text: String,
    pub rect: Rect,
}

/// A link held with ⇧ as its script reports it (the "linkPreview" page message).
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct LinkHeld {
    pub url: String,
    pub rect: Rect,
}

/// A page message's data as `T`, or None (a cleared selection, or a shape that doesn't fit).
pub fn parse<T: for<'de> Deserialize<'de>>(data: &Value) -> Option<T> {
    serde_json::from_value(data.clone()).ok()
}

/// Where the bar goes in an area of `area` points, `width` wide: above the selection where it fits, else below;
/// None when the selection is out of sight. (x, y, above)
pub fn bar_origin(rect: Rect, zoom: f64, width: f64, area: (f64, f64)) -> Option<(f64, f64, bool)> {
    let top = rect.y * zoom;
    let bottom = (rect.y + rect.height) * zoom;
    if bottom < 0. || top > area.1 {
        return None;
    }
    let above = top - POPOVER_GAP - POPOVER_HEIGHT >= 4.;
    let y = if above {
        top - POPOVER_GAP - POPOVER_HEIGHT
    } else {
        (bottom + POPOVER_GAP).min(area.1 - POPOVER_HEIGHT - 4.)
    };
    let center = (rect.x + rect.width / 2.) * zoom;
    let x = (center - width / 2.).min(area.0 - width - 8.).max(8.);
    Some((x, y, above))
}

/// The words searched: the selection's, on one line.
pub fn search_query(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Search's tooltip: the engine and the first forty characters.
pub fn search_tooltip(engine: &str, text: &str) -> String {
    let quoted = if text.chars().count() > 40 {
        let head: String = text.chars().take(40).collect();
        format!("{}…", head.trim_end())
    } else {
        text.to_owned()
    };
    let one_line = quoted.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("Search {engine} for “{one_line}”")
}

/// Where the search opens, by the keys held (searchSelection): a new tab in front unless ⌘ puts it behind, and the
/// rest as openModeFor has them. Its disposition, as a page's openWindow names them.
pub fn search_disposition(command: bool, shift: bool, option: bool, middle: bool) -> &'static str {
    match open_mode_for(command, shift, option, middle) {
        OpenMode::Current | OpenMode::Incognito | OpenMode::Foreground => "foreground",
        OpenMode::Background => "background",
        OpenMode::Split => "split",
        OpenMode::Window => "window",
    }
}

/// A link straight to the selection (selectionLink): the page's clean address with a text fragment that finds it.
pub fn selection_link(url: &str, context: &SelectionContext) -> Option<String> {
    let fragment = choose_text_fragment(context)?;
    Some(with_text_fragment(
        &bay_core::input::clean::clean_url(url),
        &fragment,
    ))
}

/// Share Quote is offered on web pages only.
pub fn quote_available(url: &str) -> bool {
    url.starts_with("http:") || url.starts_with("https:")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const AREA: (f64, f64) = (1000., 700.);

    fn rect(x: f64, y: f64) -> Rect {
        Rect {
            x,
            y,
            width: 200.,
            height: 20.,
        }
    }

    #[test]
    fn the_bar_sits_above_where_it_fits_else_below() {
        assert_eq!(
            bar_origin(rect(100., 200.), 1., 150., AREA),
            Some((125., 162., true))
        );
        assert_eq!(
            bar_origin(rect(100., 20.), 1., 150., AREA),
            Some((125., 46., false))
        );
        assert_eq!(
            bar_origin(rect(100., 200.), 2., 150., AREA),
            Some((325., 362., true))
        );
        // Kept inside the page, and away when the selection scrolled out of it.
        assert_eq!(bar_origin(rect(-300., 200.), 1., 150., AREA).unwrap().0, 8.);
        assert_eq!(
            bar_origin(rect(950., 200.), 1., 150., AREA).unwrap().0,
            842.
        );
        assert_eq!(bar_origin(rect(100., 800.), 1., 150., AREA), None);
        assert_eq!(bar_origin(rect(100., -40.), 1., 150., AREA), None);
        let tall = Rect {
            height: 700.,
            ..rect(100., 10.)
        };
        assert_eq!(bar_origin(tall, 1., 150., AREA).unwrap().1, 664.);
    }

    #[test]
    fn search_takes_the_words_on_one_line() {
        assert_eq!(search_query("  two\n words\t here "), "two words here");
        assert_eq!(
            search_tooltip("Google", "short\ntext"),
            "Search Google for “short text”"
        );
        let long = "a".repeat(39) + " bbbb";
        assert_eq!(
            search_tooltip("Bing", &long),
            format!("Search Bing for “{}…”", "a".repeat(39))
        );
    }

    #[test]
    fn search_opens_where_the_keys_say() {
        assert_eq!(search_disposition(false, false, false, false), "foreground");
        assert_eq!(search_disposition(true, false, false, false), "background");
        assert_eq!(search_disposition(true, true, false, false), "foreground");
        assert_eq!(search_disposition(false, true, false, false), "window");
        assert_eq!(search_disposition(false, false, true, false), "split");
        assert_eq!(search_disposition(false, false, false, true), "background");
    }

    #[test]
    fn page_messages_parse_or_clear() {
        let s: Option<PageSelection> =
            parse(&json!({"text": "hello", "rect": {"x": 1, "y": 2, "width": 3, "height": 4}}));
        assert_eq!(s.unwrap().rect.height, 4.);
        assert_eq!(parse::<PageSelection>(&Value::Null), None);
        assert_eq!(parse::<LinkHeld>(&json!({"url": 3})), None);
        assert!(quote_available("https://a.b/"));
        let context = SelectionContext {
            selected: "quick brown".into(),
            before: "The ".into(),
            after: " fox".into(),
            page_text: "The quick brown fox".into(),
        };
        assert_eq!(
            selection_link("https://a.b/p?utm_source=x#top", &context).as_deref(),
            Some("https://a.b/p#top:~:text=quick%20brown")
        );
        assert_eq!(
            selection_link("https://a.b/", &SelectionContext::default()),
            None
        );
        assert!(!quote_available("file:///a"));
    }
}
