//! The desktop app's building blocks in GPUI: symbols, a text field with IME, frame pacing, and the theme's colours
//! (bay-theme) as GPUI's.

pub mod a11y;
pub mod clock;
pub mod fonts;
pub mod frames;
pub mod layout_audit;

pub mod motion;
pub mod motion_probe;
pub mod power_up;

mod backdrop;
mod browser;
mod color_field;
mod fade;
mod icon;
mod lifted;
pub mod list_keys;
mod list_layout;
pub mod loading_pill;
mod menu;
pub mod palette;
mod panel_scroll;
pub mod text_input;
pub mod tokens;
mod tooltip;
pub mod ui;
mod virtual_list;

pub use backdrop::{WindowBackdrop, grain, grain_hash};
pub use browser::{NoPreview, layout, space_glyph};
pub use color_field::ColorField;
pub use fade::{fade_text, fade_text_over};
pub use icon::{Icon, SymbolPixels, draw_symbol, prewarm_symbols};
pub use lifted::{Lifted, lifted};
pub use list_layout::{ListItem, ListLayout, OVERSCAN};
#[cfg(not(target_os = "macos"))]
pub use menu::install_menu_backend;
pub use menu::{
    MenuBackend, MenuItem, MenuState, describe_menu, describe_menu_bar, menu_backend_installed,
    set_menu_bar, set_menu_choice, take_menu_choice, update_menu_bar,
};
#[cfg(target_os = "macos")]
pub use menu::{PopupParent, replace_child_submenu, replace_submenu};
pub use panel_scroll::{ListRows, PanelPositions, PanelScroll};
pub use tooltip::{Tooltip, theme_tooltips, tooltip};
pub use virtual_list::{
    VirtualList, virtual_list, virtual_list_laid_out, virtual_list_shared, visible_range,
    visible_rows,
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

/// Gives `done` what's on the clipboard: at once where the system answers at once, else (Linux) when it does.
pub fn read_clipboard(
    cx: &mut gpui::App,
    done: impl FnOnce(Option<gpui::ClipboardItem>, &mut gpui::App) + 'static,
) {
    if let Some(item) = cx.read_from_clipboard() {
        return done(Some(item), cx);
    }
    let read = cx.read_from_clipboard_async();
    cx.spawn(async move |cx| {
        let item = read.await.ok().flatten();
        cx.update(|cx| done(item, cx));
    })
    .detach();
}

/// Pastes the clipboard into a view, as [`read_clipboard`] reads it; nothing happens when it's empty.
pub fn paste_into<V: 'static>(
    view: &mut V,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<V>,
    paste: impl FnOnce(&mut V, gpui::ClipboardItem, &mut gpui::Window, &mut gpui::Context<V>) + 'static,
) {
    if let Some(item) = cx.read_from_clipboard() {
        return paste(view, item, window, cx);
    }
    let read = cx.read_from_clipboard_async();
    cx.spawn_in(window, async move |view, cx| {
        if let Some(item) = read.await.ok().flatten() {
            let _ = view.update_in(cx, |view, window, cx| paste(view, item, window, cx));
        }
    })
    .detach();
}

/// A theme colour ("#RRGGBBAA", "rgba(…)") as GPUI's; transparent for text that isn't a colour.
#[inline]
pub fn color(text: &str) -> gpui::Rgba {
    bay_theme::parse_color(text).map_or_else(gpui::Rgba::default, ui::ink)
}

mod rounded_page;
pub use rounded_page::rounded_page;
