//! What the address pill at the foot of the phone's screen shows for a page.

use super::address::{site_name, words_searched_for};

/// What the pill leads with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum BarAddressIcon {
    /// Nothing is open yet: a magnifier, beside the words "Search or enter address".
    Start,
    /// A private tab: glasses, on the start page too.
    Private,
    /// Plain http: an open lock in the danger colour.
    NotSecure,
    /// A search engine's results: a magnifier.
    Results,
    /// Any other page: its site's icon.
    Site,
}

/// The address pill of one tab. The words around `text` for a screen reader are the app's.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BarAddress {
    pub icon: BarAddressIcon,
    /// The words that were searched, or the site; empty on the start page.
    pub text: String,
    /// Keeps the pill's private fill, whatever the icon.
    pub privately: bool,
    pub not_secure: bool,
    /// `text` is what was searched, so a tap edits a search.
    pub searched: bool,
}

/// Whether others on the network could read the page: plain http, but not from this very phone.
fn not_secure(url: &url::Url) -> bool {
    url.scheme() == "http"
        && !url.domain().is_some_and(|host| {
            let host = host.trim_end_matches('.');
            host == "localhost" || host.ends_with(".localhost")
        })
}

/// The address pill of a tab on `url` ("" on the start page). `custom_url` is the custom engine's address, when
/// that's the one chosen. A lock on a private tab's insecure page wins over the glasses.
#[uniffi::export]
pub fn bar_address(url: String, custom_url: Option<String>, privately: bool) -> BarAddress {
    let not_secure = url::Url::parse(&url).is_ok_and(|url| not_secure(&url));
    let words = words_searched_for(&url, custom_url);
    let icon = if not_secure {
        BarAddressIcon::NotSecure
    } else if privately {
        BarAddressIcon::Private
    } else if url.is_empty() {
        BarAddressIcon::Start
    } else if words.is_some() {
        BarAddressIcon::Results
    } else {
        BarAddressIcon::Site
    };
    BarAddress {
        icon,
        privately,
        not_secure,
        searched: words.is_some(),
        text: words.unwrap_or_else(|| site_name(&url)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RESULTS: &str = "https://duckduckgo.com/?q=red+pandas&ia=web";

    fn show(url: &str, privately: bool) -> (BarAddressIcon, String) {
        let bar = bar_address(url.into(), None, privately);
        assert_eq!(bar.privately, privately);
        (bar.icon, bar.text)
    }

    #[test]
    fn every_state_has_its_icon_and_text() {
        use BarAddressIcon::*;
        for (url, privately, icon, text) in [
            ("", false, Start, ""),
            ("", true, Private, ""),
            ("https://www.example.com/a?b=c", false, Site, "example.com"),
            (
                "https://www.example.com/a?b=c",
                true,
                Private,
                "example.com",
            ),
            (RESULTS, false, Results, "red pandas"),
            (RESULTS, true, Private, "red pandas"),
            ("http://example.com/", false, NotSecure, "example.com"),
            ("http://example.com/", true, NotSecure, "example.com"),
        ] {
            assert_eq!(show(url, privately), (icon, text.into()), "{url}");
        }
    }

    #[test]
    fn only_plain_http_from_elsewhere_is_not_secure() {
        for url in [
            "http://example.com",
            "HTTP://EXAMPLE.COM/",
            "http://192.168.1.1/",
            "http://localhost.example.com/",
            "http://notlocalhost/",
        ] {
            assert!(bar_address(url.into(), None, false).not_secure, "{url}");
        }
        for url in [
            "https://example.com",
            "http://localhost:3000/a",
            "http://app.localhost/",
            "http://localhost./",
            "about:blank",
            "data:text/html,http://example.com",
            "",
        ] {
            assert!(!bar_address(url.into(), None, false).not_secure, "{url}");
        }
    }

    #[test]
    fn a_search_is_told_from_a_site() {
        assert!(bar_address(RESULTS.into(), None, false).searched);
        assert!(!bar_address("https://duckduckgo.com/about".into(), None, false).searched);
        assert!(!bar_address("https://duckduckgo.com/?q=+".into(), None, false).searched);
        let custom = "http://search.example/find?term=%s";
        let page = "http://search.example/find?term=tea";
        assert!(!bar_address(page.into(), None, false).searched);
        let own = bar_address(page.into(), Some(custom.into()), false);
        assert_eq!((own.text.as_str(), own.searched), ("tea", true));
        assert_eq!(own.icon, BarAddressIcon::NotSecure);
        // Searching for the engine's own name is still a search.
        let named = bar_address(
            "https://duckduckgo.com/?q=duckduckgo.com".into(),
            None,
            false,
        );
        assert!(named.searched);
    }
}
