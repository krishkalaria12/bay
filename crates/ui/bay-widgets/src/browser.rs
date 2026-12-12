//! Shared browser controls and layout metrics.

use bay_theme::Theme;
use gpui::{AnyElement, Context, SharedString, Window, div, prelude::*, px};

use crate::Icon;

/// The window's metrics.
pub mod layout {
    pub const TOOLBAR_HEIGHT: f32 = 41.;
    pub const SIDEBAR_WIDTH: f32 = 228.;
    pub const SIDEBAR_HEADER: f32 = 46.;
    pub const SIDEBAR_INSET: f32 = 6.;
    pub const CARD_TOP: f32 = 6.;
    pub const CARD_INSET: f32 = 7.;
    pub const CARD_RADIUS: f32 = 10.;
    /// The top tab strip's height, and the card's inset under it (window/constants.ts).
    pub const TOP_STRIP_HEIGHT: f32 = 42.;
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
