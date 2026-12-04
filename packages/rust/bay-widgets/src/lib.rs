//! The desktop app's building blocks in GPUI (docs/gpui-desktop-plan.html, Phase 1 "Primitives"): symbols, a text
//! field with IME, and the theme's colours (bay-theme) as GPUI's.

#[cfg(target_os = "macos")]
mod backdrop;
#[cfg(target_os = "macos")]
mod glass;
#[cfg(target_os = "macos")]
mod icon;
mod list_layout;
mod menu;
#[cfg(target_os = "macos")]
pub mod text_input;
#[cfg(target_os = "macos")]
mod tooltip;
#[cfg(target_os = "macos")]
mod virtual_list;

#[cfg(target_os = "macos")]
pub use backdrop::{WindowBackdrop, grain_hash, grain_tile};
#[cfg(target_os = "macos")]
pub use glass::{GlassPanel, glass_tint};
#[cfg(target_os = "macos")]
pub use icon::{Icon, SymbolPixels, draw_symbol};
pub use list_layout::{Align, ListItem, ListLayout, OVERSCAN};
pub use menu::{
    MenuItem, MenuState, describe_menu, describe_menu_bar, set_menu_bar, set_menu_choice,
    show_menu, update_menu_bar,
};
#[cfg(target_os = "macos")]
pub use tooltip::{Tooltip, tooltip};
#[cfg(target_os = "macos")]
pub use virtual_list::{VirtualList, virtual_list};

/// A theme colour ("#RRGGBBAA", "rgba(…)") as GPUI's; transparent for text that isn't a colour.
#[cfg(target_os = "macos")]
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
