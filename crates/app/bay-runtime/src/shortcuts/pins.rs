//! Pin bindings belong to this installation. A saved tab ID survives renames, reorders,
//! Space moves and session restore. Never fall back to matching a title or an address.
use bay_state::{Browser, model::Tab};

use super::{Combo, MenuShortcut, Overrides, combo_id, conflicts_of, effective, overrides_of};

pub const SETTING: &str = "pinShortcuts";
pub const PREFIX: &str = "focusPin|";

pub fn eligible(b: &Browser, tab: &Tab) -> bool {
    tab.pinned_page()
        && tab.live_item.is_none()
        && tab.peek_of.is_none()
        && !bay_state::store::is_incognito_space(&tab.space_id)
        && b.spaces.contains_key(&tab.space_id)
        && !b
            .windows
            .get(&tab.window_id)
            .is_some_and(|w| w.incognito || w.is_small())
}

pub fn public_window(b: &Browser, window: &str) -> bool {
    b.windows
        .get(window)
        .is_some_and(|w| !w.incognito && !w.is_small())
}

pub fn visible(b: &Browser) -> bool {
    b.ui.focused_window_id
        .as_deref()
        .is_none_or(|w| public_window(b, w))
}

pub fn saved(b: &Browser) -> Overrides {
    let mut keys = overrides_of(b.settings.value(SETTING));
    keys.retain(|id, _| id.starts_with(PREFIX));
    keys
}

pub fn row(b: &Browser, id: &str) -> Option<MenuShortcut> {
    let tab = b.tabs.get(id).filter(|t| eligible(b, t))?;
    let section = if tab.pinned {
        "Favorites"
    } else {
        "Pinned Tabs"
    };
    Some(MenuShortcut {
        id: format!("{PREFIX}{id}"),
        title: tab.label(),
        path: vec![section.into(), b.spaces[&tab.space_id].name.clone()],
        default_key: String::new(),
        default_modifiers: Vec::new(),
        remappable: true,
    })
}

/// Only real tabs in each Space's persistent list, including unloaded pins.
pub fn rows(b: &Browser) -> Vec<MenuShortcut> {
    b.space_order
        .iter()
        .flat_map(|space| b.list_ids(space))
        .filter_map(|id| row(b, id))
        .collect()
}

/// Editor navigation, ordinary typing, undo and clipboard commands always stay with the editor.
pub fn reserved(combo: &Combo, macos: bool) -> bool {
    let has = |name| combo.modifiers.iter().any(|m| m == name);
    let primary = if macos { "command" } else { "control" };
    if !has(primary) || (!macos && has("command")) || combo.key.chars().count() != 1 {
        return true;
    }
    if has("option") || (macos && has("control")) {
        return false;
    }
    matches!(
        combo.key.to_ascii_lowercase().as_str(),
        "a" | "c"
            | "v"
            | "x"
            | "z"
            | "y"
            | "b"
            | "i"
            | "u"
            | "\r"
            | "\u{8}"
            | "\u{f728}"
            | "\u{f700}"
            | "\u{f701}"
            | "\u{f702}"
            | "\u{f703}"
            | "\u{f729}"
            | "\u{f72b}"
    )
}

/// Validate both directions. A command remap must not silently take a pin's keys either.
pub fn conflict<'a>(
    items: &'a [MenuShortcut],
    overrides: &Overrides,
    item: &MenuShortcut,
) -> Option<&'a MenuShortcut> {
    conflicts_of(items, overrides, item)
        .into_iter()
        .find(|other| item.id.starts_with(PREFIX) || other.id.starts_with(PREFIX))
}

/// Re-resolve on menu rebuild, including after a restore or an unpin. Paused entries
/// never receive a native accelerator, even when the same address has been pinned again.
pub fn bindings(b: &Browser, window: Option<&str>) -> Vec<(String, Combo)> {
    if !window.is_some_and(|w| public_window(b, w)) {
        return Vec::new();
    }
    let saved = saved(b);
    if saved.is_empty() {
        return Vec::new();
    }
    let little = crate::links_pane::little_bay_combo(b.settings.value("littleBayShortcut"));
    saved
        .keys()
        .filter_map(|id| {
            let item = row(b, id.strip_prefix(PREFIX)?)?;
            let combo = effective(&item, &saved);
            if reserved(&combo, cfg!(target_os = "macos"))
                || little
                    .as_ref()
                    .is_some_and(|other| combo_id(other) == combo_id(&combo))
            {
                return None;
            }
            Some((item.id, combo))
        })
        .collect()
}

pub fn focus(b: &mut Browser, window: &str, tab: &str) -> bool {
    if !public_window(b, window) || !b.tabs.get(tab).is_some_and(|t| eligible(b, t)) {
        return false;
    }
    // Activating a shared favorite directly can relocate it to the current Space.
    // Select its owner first, including when each Space has a separate window.
    let space = b.tabs[tab].space_id.clone();
    b.switch_space(window, &space);
    let owner = b.window_showing(window, &space);
    b.activate(tab, Some(&owner));
    b.active_tab_id_ref(&b.tabs[tab].window_id, None) == Some(tab)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcuts::{overrides_value, with_shortcut};
    use bay_state::store::{CreateWindow, NewTab};

    fn browser() -> (Browser, String, String) {
        let mut b = Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
        let window = b.create_window(CreateWindow {
            url: Some("https://example.com".into()),
            ..Default::default()
        });
        let tab = b.active_tab_id(&window, None).unwrap();
        b.pin_rows(std::slice::from_ref(&tab), true);
        (b, window, tab)
    }

    #[test]
    fn pin_shortcut_keeps_identity_after_moves_and_restore_but_never_matches_a_replacement() {
        let (mut b, window, tab) = browser();
        let id = row(&b, &tab).unwrap().id;
        let original = with_shortcut(
            &Overrides::new(),
            &id,
            Some(&Combo::new("j", &["command", "option"])),
        );
        b.settings.set(SETTING, overrides_value(&original));
        let replacement = b
            .new_tab(
                &window,
                NewTab {
                    url: Some(b.tabs[&tab].url.clone()),
                    ..Default::default()
                },
            )
            .unwrap();
        b.pin_rows(std::slice::from_ref(&replacement), true);
        b.move_tab(&tab, 1);
        b.tabs[&tab].custom_title = Some("Renamed".into());
        let work = b.create_space("Work", None, None, None, None);
        b.move_tab_to_space(&tab, &work, Some(&window));
        b.activate(&replacement, Some(&window));
        let session = b.to_session();
        b.hydrate(session, false);
        assert_eq!(bindings(&b, Some(&window))[0].0, id);
        assert!(focus(&mut b, &window, &tab));
        assert_eq!(b.tabs[&tab].space_id, work);
        assert_eq!(row(&b, &tab).unwrap().title, "Renamed");
        b.pin_rows(std::slice::from_ref(&tab), false);
        let fresh = b
            .new_tab(
                &window,
                NewTab {
                    url: Some(b.tabs[&tab].url.clone()),
                    pinned: Some(true),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_ne!(row(&b, &fresh).unwrap().id, id);
        assert_eq!(saved(&b), original);
        assert!(bindings(&b, Some(&window)).is_empty());
        assert!(!focus(&mut b, &window, &tab));
        assert_eq!(b.active_tab_id(&window, None), Some(fresh));
    }

    #[test]
    fn pin_shortcut_opens_a_shared_favorite_in_its_own_window() {
        let (mut b, window, tab) = browser();
        b.pin_tabs(std::slice::from_ref(&tab), true);
        let home = b.tabs[&tab].space_id.clone();
        let other = b.create_space("Other", None, None, None, Some(&home));
        b.settings.set("oneWindowPerSpace", true);
        let second = b.create_window(CreateWindow {
            space_id: Some(other),
            ..Default::default()
        });
        assert!(focus(&mut b, &second, &tab));
        assert_eq!(b.tabs[&tab].space_id, home);
        assert_eq!(b.ui.focused_window_id.as_ref(), Some(&window));
    }

    #[test]
    fn pin_shortcut_rejects_private_and_generated_rows() {
        let (mut b, _, tab) = browser();
        let private = b.create_window(CreateWindow {
            incognito: true,
            ..Default::default()
        });
        assert!(!focus(&mut b, &private, &tab));
        b.tabs[&tab].live_item = Some(bay_state::model::LiveItem {
            folder_id: "f".into(),
            item_id: "i".into(),
            extra: Default::default(),
        });
        assert!(row(&b, &tab).is_none());
    }

    #[test]
    fn pin_shortcut_conflicts_are_checked_in_both_directions_and_editor_keys_stay_reserved() {
        let (b, _, tab) = browser();
        let pin = row(&b, &tab).unwrap();
        let command = MenuShortcut {
            id: "open".into(),
            default_key: "j".into(),
            default_modifiers: vec!["command".into(), "option".into()],
            ..pin.clone()
        };
        let items = [pin, command];
        let overrides = with_shortcut(
            &Overrides::new(),
            &items[0].id,
            Some(&Combo::new("J", &["option", "command"])),
        );
        assert_eq!(conflict(&items, &overrides, &items[0]), Some(&items[1]));
        assert_eq!(conflict(&items, &overrides, &items[1]), Some(&items[0]));
        assert!(reserved(&Combo::new("c", &["command"]), true));
        assert!(reserved(&Combo::new("v", &["control", "shift"]), false));
        assert!(reserved(&Combo::new("x", &[]), true));
    }
}
