//! The address as its field shows it (toolbar/Toolbar.tsx AddressField): the site, and after it the rest of the
//! address under the pointer or with Show Full URL, else an app page's title.

use bay_core::input::idn::display_host;
use bay_core::input::url::{parse_url, url_for_display};
use bay_core::js::decode_uri_component;

/// The address's parts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Address {
    pub host: String,
    /// What follows the site while the pointer is elsewhere.
    pub trail: String,
    /// What follows it under the pointer: the rest of the address.
    pub path: String,
}

/// The site's name in `full`, the address as shown: an app page's keeps its scheme ("bay://history").
fn site_name(url: &str, full: &str) -> String {
    if let Some((scheme, rest)) = full.split_once("://") {
        let page = rest.split(['/', '?', '#']).next().unwrap_or(rest);
        return format!("{scheme}://{page}");
    }
    let Some(parsed) = parse_url(url) else {
        return url.to_owned();
    };
    let host = display_host(&parsed.host);
    host.strip_prefix("www.").unwrap_or(&host).to_owned()
}

pub fn address(url: &str, title: &str, show_full: bool) -> Address {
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
    let host = site_name(url, &full);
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

/// A glyph's opacity at `x` (its centre) in a line `width` wide drawn in `room`: whole until the last `FADE_WIDTH`
/// points of the room when the line overflows it, then falling to nothing at the room's end.
pub fn fade_opacity(x: f32, width: f32, room: f32) -> f32 {
    fade_opacity_over(x, width, room, FADE_WIDTH)
}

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

    #[test]
    fn an_overflowing_address_fades_over_its_last_points() {
        assert_eq!(fade_opacity(95., 90., 100.), 1.);
        assert_eq!(fade_opacity(80., 200., 100.), 1.);
        assert!((fade_opacity(93., 200., 100.) - 0.5).abs() < 1e-6);
        assert!((fade_opacity_over(88., 200., 100., 24.) - 0.5).abs() < 1e-6);
        assert_eq!(fade_opacity(120., 200., 100.), 0.);
        assert_eq!(fade_opacity(5., 200., 10.), 0.5);
    }

    fn parts(url: &str, title: &str, full: bool) -> (String, String, String) {
        let a = address(url, title, full);
        (a.host, a.trail, a.path)
    }

    fn owned(host: &str, trail: &str, path: &str) -> (String, String, String) {
        (host.into(), trail.into(), path.into())
    }

    #[test]
    fn a_web_page_is_its_site_until_the_pointer_or_the_setting_asks() {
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
    fn files_and_app_pages_show_their_title() {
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
