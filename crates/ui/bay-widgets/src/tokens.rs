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

/// Builds a `KeyBinding`, expanding `"primary-"` (`"cmd-"`/`"ctrl-"`) and `"word-"` (`"alt-"`/`"ctrl-"`).
pub fn key_binding(
    spec: &'static str,
    action: impl gpui::Action,
    context: Option<&str>,
    macos: bool,
) -> gpui::KeyBinding {
    let resolved: &'static str = if spec.contains("primary-") || spec.contains("word-") {
        static CACHE: std::sync::OnceLock<
            std::sync::Mutex<std::collections::HashMap<(&'static str, bool), &'static str>>,
        > = std::sync::OnceLock::new();
        let mut cache = CACHE.get_or_init(Default::default).lock().unwrap();
        cache.entry((spec, macos)).or_insert_with(|| {
            let expanded = spec
                .replace("primary-", if macos { "cmd-" } else { "ctrl-" })
                .replace("word-", if macos { "alt-" } else { "ctrl-" });
            Box::leak(expanded.into_boxed_str())
        })
    } else {
        spec
    };
    gpui::KeyBinding::new(resolved, action, context)
}

#[doc(hidden)]
#[inline]
pub fn new_key_bindings() -> Vec<gpui::KeyBinding> {
    Vec::new()
}

/// Builds `Vec<gpui::KeyBinding>` from concise specs, expanding `"primary-"` to `"cmd-"` on macOS
/// and `"ctrl-"` on Windows/Linux.
///
/// Forms:
/// - `bay_key_bindings!([ ... ])` — current platform, global (`None`) context
/// - `bay_key_bindings!(macos, [ ... ])` — explicit `macos: bool`, global (`None`) context
/// - `bay_key_bindings!("Context": [ ... ])` — current platform, literal context
/// - `bay_key_bindings!(macos, "Context": [ ... ])` — explicit `macos: bool`, literal context
/// - `bay_key_bindings!(ctx_expr => [ ... ])` — current platform, `&str` expression context
/// - `bay_key_bindings!(macos, ctx_expr => [ ... ])` — explicit `macos: bool`, `&str` expression context
///
/// Entries inside `[ ... ]`:
/// - `"key" => Action` or `"k1" | "k2" => Action` (expands `"primary-"` per platform)
/// - `mac "key" => Action` (macOS only)
/// - `desktop "key" => Action` (Windows/Linux only)
/// - `context("Other") { ... }` (overrides the context for nested entries)
#[macro_export]
macro_rules! bay_key_bindings {
    ([ $($body:tt)* ]) => {
        $crate::bay_key_bindings!(@build cfg!(target_os = "macos"), ::core::option::Option::<&str>::None, $($body)*)
    };
    ($ctx:literal : [ $($body:tt)* ]) => {
        $crate::bay_key_bindings!(@build cfg!(target_os = "macos"), ::core::option::Option::Some($ctx), $($body)*)
    };
    ($ctx:expr => [ $($body:tt)* ]) => {
        $crate::bay_key_bindings!(@build cfg!(target_os = "macos"), ::core::option::Option::Some($ctx), $($body)*)
    };
    ($macos:expr, [ $($body:tt)* ]) => {
        $crate::bay_key_bindings!(@build $macos, ::core::option::Option::<&str>::None, $($body)*)
    };
    ($macos:expr, $ctx:literal : [ $($body:tt)* ]) => {
        $crate::bay_key_bindings!(@build $macos, ::core::option::Option::Some($ctx), $($body)*)
    };
    ($macos:expr, $ctx:expr => [ $($body:tt)* ]) => {
        $crate::bay_key_bindings!(@build $macos, ::core::option::Option::Some($ctx), $($body)*)
    };

    (@build $macos:expr, $ctx:expr, $($body:tt)*) => {{
        let __macos: bool = $macos;
        let __ctx: ::core::option::Option<&str> = $ctx;
        let mut __keys = $crate::tokens::new_key_bindings();
        $crate::bay_key_bindings!(@push __keys, __macos, __ctx; $($body)*);
        __keys
    }};

    (@push $keys:ident, $macos:ident, $ctx:ident;) => {};

    (@push $keys:ident, $macos:ident, $ctx:ident; context($sub:expr) { $($inner:tt)* } $(, $($rest:tt)*)?) => {{
        let __sub: ::core::option::Option<&str> = ::core::option::Option::Some($sub);
        $crate::bay_key_bindings!(@push $keys, $macos, __sub; $($inner)*);
        $crate::bay_key_bindings!(@push $keys, $macos, $ctx; $($($rest)*)?);
    }};

    (@push $keys:ident, $macos:ident, $ctx:ident; mac $($spec:literal)|+ => $action:expr $(, $($rest:tt)*)?) => {
        if $macos {
            $(
                $keys.push($crate::tokens::key_binding($spec, $action, $ctx, true));
            )+
        }
        $crate::bay_key_bindings!(@push $keys, $macos, $ctx; $($($rest)*)?);
    };

    (@push $keys:ident, $macos:ident, $ctx:ident; desktop $($spec:literal)|+ => $action:expr $(, $($rest:tt)*)?) => {
        if !$macos {
            $(
                $keys.push($crate::tokens::key_binding($spec, $action, $ctx, false));
            )+
        }
        $crate::bay_key_bindings!(@push $keys, $macos, $ctx; $($($rest)*)?);
    };

    (@push $keys:ident, $macos:ident, $ctx:ident; $($spec:literal)|+ => $action:expr $(, $($rest:tt)*)?) => {
        $(
            $keys.push($crate::tokens::key_binding($spec, $action, $ctx, $macos));
        )+
        $crate::bay_key_bindings!(@push $keys, $macos, $ctx; $($($rest)*)?);
    };
}

#[cfg(test)]
mod tests {
    gpui::actions!(key_binding_test, [Copy, Redo, Submit, MacOnly, DesktopOnly]);

    #[test]
    fn bay_key_bindings_expands_primary_and_platform_guards() {
        let mac = crate::bay_key_bindings!(true, "Test": [
            context("Sub") {
                "primary-enter" => Submit,
            },
            "primary-c" => Copy,
            "shift-primary-z" => Redo,
            mac "cmd-k" => MacOnly,
            desktop "ctrl-y" => DesktopOnly,
        ]);
        let win = crate::bay_key_bindings!(false, "Test": [
            context("Sub") {
                "primary-enter" => Submit,
            },
            "primary-c" => Copy,
            "shift-primary-z" => Redo,
            mac "cmd-k" => MacOnly,
            desktop "ctrl-y" => DesktopOnly,
        ]);
        let key = |b: &gpui::KeyBinding| b.keystrokes()[0].unparse(gpui::OperatingSystem::Mac);
        assert_eq!(mac.len(), 4);
        assert_eq!(key(&mac[0]), "cmd-enter");
        assert_eq!(key(&mac[1]), "cmd-c");
        assert_eq!(key(&mac[2]), "cmd-shift-z");
        assert_eq!(key(&mac[3]), "cmd-k");
        assert_eq!(win.len(), 4);
        assert_eq!(key(&win[0]), "ctrl-enter");
        assert_eq!(key(&win[1]), "ctrl-c");
        assert_eq!(key(&win[2]), "ctrl-shift-z");
        assert_eq!(key(&win[3]), "ctrl-y");
    }
}
