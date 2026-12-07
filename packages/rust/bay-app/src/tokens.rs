//! The sidebar's and strip's own colours (components/sidebar/tokens.ts), beside the theme's.

use gpui::{Rgba, rgba};

pub struct SidebarTokens {
    pub separator: Rgba,
    pub new_tab_label: Rgba,
    pub new_tab_icon: Rgba,
    pub new_tab_hover: Rgba,
    pub new_tab_label_hover: Rgba,
    pub new_tab_icon_hover: Rgba,
    pub new_tab_pressed: Rgba,
    pub multi_selected: Rgba,
    pub multi_selected_stroke: Rgba,
    pub group_title: Rgba,
    pub drag_border: Rgba,
    pub badge: Rgba,
    pub badge_glyph: Rgba,
}

pub fn sidebar_tokens(dark: bool) -> SidebarTokens {
    if dark {
        SidebarTokens {
            separator: rgba(0xffffff26),
            new_tab_label: rgba(0xffffff8c),
            new_tab_icon: rgba(0xffffff40),
            new_tab_hover: rgba(0xffffff12),
            new_tab_label_hover: rgba(0xffffffc7),
            new_tab_icon_hover: rgba(0xffffff8c),
            new_tab_pressed: rgba(0xffffff1c),
            multi_selected: rgba(0xffffff1a),
            multi_selected_stroke: rgba(0xffffff24),
            group_title: rgba(0xffffffff),
            drag_border: rgba(0xffffff54),
            badge: rgba(0xffffffe6),
            badge_glyph: rgba(0x1b1618ff),
        }
    } else {
        SidebarTokens {
            separator: rgba(0x00000026),
            new_tab_label: rgba(0x00000080),
            new_tab_icon: rgba(0x00000042),
            new_tab_hover: rgba(0xffffff59),
            new_tab_label_hover: rgba(0x000000b3),
            new_tab_icon_hover: rgba(0x00000073),
            new_tab_pressed: rgba(0xffffff80),
            multi_selected: rgba(0x0000001a),
            multi_selected_stroke: rgba(0x00000014),
            group_title: rgba(0x000000d9),
            drag_border: rgba(0x00000047),
            badge: rgba(0x000000bf),
            badge_glyph: rgba(0xffffffff),
        }
    }
}

/// A group's colour by name (tokens.ts GROUP_COLORS), with its menu name.
pub const GROUP_COLORS: [(&str, &str, u32); 9] = [
    ("grey", "Grey", 0x8e8e93),
    ("blue", "Blue", 0x4c8df6),
    ("red", "Red", 0xe5534b),
    ("yellow", "Yellow", 0xe3b341),
    ("green", "Green", 0x3fb06c),
    ("pink", "Pink", 0xdb61a2),
    ("purple", "Purple", 0x9b6cf0),
    ("cyan", "Cyan", 0x35b8c6),
    ("orange", "Orange", 0xee8434),
];

pub fn group_color(name: &str) -> Option<u32> {
    GROUP_COLORS
        .iter()
        .find(|(id, _, _)| *id == name)
        .map(|(_, _, hex)| *hex)
}

/// Platform UI sans-serif family.
#[allow(dead_code)]
pub const fn ui_font() -> &'static str {
    if cfg!(target_os = "macos") {
        ".AppleSystemUIFont"
    } else if cfg!(target_os = "windows") {
        "Segoe UI"
    } else {
        "sans-serif"
    }
}

/// Platform monospace family.
#[allow(dead_code)]
pub const fn mono_font() -> &'static str {
    if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(target_os = "windows") {
        "Consolas"
    } else {
        "monospace"
    }
}

/// Picks the macOS or Windows/Linux shortcut hint string at compile time.
#[allow(dead_code)]
pub const fn hint(mac: &'static str, desktop: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        mac
    } else {
        desktop
    }
}

/// Picks the macOS (`cmd-…`) or Windows/Linux (`ctrl-…`) GPUI keybinding string.
#[allow(dead_code)]
pub const fn key_spec(mac: &'static str, desktop: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        mac
    } else {
        desktop
    }
}
