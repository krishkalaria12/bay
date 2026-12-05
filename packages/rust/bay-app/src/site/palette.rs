//! The website-coloured toolbar's ink (toolbar/colors.ts toolbarPalette).

use bay_theme::Theme;

/// Applies the site's band and its contrasting ink, retaining the window's other colours.
pub fn toolbar_theme(theme: &Theme, website: Option<&str>) -> Theme {
    let Some(website) = website.filter(|s| {
        s.starts_with('#')
            && s.get(1..7)
                .is_some_and(|s| s.bytes().all(|b| b.is_ascii_hexdigit()))
    }) else {
        return theme.clone();
    };
    let mut theme = theme.clone();
    theme.card = website[..7].to_owned();
    if bay_theme::is_light_color(website) {
        theme.text_primary = "#000000E6".into();
        theme.text_secondary = "#00000080".into();
        theme.icon = "#000000C6".into();
        theme.icon_disabled = "#00000040".into();
        theme.toolbar_hover = "rgba(0,0,0,0.07)".into();
        theme.toolbar_pressed = "rgba(0,0,0,0.12)".into();
        theme.url_pill = "rgba(0,0,0,0.06)".into();
        theme.divider = "rgba(0,0,0,0.1)".into();
    } else {
        theme.text_primary = "#FFFFFF".into();
        theme.text_secondary = "#FFFFFF99".into();
        theme.icon = "#FFFFFFD9".into();
        theme.icon_disabled = "#FFFFFF4D".into();
        theme.toolbar_hover = "rgba(255,255,255,0.14)".into();
        theme.toolbar_pressed = "rgba(255,255,255,0.22)".into();
        theme.url_pill = "rgba(255,255,255,0.1)".into();
        theme.divider = "rgba(255,255,255,0.12)".into();
    }
    theme.tab_selected_text = theme.text_primary.clone();
    theme
}
