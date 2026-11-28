//! The desktop app's building blocks in GPUI (docs/gpui-desktop-plan.html, Phase 1 "Primitives"): symbols, a text
//! field with IME, and the theme's colours (bay-theme) as GPUI's.

mod icon;
pub mod text_input;

pub use icon::{Icon, SymbolPixels, draw_symbol};

/// A theme colour ("#RRGGBBAA", "rgba(…)") as GPUI's; transparent for text that isn't a colour.
pub fn color(text: &str) -> gpui::Rgba {
    bay_theme::parse_color(text).map_or(
        gpui::Rgba {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        },
        |c| gpui::Rgba {
            r: c.r,
            g: c.g,
            b: c.b,
            a: c.a,
        },
    )
}
