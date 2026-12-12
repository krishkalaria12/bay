//! The desktop app's building blocks in GPUI: symbols, a text field with IME, frame pacing, and the theme's colours
//! (bay-theme) as GPUI's.

pub mod a11y;
pub mod clock;
pub mod controls;
pub mod frames;

mod backdrop;
mod color_field;
mod glass;
mod icon;
mod lifted;
mod list_layout;
mod menu;
pub mod text_input;
pub mod tokens;
mod tooltip;
mod virtual_list;

pub use backdrop::{WindowBackdrop, grain, grain_hash, grain_tile};
pub use color_field::ColorField;
pub use glass::{GlassPanel, glass_tint};
pub use icon::{Icon, SymbolPixels, draw_symbol};
pub use lifted::{Lifted, lifted};
pub use list_layout::{Align, ListItem, ListLayout, OVERSCAN};
#[cfg(target_os = "macos")]
pub use menu::PopupParent;
#[cfg(not(target_os = "macos"))]
pub use menu::install_menu_backend;
pub use menu::{
    MenuBackend, MenuItem, MenuState, describe_menu, describe_menu_bar, menu_backend_installed,
    set_menu_bar, set_menu_choice, take_menu_choice, update_menu_bar,
};
pub use tooltip::{Tooltip, tooltip};
pub use virtual_list::{
    VirtualList, virtual_list, virtual_list_laid_out, virtual_list_shared, visible_range,
};

/// Attribution for the bundled desktop icons, including Lucide's ISC and inherited Feather MIT notices.
pub const LUCIDE_LICENSE: &str = include_str!("../assets/LICENSE.lucide");

/// Copies text, or notes it in `BAY_DEV_CLIPBOARD`'s file while a check runs (never the real clipboard then).
pub fn copy_text(text: &str, cx: &mut gpui::App) {
    if let Some(log) = std::env::var_os("BAY_DEV_CLIPBOARD") {
        use std::io::Write;
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log)
            .and_then(|mut f| writeln!(f, "text\t{text}"));
        return;
    }
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_owned()));
}

/// A theme colour ("#RRGGBBAA", "rgba(…)") as GPUI's; transparent for text that isn't a colour.
#[inline]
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
