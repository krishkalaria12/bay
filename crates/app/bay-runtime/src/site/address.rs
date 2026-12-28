//! The address as its field shows it (toolbar/Toolbar.tsx AddressField): the site, and after it the rest of the
//! address under the pointer or with Show Full URL, else a file's title; Bay's own pages go by their names. And how
//! many of the field's buttons leave the address room to read.

use bay_core::input::app_urls::app_url_origin;
use bay_core::input::idn::display_host;
use bay_core::input::url::{parse_url, url_for_display};
use bay_core::js::decode_uri_component;
use bay_state::model::{INTERNAL_PAGES, internal_page_of, internal_query};

/// The address's parts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Address {
    pub host: String,
    /// What follows the site while the pointer is elsewhere.
    pub trail: String,
    /// What follows it under the pointer: the rest of the address.
    pub path: String,
}

/// One of Bay's own pages, by the name and symbol people know it by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnPage {
    pub name: &'static str,
    pub symbol: &'static str,
}

/// The page of Bay's own that `url` opens, if it's one. The Library opened at its downloads is Downloads.
pub fn own_page(url: &str) -> Option<OwnPage> {
    let id = match internal_page_of(url)? {
        "library" if internal_query(url) == "downloads" => "downloads",
        id => id,
    };
    let (_, name) = INTERNAL_PAGES.iter().find(|(page, _)| *page == id)?;
    let symbol = match id {
        "history" => "clock",
        "bookmarks" => "bookmark",
        "downloads" => "arrow.down.circle",
        "easel" => "scribble.variable",
        "library" => "books.vertical",
        _ => "paintpalette",
    };
    Some(OwnPage { name, symbol })
}

/// The least room the address keeps from its field's buttons.
pub const READABLE: f32 = 80.;

/// How many of the field's `count` buttons, each `button` wide, fit in a field `width` across beside an address that
/// stays readable. `taken` is the room for what's never dropped.
pub fn buttons_that_fit(width: f32, taken: f32, button: f32, count: usize) -> usize {
    let room = (width - taken - READABLE).max(0.);
    ((room / button) as usize).min(count)
}

/// A Chromium page keeps its scheme ("bay://version").
fn site_name(url: &str) -> String {
    if let Some(origin) = app_url_origin(url) {
        return origin;
    }
    let Some(parsed) = parse_url(url) else {
        return url.to_owned();
    };
    let host = display_host(&parsed.host);
    host.strip_prefix("www.").unwrap_or(&host).to_owned()
}

pub fn address(url: &str, title: &str, show_full: bool) -> Address {
    if let Some(page) = own_page(url) {
        let path = if show_full {
            format!(" {url}")
        } else {
            String::new()
        };
        return Address {
            host: page.name.into(),
            trail: path.clone(),
            path,
        };
    }
    if let Some(file) = url.strip_prefix("file://") {
        let path = format!(
            " {}",
            decode_uri_component(file).unwrap_or_else(|| file.to_owned())
        );
        let trail = if show_full {
            path.strip_suffix('/').unwrap_or(&path).to_owned()
        } else {
            titled(title)
        };
        return Address {
            host: "File".into(),
            trail,
            path,
        };
    }
    let full = url_for_display(url);
    let host = site_name(url);
    let path = full.strip_prefix(&host).unwrap_or(&full).to_owned();
    let web = matches!(
        parse_url(url).map(|u| u.scheme).as_deref(),
        Some("http" | "https")
    );
    let trail = if show_full {
        path.strip_suffix('/').unwrap_or(&path).to_owned()
    } else if web {
        String::new()
    } else {
        titled(title)
    };
    Address { host, trail, path }
}

fn titled(title: &str) -> String {
    if title.is_empty() {
        String::new()
    } else {
        format!(" / {title}")
    }
}

/// How far the address's end fades (FadeLabel's fadeWidth in the sidebar field).
pub const FADE_WIDTH: f32 = 14.;

/// FadeLabel's fade over its last `fade` points (24 by default, as rows' titles have it).
pub fn fade_opacity_over(x: f32, width: f32, room: f32, fade: f32) -> f32 {
    if width <= room || room <= 0. {
        return 1.;
    }
    let start = room - fade.min(room);
    if x <= start {
        1.
    } else {
        ((room - x) / (room - start)).clamp(0., 1.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(url: &str, title: &str, full: bool) -> (String, String, String) {
        let a = address(url, title, full);
        (a.host, a.trail, a.path)
    }

    fn owned(host: &str, trail: &str, path: &str) -> (String, String, String) {
        (host.into(), trail.into(), path.into())
    }

    #[test]
    fn a_web_page_is_its_site_until_the_pointer_or_the_setting_asks() {
        assert_eq!(
            parts(
                "https://example.com/?next=https://other.test/path",
                "",
                false
            ),
            owned("example.com", "", "/?next=https://other.test/path")
        );
        let url = "https://www.example.com/a/b?c=1";
        assert_eq!(
            parts(url, "Title", false),
            owned("example.com", "", "/a/b?c=1")
        );
        assert_eq!(
            parts(url, "Title", true),
            owned("example.com", "/a/b?c=1", "/a/b?c=1")
        );
        assert_eq!(
            parts("https://example.com/", "", true),
            owned("example.com", "", "/")
        );
        assert_eq!(
            parts("http://127.0.0.1:8137/", "", false),
            owned("127.0.0.1", "", ":8137/")
        );
    }

    #[test]
    fn bays_own_pages_go_by_their_names() {
        assert_eq!(
            parts("bay://history?q=cats", "History", false),
            owned("History", "", "")
        );
        assert_eq!(
            parts("bay://bookmarks", "Bookmarks", true),
            owned("Bookmarks", " bay://bookmarks", " bay://bookmarks")
        );
        let name = |url: &str| own_page(url).map(|page| page.name);
        assert_eq!(name("bay://library"), Some("Library"));
        assert_eq!(name("bay://library?q=easels"), Some("Library"));
        assert_eq!(name("bay://library?q=downloads"), Some("Downloads"));
        assert_eq!(name("bay://version"), None);
        assert_eq!(name("https://history.example"), None);
    }

    #[test]
    fn buttons_go_before_the_address_gets_too_short_to_read() {
        assert_eq!(buttons_that_fit(400., 40., 24., 3), 3);
        assert_eq!(buttons_that_fit(168., 40., 24., 3), 2);
        assert_eq!(buttons_that_fit(167., 40., 24., 3), 1);
        assert_eq!(buttons_that_fit(100., 40., 24., 3), 0);
    }

    #[test]
    fn files_and_chromiums_pages_show_their_title() {
        assert_eq!(
            parts("file:///tmp/a%20b.html", "Notes", false),
            owned("File", " / Notes", " /tmp/a b.html")
        );
        assert_eq!(
            parts("file:///tmp/a%20b.html", "Notes", true),
            owned("File", " /tmp/a b.html", " /tmp/a b.html")
        );
        assert_eq!(
            parts("bay://version/", "About Version", false).1,
            " / About Version"
        );
    }
}
