//! The Windows/Linux desktop's command keys: an ordered table with override-first rules, read from @bay/platform's
//! own JSON.
use std::collections::BTreeSet;

use serde::Deserialize;
use serde_json::Value;

use crate::shortcuts::{Combo, combo_id, menu_key};

/// Command on macOS, Control on other hosts. Ctrl+Alt can represent AltGr.
pub fn primary_modifier(macos: bool, platform: bool, control: bool, alt: bool) -> bool {
    if macos { platform } else { control && !alt }
}

/// F6 visits the visible panes in order, then the address and tab controls.
pub fn adjacent_region(current: usize, pages: usize, reverse: bool) -> usize {
    let regions = pages + 2;
    (current + if reverse { regions - 1 } else { 1 }) % regions
}

const TABLE: &str = include_str!("../../../../packages/platform/src/desktop-shortcuts.json");

/// Keys the table names that stay with the page (LEFT_TO_CHROME): Ctrl+Enter and F1.
const LEFT_TO_PAGE: &[&str] = &["showOnboarding", "returnToPinnedUrl"];

/// A command id (`command` or `command|arg`) and its keys, as a menu item takes them. An empty id is a
/// default that Settings moved or removed: its keys stay taken so they don't fall to another command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub id: String,
    pub combo: Combo,
}

#[derive(Deserialize)]
struct Row {
    command: String,
    key: String,
    #[serde(default)]
    r#mod: bool,
    #[serde(default)]
    ctrl: bool,
    #[serde(default)]
    alt: bool,
    #[serde(default)]
    shift: bool,
}

/// A key as menus spell it, with the two-character aliases folded ("\u{3}" is Enter, DEL is Backspace).
fn canonical_key(key: &str) -> String {
    match key {
        "\u{3}" => "\r".to_owned(),
        "\u{7f}" => "\u{8}".to_owned(),
        _ => menu_key(&key.to_lowercase()).unwrap_or_default(),
    }
}

fn modifiers(names: impl IntoIterator<Item = &'static str>) -> Vec<String> {
    let mut out: Vec<String> = names.into_iter().map(str::to_owned).collect();
    out.sort();
    out.dedup();
    out
}

/// Settings' saved keys, in menu spelling. Command is the platform modifier, Control, unless the chord
/// also names Control: that one keeps Command so it never collapses onto the Control-only chord.
pub fn native_combo(saved: &[String]) -> Combo {
    let control = saved.iter().skip(1).any(|m| m == "control");
    let mut out: Vec<String> = saved
        .iter()
        .skip(1)
        .map(|m| match m.as_str() {
            "command" if !control => "control".to_owned(),
            _ => m.clone(),
        })
        .collect();
    out.sort();
    out.dedup();
    Combo {
        key: saved.first().map(|k| canonical_key(k)).unwrap_or_default(),
        modifiers: out,
    }
    .without_recovery()
}

/// The table's bindings in order; where two share keys, the first keeps them (Ctrl+Shift+C copies the URL).
pub fn defaults() -> Vec<Binding> {
    let rows: Vec<Row> =
        serde_json::from_str(TABLE).expect("desktop-shortcuts.json is the shared table");
    let mut out = Vec::new();
    let mut taken = BTreeSet::new();
    for row in rows
        .iter()
        .filter(|row| !LEFT_TO_PAGE.contains(&row.command.as_str()))
    {
        let combo = Combo {
            key: canonical_key(&row.key),
            modifiers: modifiers(
                [
                    (row.r#mod || row.ctrl, "control"),
                    (row.alt, "option"),
                    (row.shift, "shift"),
                ]
                .into_iter()
                .filter_map(|(on, name)| on.then_some(name)),
            ),
        };
        let expanded: Vec<Binding> = match row.command.as_str() {
            "selectTab" => (1..=8)
                .map(|n| Binding {
                    id: format!("selectTab|{n}"),
                    combo: Combo {
                        key: n.to_string(),
                        ..combo.clone()
                    },
                })
                .collect(),
            // The menu's space items carry space ids; it gives the Nth of them "switchSpace|#N"'s keys.
            "switchSpace" => (1..=9)
                .map(|n| Binding {
                    id: format!("switchSpace|#{n}"),
                    combo: Combo {
                        key: n.to_string(),
                        ..combo.clone()
                    },
                })
                .collect(),
            "tabSwitcher" => {
                let mut backward = combo.clone();
                backward.modifiers.push("shift".into());
                backward.modifiers.sort();
                vec![
                    Binding {
                        id: "tabSwitcher|forward".into(),
                        combo,
                    },
                    Binding {
                        id: "tabSwitcher|backward".into(),
                        combo: backward,
                    },
                ]
            }
            _ => vec![Binding {
                id: row.command.clone(),
                combo,
            }],
        };
        out.extend(
            expanded
                .into_iter()
                .filter(|b| taken.insert(combo_id(&b.combo))),
        );
    }
    out
}

/// The window's keys (keyBindings): Settings' choices first, then the defaults they left alone, then the
/// changed defaults' keys with no command. The first binding of a chord wins. `actions` are the ids
/// Settings lists (the bar's commands here, SHORTCUT_ACTIONS there); saved ids spell an argument with ':'.
pub fn effective(setting: Option<&Value>, actions: &BTreeSet<String>) -> Vec<Binding> {
    let defaults = defaults();
    let chosen: Vec<Binding> = setting
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(id, saved)| {
            let id = id.replace(':', "|");
            let command = id.split('|').next().unwrap_or_default();
            if !actions.contains(&id) || LEFT_TO_PAGE.contains(&command) {
                return None;
            }
            let saved: Vec<String> = saved
                .as_array()?
                .iter()
                .map(|v| v.as_str().map(str::to_owned))
                .collect::<Option<_>>()?;
            Some(Binding {
                combo: native_combo(&saved),
                id,
            })
        })
        .collect();
    let changed: BTreeSet<String> = chosen.iter().map(|b| b.id.clone()).collect();
    let moved = defaults
        .iter()
        .filter(|b| changed.contains(&b.id))
        .map(|b| Binding {
            id: String::new(),
            combo: b.combo.clone(),
        });
    let kept = defaults
        .iter()
        .filter(|b| !changed.contains(&b.id))
        .cloned();
    let mut taken = BTreeSet::new();
    chosen
        .into_iter()
        .chain(kept)
        .chain(moved)
        .filter(|b| !b.combo.key.is_empty() && taken.insert(combo_id(&b.combo)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primary_follows_the_host_and_excludes_altgr() {
        assert!(primary_modifier(true, true, false, false));
        assert!(!primary_modifier(true, false, true, false));
        assert!(!primary_modifier(false, true, false, false));
        assert!(primary_modifier(false, false, true, false));
        assert!(!primary_modifier(false, false, true, true));
    }

    #[test]
    fn f6_reaches_each_pane_then_address_and_tabs_in_both_directions() {
        for pages in 1..=4 {
            let mut at = 0;
            for expected in (1..pages + 2).chain([0]) {
                at = adjacent_region(at, pages, false);
                assert_eq!(at, expected);
            }
            for expected in (0..pages + 2).rev() {
                at = adjacent_region(at, pages, true);
                assert_eq!(at, expected);
            }
        }
    }

    fn strings(value: &Value) -> Vec<String> {
        value
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn shared_cases_match_key_bindings() {
        let cases: Value = serde_json::from_str(include_str!(
            "../../../../packages/platform/src/desktop-shortcuts-cases.json"
        ))
        .unwrap();
        for case in cases.as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let actions = strings(&case["actions"]).into_iter().collect();
            let bindings = effective(Some(&case["overrides"]), &actions);
            for expected in case["expected"].as_array().unwrap() {
                let combo = native_combo(&strings(&expected["keys"]));
                let found = bindings
                    .iter()
                    .find(|b| combo_id(&b.combo) == combo_id(&combo))
                    .map(|b| b.id.replace('|', ":"));
                assert_eq!(found.as_deref(), expected["command"].as_str(), "{name}");
            }
        }
    }

    #[test]
    fn table_keys_are_menu_spelled_and_unique() {
        let all = defaults();
        let back = all.iter().find(|b| b.id == "back").unwrap();
        assert_eq!(back.combo, Combo::new("\u{F702}", &["option"]));
        for (command, key) in [("tabBack", "["), ("tabForward", "]")] {
            let jump = all.iter().find(|b| b.id == command).unwrap();
            assert_eq!(jump.combo, Combo::new(key, &["control", "option"]));
        }
        let pane = all.iter().find(|b| b.id == "focusNextPane").unwrap();
        assert_eq!(pane.combo, Combo::new("\u{F709}", &[]));
        assert!(all.iter().all(|b| !LEFT_TO_PAGE.contains(&b.id.as_str())));
        let ids: BTreeSet<_> = all.iter().map(|b| combo_id(&b.combo)).collect();
        assert_eq!(ids.len(), all.len());
        // reopenClosedWindow shares restoreClosed's and reopenClosedTab's keys: the first keeps them.
        assert!(all.iter().all(|b| b.id != "reopenClosedWindow"));
    }

    #[test]
    fn command_with_control_stays_distinct() {
        let both = native_combo(&strings(&serde_json::json!(["f", "command", "control"])));
        assert_eq!(both.modifiers, ["command", "control"]);
        let command = native_combo(&strings(&serde_json::json!(["f", "command"])));
        assert_eq!(command.modifiers, ["control"]);
        assert_ne!(combo_id(&both), combo_id(&command));
    }

    #[test]
    fn unknown_and_page_ids_are_ignored() {
        let setting = serde_json::json!({ "notACommand": ["t", "command"], "showOnboarding": ["t", "command"] });
        let listed = ["showOnboarding".to_owned()].into_iter().collect();
        let bindings = effective(Some(&setting), &listed);
        let t = native_combo(&strings(&serde_json::json!(["t", "command"])));
        let owner = bindings.iter().find(|b| combo_id(&b.combo) == combo_id(&t));
        assert_eq!(owner.map(|b| b.id.as_str()), Some("newTab"));
        let mut actions = BTreeSet::new();
        actions.insert("togglePictureInPicture".to_owned());
        let setting = serde_json::json!({ "togglePictureInPicture": ["t", "command"] });
        let owner = effective(Some(&setting), &actions)
            .into_iter()
            .find(|b| combo_id(&b.combo) == combo_id(&t));
        assert_eq!(
            owner.map(|b| b.id),
            Some("togglePictureInPicture".to_owned())
        );
    }
}
