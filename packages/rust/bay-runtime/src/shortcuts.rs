//! Settings › Shortcuts (components/settings/panes/Shortcuts.tsx) and the menu bar's own keys
//! (packages/desktop/ios/Menus.swift shortcutList, applyShortcuts): the actions the menu bar lists with their keys,
//! the person's changes to them (the `shortcuts` setting: id → [key, …modifiers]), what clashes, and how a key reads.

use std::collections::BTreeMap;

use serde_json::Value;

/// The commands whose items are made from the store (bookmarks, spaces, windows): not listed, not remappable.
const DYNAMIC_COMMANDS: [&str; 6] = [
    "openBookmark",
    "restoreClosed",
    "moveTabToSpace",
    "moveTabToWindow",
    "addBookmarkToFolder",
    "switchSpace",
];

/// The modifiers in the order a shortcut reads them, with their glyphs.
const MODIFIERS: [(&str, &str); 5] = [
    ("control", "⌃"),
    ("option", "⌥"),
    ("shift", "⇧"),
    ("command", "⌘"),
    ("function", "🌐"),
];

/// An action the menu bar lists (MenuShortcut): its id (a command, or `command|arg`; `std:<path > title>` for an
/// AppKit item), its title and menus, its own keys, and whether the person can change them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuShortcut {
    pub id: String,
    pub title: String,
    pub path: Vec<String>,
    pub default_key: String,
    pub default_modifiers: Vec<String>,
    pub remappable: bool,
}

/// A key and its modifiers, as a menu item takes them ("w", ["command", "shift"]); no key is no shortcut.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Combo {
    pub key: String,
    pub modifiers: Vec<String>,
}

impl Combo {
    pub fn new(key: &str, modifiers: &[&str]) -> Self {
        Self {
            key: key.to_owned(),
            modifiers: modifiers.iter().map(|m| (*m).to_owned()).collect(),
        }
    }
}

/// The person's shortcuts by action id: [key, …modifiers] (an empty key removes the action's shortcut).
pub type Overrides = BTreeMap<String, Vec<String>>;

/// The `shortcuts` setting as overrides; anything that isn't a list of strings is left out.
pub fn overrides_of(setting: Option<&Value>) -> Overrides {
    setting
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(id, keys)| {
            let keys: Option<Vec<String>> = keys
                .as_array()?
                .iter()
                .map(|k| k.as_str().map(str::to_owned))
                .collect();
            Some((id.clone(), keys?))
        })
        .collect()
}

/// Overrides as the `shortcuts` setting keeps them.
pub fn overrides_value(overrides: &Overrides) -> Value {
    Value::Object(
        overrides
            .iter()
            .map(|(id, keys)| (id.clone(), Value::from(keys.clone())))
            .collect(),
    )
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

fn text<'a>(item: &'a Value, key: &str) -> &'a str {
    item.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn flag(item: &Value, key: &str) -> bool {
    item.get(key).and_then(Value::as_bool) == Some(true)
}

/// The command an item's id runs (`command|arg` → command).
pub fn command_of(id: &str) -> &str {
    id.split('|').next().unwrap_or(id)
}

/// The menu bar's actions, as Menus.swift shortcutList walks it: `bar` is the bar's menus as JSON (MenuItem's
/// serialization). Hidden-only actions follow visible ones; alternates don't duplicate an action. Separators,
/// disabled headers and the store's own lists are left out.
pub fn shortcut_list(bar: &Value) -> Vec<MenuShortcut> {
    fn walk(
        items: &Value,
        path: &[String],
        seen: &mut Vec<String>,
        out: &mut Vec<MenuShortcut>,
        hidden: bool,
    ) {
        for item in items.as_array().into_iter().flatten() {
            if flag(item, "separator") {
                continue;
            }
            let title = text(item, "title");
            if let Some(children) = item.get("children") {
                let mut inner = path.to_vec();
                inner.push(title.to_owned());
                walk(children, &inner, seen, out, hidden);
                continue;
            }
            let command = item.get("id").and_then(Value::as_str);
            let selector = item.get("selector").and_then(Value::as_str);
            let standard = command.is_none() && selector.is_some();
            if flag(item, "hidden") != hidden
                || (flag(item, "alternate") && command.is_none())
                || title.is_empty()
                || title == "Empty"
            {
                continue;
            }
            let key = text(item, "key");
            let modifiers = if key.is_empty() {
                Vec::new()
            } else {
                strings(item.get("modifiers"))
            };
            if let Some(id) = command {
                if id.starts_with("header|") || DYNAMIC_COMMANDS.contains(&command_of(id)) {
                    continue;
                }
                if seen.iter().any(|s| s == id) {
                    continue;
                }
                seen.push(id.to_owned());
                out.push(MenuShortcut {
                    id: id.to_owned(),
                    title: title.to_owned(),
                    path: path.to_vec(),
                    default_key: key.to_owned(),
                    default_modifiers: modifiers,
                    remappable: true,
                });
            } else if standard && !hidden && !key.is_empty() {
                let mut full = path.to_vec();
                full.push(title.to_owned());
                let id = format!("std:{}", full.join(" > "));
                if seen.contains(&id) {
                    continue;
                }
                seen.push(id.clone());
                out.push(MenuShortcut {
                    id,
                    title: title.to_owned(),
                    path: path.to_vec(),
                    default_key: key.to_owned(),
                    default_modifiers: modifiers,
                    remappable: false,
                });
            }
        }
    }
    let mut out = Vec::new();
    let mut seen = Vec::new();
    walk(bar, &[], &mut seen, &mut out, false);
    out
}

/// The keys an action has now: the person's, else its own.
pub fn effective(item: &MenuShortcut, overrides: &Overrides) -> Combo {
    effective_for(item, overrides, cfg!(target_os = "macos"))
}

/// Platform-parameterized [`effective`]: on Windows/Linux, a Mac-saved `"command"` override is
/// normalized through `desktop_shortcuts::native_combo` so display and conflict detection match
/// what the native menu bar actually binds.
pub fn effective_for(item: &MenuShortcut, overrides: &Overrides, macos: bool) -> Combo {
    match overrides.get(&item.id) {
        Some(keys) if macos => Combo {
            key: keys.first().cloned().unwrap_or_default(),
            modifiers: keys.iter().skip(1).cloned().collect(),
        },
        Some(keys) => crate::desktop_shortcuts::native_combo(keys),
        None if macos => Combo {
            key: item.default_key.clone(),
            modifiers: item.default_modifiers.clone(),
        },
        None => {
            if item.default_key.is_empty() {
                Combo::default()
            } else {
                let mut keys = Vec::with_capacity(1 + item.default_modifiers.len());
                keys.push(item.default_key.clone());
                keys.extend(item.default_modifiers.iter().cloned());
                crate::desktop_shortcuts::native_combo(&keys)
            }
        }
    }
}

/// What two shortcuts with the same keys share (comboId): sorted modifiers and the key, lower-cased; "" for none.
pub fn combo_id(combo: &Combo) -> String {
    if combo.key.is_empty() {
        return String::new();
    }
    let mut mods = combo.modifiers.clone();
    mods.sort();
    format!("{}+{}", mods.join("+"), combo.key.to_lowercase())
}

/// A shortcut as the current desktop writes it: macOS glyphs (`⌃⌥⇧⌘`), or `Ctrl+Alt+Shift+` on Windows/Linux.
pub fn format_shortcut(combo: &Combo) -> String {
    format_shortcut_for(combo, cfg!(target_os = "macos"))
}

/// Platform-parameterized [`format_shortcut`].
pub fn format_shortcut_for(combo: &Combo, macos: bool) -> String {
    if combo.key.is_empty() {
        return String::new();
    }
    if macos {
        let mods: String = MODIFIERS
            .iter()
            .filter(|(m, _)| combo.modifiers.iter().any(|c| c == m))
            .map(|(_, glyph)| *glyph)
            .collect();
        let name = match combo.key.as_str() {
            "\t" => "⇥".to_owned(),
            "\r" => "↩".to_owned(),
            "\u{3}" => "⌤".to_owned(),
            "\u{8}" | "\u{7f}" => "⌫".to_owned(),
            "\u{F728}" => "⌦".to_owned(),
            "\u{1b}" => "⎋".to_owned(),
            " " => "Space".to_owned(),
            "\u{F700}" => "↑".to_owned(),
            "\u{F701}" => "↓".to_owned(),
            "\u{F702}" => "←".to_owned(),
            "\u{F703}" => "→".to_owned(),
            "\u{F729}" => "↖".to_owned(),
            "\u{F72B}" => "↘".to_owned(),
            "\u{F72C}" => "⇞".to_owned(),
            "\u{F72D}" => "⇟".to_owned(),
            key => match key.chars().next().map(|c| c as u32) {
                Some(code @ 0xF704..=0xF717) if key.chars().count() == 1 => {
                    format!("F{}", code - 0xF703)
                }
                _ => key.to_uppercase(),
            },
        };
        return mods + &name;
    }
    let has = |name: &str| combo.modifiers.iter().any(|m| m == name);
    let mut parts: Vec<&str> = Vec::new();
    let has_control = has("control");
    let has_command = has("command");
    if has_control || has_command {
        parts.push("Ctrl");
    }
    if has("option") {
        parts.push("Alt");
    }
    if has("shift") {
        parts.push("Shift");
    }
    if has_control && has_command {
        parts.push(if cfg!(target_os = "windows") {
            "Win"
        } else {
            "Super"
        });
    }
    if has("function") {
        parts.push("Fn");
    }
    let key_name = match combo.key.as_str() {
        "\t" => "Tab".to_owned(),
        "\r" | "\u{3}" => "Enter".to_owned(),
        "\u{8}" | "\u{7f}" => "Backspace".to_owned(),
        "\u{F728}" => "Del".to_owned(),
        "\u{1b}" => "Esc".to_owned(),
        " " => "Space".to_owned(),
        "\u{F700}" => "Up".to_owned(),
        "\u{F701}" => "Down".to_owned(),
        "\u{F702}" => "Left".to_owned(),
        "\u{F703}" => "Right".to_owned(),
        "\u{F729}" => "Home".to_owned(),
        "\u{F72B}" => "End".to_owned(),
        "\u{F72C}" => "PageUp".to_owned(),
        "\u{F72D}" => "PageDown".to_owned(),
        key => match key.chars().next().map(|c| c as u32) {
            Some(code @ 0xF704..=0xF717) if key.chars().count() == 1 => {
                format!("F{}", code - 0xF703)
            }
            _ => key.to_uppercase(),
        },
    };
    if parts.is_empty() {
        key_name
    } else {
        format!("{}+{key_name}", parts.join("+"))
    }
}

/// The other actions with the same keys as `item`.
pub fn conflicts_of<'a>(
    items: &'a [MenuShortcut],
    overrides: &Overrides,
    item: &MenuShortcut,
) -> Vec<&'a MenuShortcut> {
    let id = combo_id(&effective(item, overrides));
    if id.is_empty() {
        return Vec::new();
    }
    items
        .iter()
        .filter(|other| other.id != item.id && combo_id(&effective(other, overrides)) == id)
        .collect()
}

/// The pane's filter pop-up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Customized,
    Conflicts,
}

impl Filter {
    pub const CHOICES: [(&'static str, &'static str); 3] = [
        ("all", "All Shortcuts"),
        ("customized", "Customized Shortcuts"),
        ("conflicts", "Conflicting Shortcuts"),
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Customized => "customized",
            Self::Conflicts => "conflicts",
        }
    }

    pub fn of(id: &str) -> Self {
        match id {
            "customized" => Self::Customized,
            "conflicts" => Self::Conflicts,
            _ => Self::All,
        }
    }
}

/// The actions the search and filter leave, in the bar's order.
pub fn shown<'a>(
    items: &'a [MenuShortcut],
    overrides: &Overrides,
    query: &str,
    filter: Filter,
) -> Vec<&'a MenuShortcut> {
    items
        .iter()
        .filter(|item| {
            let keys = format_shortcut(&effective(item, overrides));
            let path = item.path.join(" ");
            if !crate::history_page::matches_query(query, &[&item.title, &path, &keys]) {
                return false;
            }
            match filter {
                Filter::All => true,
                Filter::Customized => overrides.contains_key(&item.id),
                Filter::Conflicts => !conflicts_of(items, overrides, item).is_empty(),
            }
        })
        .collect()
}

/// The menus the shown actions are in, each once, in order.
pub fn menus(shown: &[&MenuShortcut]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in shown {
        let menu = item.path.first().cloned().unwrap_or_default();
        if !out.contains(&menu) {
            out.push(menu);
        }
    }
    out
}

/// What a row says under its title: the actions it clashes with, else the submenus it's in.
pub fn row_description(
    items: &[MenuShortcut],
    overrides: &Overrides,
    item: &MenuShortcut,
) -> (Option<String>, bool) {
    let others = conflicts_of(items, overrides, item);
    if !others.is_empty() {
        let lead = if others.len() == 1 {
            "This shortcut conflicts with another shortcut:"
        } else {
            "This shortcut conflicts with other shortcuts:"
        };
        let names: Vec<&str> = others.iter().map(|o| o.title.as_str()).collect();
        return (Some(format!("{lead} {}", names.join(", "))), true);
    }
    (
        (item.path.len() > 1).then(|| item.path[1..].join(" › ")),
        false,
    )
}

/// The overrides with `id`'s set to `combo`, or back to its own (None).
pub fn with_shortcut(overrides: &Overrides, id: &str, combo: Option<&Combo>) -> Overrides {
    let mut next = overrides.clone();
    match combo {
        Some(combo) => {
            let mut keys = vec![combo.key.clone()];
            keys.extend(combo.modifiers.iter().cloned());
            next.insert(id.to_owned(), keys);
        }
        None => {
            next.remove(id);
        }
    }
    next
}

/// A recorded shortcut as the override to keep: None when it's the action's own keys.
pub fn recorded(item: &MenuShortcut, combo: Combo) -> Option<Combo> {
    let own = Combo {
        key: item.default_key.clone(),
        modifiers: item.default_modifiers.clone(),
    };
    (combo.key != item.default_key || combo_id(&combo) != combo_id(&own)).then_some(combo)
}

/// Remove Shortcut: no keys for an action that has its own, else back to its own (none).
pub fn cleared(item: &MenuShortcut) -> Option<Combo> {
    (!item.default_key.is_empty()).then(Combo::default)
}

/// The keys the bar gives an item (applyShortcuts): the person's for its action, none for a hidden alternate of a
/// changed one, its own otherwise.
pub fn bar_keys(id: &str, hidden: bool, own: &Combo, overrides: &Overrides) -> Combo {
    match overrides.get(id) {
        Some(keys) => Combo {
            key: if hidden {
                String::new()
            } else {
                keys.first().cloned().unwrap_or_default()
            },
            modifiers: keys.iter().skip(1).cloned().collect(),
        },
        None => own.clone(),
    }
}

/// A key pressed while recording (ShortcutRecorder): GPUI's key name and modifiers as a menu item's key, or None for
/// Escape alone, which stops recording. The function modifier is kept only for keys that aren't already F-keys or
/// arrows.
pub fn recorded_combo(
    key: &str,
    control: bool,
    option: bool,
    shift: bool,
    command: bool,
    function: bool,
) -> Option<Combo> {
    if key == "escape" && !control && !option && !shift && !command {
        return None;
    }
    let menu_key = menu_key(key)?;
    let mut modifiers = Vec::new();
    for (on, name) in [
        (control, "control"),
        (option, "option"),
        (shift, "shift"),
        (command, "command"),
    ] {
        if on {
            modifiers.push(name.to_owned());
        }
    }
    if function && menu_key.chars().next().is_some_and(|c| (c as u32) < 0xF700) {
        modifiers.push("function".to_owned());
    }
    Some(Combo {
        key: menu_key,
        modifiers,
    })
}

/// GPUI's name for a key as a menu item writes it ("left" → U+F702, "f5" → U+F708); None for a bare modifier.
pub fn menu_key(key: &str) -> Option<String> {
    let named = match key {
        "enter" => "\r",
        "tab" => "\t",
        "backspace" => "\u{8}",
        "delete" => "\u{F728}",
        "escape" => "\u{1b}",
        "space" => " ",
        "up" => "\u{F700}",
        "down" => "\u{F701}",
        "left" => "\u{F702}",
        "right" => "\u{F703}",
        "home" => "\u{F729}",
        "end" => "\u{F72B}",
        "pageup" => "\u{F72C}",
        "pagedown" => "\u{F72D}",
        "shift" | "control" | "alt" | "platform" | "function" | "capslock" => return None,
        _ => "",
    };
    if !named.is_empty() {
        return Some(named.to_owned());
    }
    if let Some(n) = key.strip_prefix('f').and_then(|n| n.parse::<u32>().ok())
        && (1..=20).contains(&n)
    {
        return char::from_u32(0xF703 + n).map(String::from);
    }
    (key.chars().count() == 1).then(|| key.to_lowercase())
}

/// The Mac's virtual key code for a menu key on a US keyboard (kVK_*), which a global shortcut registers by.
pub fn mac_key_code(key: &str) -> Option<u16> {
    const CODES: [(&str, u16); 50] = [
        ("a", 0),
        ("s", 1),
        ("d", 2),
        ("f", 3),
        ("h", 4),
        ("g", 5),
        ("z", 6),
        ("x", 7),
        ("c", 8),
        ("v", 9),
        ("b", 11),
        ("q", 12),
        ("w", 13),
        ("e", 14),
        ("r", 15),
        ("y", 16),
        ("t", 17),
        ("1", 18),
        ("2", 19),
        ("3", 20),
        ("4", 21),
        ("6", 22),
        ("5", 23),
        ("=", 24),
        ("9", 25),
        ("7", 26),
        ("-", 27),
        ("8", 28),
        ("0", 29),
        ("]", 30),
        ("o", 31),
        ("u", 32),
        ("[", 33),
        ("i", 34),
        ("p", 35),
        ("\r", 36),
        ("l", 37),
        ("j", 38),
        ("'", 39),
        ("k", 40),
        (";", 41),
        ("\\", 42),
        (",", 43),
        ("/", 44),
        ("n", 45),
        ("m", 46),
        (".", 47),
        ("\t", 48),
        (" ", 49),
        ("`", 50),
    ];
    const NAMED: [(&str, u16); 9] = [
        ("\u{8}", 51),
        ("\u{1b}", 53),
        ("\u{F728}", 117),
        ("\u{F702}", 123),
        ("\u{F703}", 124),
        ("\u{F701}", 125),
        ("\u{F700}", 126),
        ("\u{F72C}", 116),
        ("\u{F72D}", 121),
    ];
    const F_KEYS: [u16; 12] = [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111];
    let lower = key.to_lowercase();
    if let Some((_, code)) = CODES.iter().chain(&NAMED).find(|(k, _)| *k == lower) {
        return Some(*code);
    }
    let c = key.chars().next()? as u32;
    (0xF704..0xF704 + 12)
        .contains(&c)
        .then(|| F_KEYS[(c - 0xF704) as usize])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn bar() -> Value {
        json!([
            {"title": "Bay", "enabled": true, "children": [
                {"title": "About Bay", "selector": "orderFrontStandardAboutPanel:", "enabled": true},
                {"separator": true, "enabled": true},
                {"id": "openSettings", "title": "Settings…", "key": ",", "modifiers": ["command"], "enabled": true},
                {"title": "Hide Bay", "selector": "hide:", "key": "h", "modifiers": ["command"], "enabled": true},
            ]},
            {"title": "File", "enabled": true, "children": [
                {"id": "newTab", "title": "New Tab", "key": "t", "modifiers": ["command"], "enabled": true},
                {"id": "reopenClosedWindow", "title": "Reopen Closed Window", "enabled": true},
                {"id": "newTab", "title": "New Tab", "key": "t", "modifiers": ["control"], "hidden": true, "enabled": true},
                {"id": "capturePortrait", "title": "Capture in Portrait", "modifiers": ["option"], "alternate": true, "enabled": true},
                {"title": "Minimize All", "selector": "miniaturizeAll:", "key": "m", "modifiers": ["command", "option"], "alternate": true, "enabled": true},
            ]},
            {"title": "Tabs", "enabled": true, "children": [
                {"title": "Move to Space", "enabled": true, "children": [
                    {"id": "moveTabToSpace|s1", "title": "Home", "enabled": true},
                    {"id": "moveTabToSpace|new", "title": "New Space…", "enabled": true},
                ]},
                {"title": "Find", "enabled": true, "children": [
                    {"id": "findInPage", "title": "Find…", "key": "f", "modifiers": ["command"], "enabled": true},
                ]},
            ]},
            {"title": "History", "enabled": true, "children": [
                {"id": "header|Recently Closed", "title": "Recently Closed", "enabled": false},
                {"id": "header|Empty", "title": "Empty", "enabled": false},
            ]},
        ])
    }

    #[test]
    fn lists_the_bar_actions_once_without_hidden_or_dynamic_items() {
        let list = shortcut_list(&bar());
        let ids: Vec<&str> = list.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "openSettings",
                "std:Bay > Hide Bay",
                "newTab",
                "reopenClosedWindow",
                "capturePortrait",
                "findInPage"
            ]
        );
        assert!(!list[1].remappable && list[0].remappable);
        assert_eq!(list[5].path, ["Tabs", "Find"]);
        // An item with no key has no modifiers.
        assert!(list[4].default_modifiers.is_empty());
    }

    #[test]
    fn formats_shortcuts_as_the_mac_writes_them() {
        assert_eq!(
            format_shortcut_for(&Combo::new("t", &["shift", "command"]), true),
            "⇧⌘T"
        );
        assert_eq!(
            format_shortcut_for(&Combo::new("\u{F702}", &["command", "option"]), true),
            "⌥⌘←"
        );
        assert_eq!(
            format_shortcut_for(&Combo::new("\u{F708}", &["control"]), true),
            "⌃F5"
        );
        assert_eq!(
            format_shortcut_for(&Combo::new("\u{8}", &["command", "shift"]), true),
            "⇧⌘⌫"
        );
        assert_eq!(format_shortcut_for(&Combo::new(" ", &[]), true), "Space");
        assert_eq!(format_shortcut_for(&Combo::default(), true), "");
    }

    #[test]
    fn finds_conflicts_through_overrides() {
        let list = shortcut_list(&bar());
        let none = Overrides::new();
        let settings = &list[0];
        assert!(conflicts_of(&list, &none, settings).is_empty());
        let moved = with_shortcut(&none, "openSettings", Some(&Combo::new("t", &["command"])));
        let clash = conflicts_of(&list, &moved, settings);
        assert_eq!(clash.len(), 1);
        assert_eq!(clash[0].id, "newTab");
        let (text, warn) = row_description(&list, &moved, settings);
        assert!(warn);
        assert_eq!(
            text.as_deref(),
            Some("This shortcut conflicts with another shortcut: New Tab")
        );
        assert_eq!(
            row_description(&list, &none, &list[5]),
            (Some("Find".to_owned()), false)
        );
    }

    #[test]
    fn filters_by_query_customized_and_conflicts() {
        let list = shortcut_list(&bar());
        let none = Overrides::new();
        assert_eq!(shown(&list, &none, "tab", Filter::All).len(), 2);
        let find_query = if cfg!(target_os = "macos") {
            "⌘F"
        } else {
            "Ctrl+F"
        };
        assert_eq!(shown(&list, &none, find_query, Filter::All).len(), 1);
        assert_eq!(shown(&list, &none, "file", Filter::All).len(), 3);
        let moved = with_shortcut(&none, "openSettings", Some(&Combo::new("t", &["command"])));
        assert_eq!(shown(&list, &moved, "", Filter::Customized).len(), 1);
        let conflicting: Vec<&str> = shown(&list, &moved, "", Filter::Conflicts)
            .iter()
            .map(|i| i.id.as_str())
            .collect();
        assert_eq!(conflicting, ["openSettings", "newTab"]);
        let all = shown(&list, &none, "", Filter::All);
        assert_eq!(menus(&all), ["Bay", "File", "Tabs"]);
    }

    #[test]
    fn records_and_clears_against_the_action_keys() {
        let list = shortcut_list(&bar());
        let new_tab = &list[2];
        assert_eq!(recorded(new_tab, Combo::new("t", &["command"])), None);
        assert_eq!(
            recorded(new_tab, Combo::new("t", &["command", "shift"])),
            Some(Combo::new("t", &["command", "shift"]))
        );
        assert_eq!(cleared(new_tab), Some(Combo::default()));
        assert_eq!(cleared(&list[3]), None);
        let removed = with_shortcut(&Overrides::new(), "newTab", cleared(new_tab).as_ref());
        assert_eq!(effective(new_tab, &removed), Combo::default());
        assert_eq!(removed["newTab"], vec![String::new()]);
    }

    #[test]
    fn bar_keys_follow_overrides_and_drop_hidden_alternates() {
        let own = Combo::new("t", &["command"]);
        let moved = with_shortcut(
            &Overrides::new(),
            "newTab",
            Some(&Combo::new("y", &["control"])),
        );
        assert_eq!(
            bar_keys("newTab", false, &own, &moved),
            Combo::new("y", &["control"])
        );
        assert_eq!(bar_keys("newTab", true, &own, &moved).key, "");
        assert_eq!(bar_keys("other", false, &own, &moved), own);
    }

    #[test]
    fn records_gpui_keys_as_menu_keys() {
        assert_eq!(
            recorded_combo("escape", false, false, false, false, false),
            None
        );
        assert_eq!(
            recorded_combo("escape", false, false, false, true, false),
            Some(Combo::new("\u{1b}", &["command"]))
        );
        assert_eq!(
            recorded_combo("K", true, true, true, true, false),
            Some(Combo::new("k", &["control", "option", "shift", "command"]))
        );
        assert_eq!(
            recorded_combo("left", false, false, false, true, true),
            Some(Combo::new("\u{F702}", &["command"]))
        );
        assert_eq!(
            recorded_combo("f", false, false, false, false, true),
            Some(Combo::new("f", &["function"]))
        );
        assert_eq!(menu_key("f5").as_deref(), Some("\u{F708}"));
        assert_eq!(menu_key("shift"), None);
    }

    #[test]
    fn key_codes_on_a_us_keyboard() {
        assert_eq!(mac_key_code("n"), Some(45));
        assert_eq!(mac_key_code("N"), Some(45));
        assert_eq!(mac_key_code(" "), Some(49));
        assert_eq!(mac_key_code("\u{F702}"), Some(123));
        assert_eq!(mac_key_code("\u{F704}"), Some(122));
        assert_eq!(mac_key_code("é"), None);
    }

    #[test]
    fn overrides_round_trip_through_the_setting() {
        let setting = json!({"newTab": ["y", "control"], "bad": [1], "gone": "x"});
        let overrides = overrides_of(Some(&setting));
        assert_eq!(overrides.len(), 1);
        assert_eq!(
            overrides_value(&overrides),
            json!({"newTab": ["y", "control"]})
        );
    }
}

#[cfg(test)]
mod hidden_action_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn hidden_actions_stay_out_of_the_settings_list() {
        let list = shortcut_list(&json!([{"title": "Tabs", "children": [
            {"id": "newTab", "title": "New Tab", "key": "t", "modifiers": ["command"]},
            {"id": "newTab", "title": "New Tab Alternate", "hidden": true, "key": "t", "modifiers": ["control"]},
            {"id": "selectTab|1", "title": "Tab 1", "hidden": true, "key": "1", "modifiers": ["command"]},
            {"id": "siteControls", "title": "Site Controls", "hidden": true},
        ]} ]));
        assert_eq!(
            list.iter().map(|item| item.id.as_str()).collect::<Vec<_>>(),
            ["newTab"]
        );
        assert!(list.iter().all(|item| item.remappable));
        let overrides = with_shortcut(
            &Overrides::new(),
            "siteControls",
            Some(&Combo::new("s", &["option", "command"])),
        );
        assert_eq!(
            overrides.get("siteControls"),
            Some(&vec![
                "s".to_owned(),
                "option".to_owned(),
                "command".to_owned()
            ])
        );
    }

    #[test]
    fn desktop_shortcut_formatting_and_macos_override_normalization() {
        assert_eq!(
            format_shortcut_for(&Combo::new("t", &["control"]), false),
            "Ctrl+T"
        );
        assert_eq!(
            format_shortcut_for(&Combo::new("c", &["control", "shift"]), false),
            "Ctrl+Shift+C"
        );
        assert_eq!(
            format_shortcut_for(&Combo::new("\u{F702}", &["option"]), false),
            "Alt+Left"
        );
        assert_eq!(
            format_shortcut_for(&Combo::new("\u{F70E}", &[]), false),
            "F11"
        );
        assert_eq!(
            format_shortcut_for(&Combo::new("\u{8}", &["control", "shift"]), false),
            "Ctrl+Shift+Backspace"
        );
        let item = MenuShortcut {
            id: "newTab".into(),
            title: "New Tab".into(),
            path: vec!["File".into()],
            default_key: "t".into(),
            default_modifiers: vec!["control".into()],
            remappable: true,
        };
        let overrides = with_shortcut(
            &Overrides::new(),
            "newTab",
            Some(&Combo::new("k", &["command"])),
        );
        assert_eq!(
            effective_for(&item, &overrides, false),
            Combo::new("k", &["control"])
        );
    }
}
