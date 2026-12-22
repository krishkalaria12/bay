//! Shared browser controls and layout metrics.

use bay_theme::Theme;
use gpui::{AnyElement, Context, SharedString, Window, div, prelude::*, px};

use crate::Icon;

/// The window's metrics.
pub mod layout {
    pub const TOOLBAR_HEIGHT: f32 = 41.;
    pub const LITTLE_BAY_BAR_HEIGHT: f32 = 38.;
    pub const SIDEBAR_WIDTH: f32 = 228.;
    pub const SIDEBAR_HEADER: f32 = 46.;
    pub const SIDEBAR_INSET: f32 = 6.;
    pub const CARD_TOP: f32 = 6.;
    pub const CARD_INSET: f32 = 7.;
    pub const CARD_RADIUS: f32 = 10.;
    /// The top tab strip's height, and the card's inset under it (window/constants.ts).
    pub const TOP_STRIP_HEIGHT: f32 = 42.;
    /// Compact Windows/Linux caption strip height in sidebar-address-bar mode (Arc/Zen parity).
    pub const CAPTION_BAR_HEIGHT: f32 = 34.;

    /// Reserve the same space we hit-test. A visible tab strip handles its own drags.
    pub fn top_drag_gap(top_tabs: bool, sidebar_open: bool, address_in_sidebar: bool) -> f32 {
        if top_tabs && sidebar_open {
            0.
        } else if cfg!(target_os = "macos") && address_in_sidebar {
            // Without a toolbar the gap is the only grip above the web view.
            12.
        } else {
            CARD_TOP
        }
    }

    #[test]
    fn only_a_visible_tab_strip_replaces_the_top_grip() {
        for open in [false, true] {
            let gap = top_drag_gap(false, open, true);
            assert_eq!(
                gap,
                if cfg!(target_os = "macos") {
                    12.
                } else {
                    CARD_TOP
                }
            );
            assert_eq!(top_drag_gap(false, open, false), CARD_TOP);
        }
        assert_eq!(top_drag_gap(true, false, false), CARD_TOP);
        assert_eq!(top_drag_gap(true, true, false), 0.);
    }
}

/// Empty drag preview for controls that move in place.
pub struct NoPreview;

impl Render for NoPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// A space's icon (spaces/SpaceGlyph.tsx): its symbol in its colour, its emoji, or its name's initial.
pub fn space_glyph(icon: Option<&str>, name: &str, size: f32, theme: &Theme) -> AnyElement {
    let ink = if theme.dark { 0xffffff } else { 0x000000 };
    if let Some(symbol) = icon.and_then(|i| i.strip_prefix("symbol:")) {
        let tint = bay_runtime::symbol_colors::icon_color(icon, theme.dark).unwrap_or(ink);
        return Icon::new(symbol)
            .size(size - 2.)
            .weight(600)
            .color(gpui::rgb(tint))
            .into_any_element();
    }
    let text = match icon {
        Some(emoji) => emoji.to_owned(),
        None => name
            .trim()
            .chars()
            .next()
            .map_or_else(|| "?".to_owned(), |c| c.to_uppercase().collect()),
    };
    div()
        .text_size(px(if icon.is_some() {
            size
        } else {
            (size * 0.8).round()
        }))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(gpui::rgb(ink))
        .child(SharedString::from(text))
        .into_any_element()
}
