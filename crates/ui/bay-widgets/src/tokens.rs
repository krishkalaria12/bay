//! Tab groups' colors, and the platform's fonts and shortcuts.

/// A group's color by name, with its menu name.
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
pub const fn hint(mac: &'static str, desktop: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        mac
    } else {
        desktop
    }
}

/// Picks the macOS (`cmd-…`) or Windows/Linux (`ctrl-…`) GPUI keybinding string.
pub const fn key_spec(mac: &'static str, desktop: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        mac
    } else {
        desktop
    }
}
