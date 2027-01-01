//! The website-colored toolbar's ink (toolbar/colors.ts toolbarPalette).

use bay_theme::design::Ground;
use bay_theme::{Rgba, Theme};

/// Applies the site's band and the ink that reads on it, retaining the window's other colors.
pub fn toolbar_theme(theme: &Theme, website: Option<&str>) -> Theme {
    let Some(website) = website.and_then(|s| s.get(..7)).filter(|s| {
        s.strip_prefix('#')
            .is_some_and(|s| s.bytes().all(|b| b.is_ascii_hexdigit()))
    }) else {
        return theme.clone();
    };
    let mut theme = theme.clone();
    theme.dark = !bay_theme::is_light_color(website);
    website.clone_into(&mut theme.card);
    theme.refresh_cache();
    let r = theme.roles(Ground::Color(website));
    theme.text_primary = hex(r.text);
    theme.text_secondary = hex(r.text_second);
    theme.icon = hex(r.icon);
    theme
}

fn hex(c: Rgba) -> String {
    let [r, g, b, a] = [c.r, c.g, c.b, c.a].map(|part| (part * 255.).round() as u8);
    format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
}
