//! The sidebar's and strip's own colours (components/sidebar/tokens.ts), beside the theme's.

use gpui::{Rgba, rgba};

pub struct SidebarTokens {
    pub separator: Rgba,
    pub new_tab_label: Rgba,
    pub new_tab_icon: Rgba,
    pub new_tab_hover: Rgba,
    pub new_tab_label_hover: Rgba,
}

pub fn sidebar_tokens(dark: bool) -> SidebarTokens {
    if dark {
        SidebarTokens {
            separator: rgba(0xffffff26),
            new_tab_label: rgba(0xffffff8c),
            new_tab_icon: rgba(0xffffff40),
            new_tab_hover: rgba(0xffffff12),
            new_tab_label_hover: rgba(0xffffffc7),
        }
    } else {
        SidebarTokens {
            separator: rgba(0x00000026),
            new_tab_label: rgba(0x00000080),
            new_tab_icon: rgba(0x00000042),
            new_tab_hover: rgba(0xffffff59),
            new_tab_label_hover: rgba(0x000000b3),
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
