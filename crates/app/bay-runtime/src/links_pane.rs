//! Settings › Links (components/settings/panes/LinkRules.tsx, LittleBaySettings.tsx): the link rules' list and its
//! editor, where links go when no rule matches, and Little Bay's shortcut and put-away time.

use bay_state::Browser;
use bay_state::store::{
    LinkDestination, LinkMatchType, normalize_external_link_rules, validate_link_pattern,
};
use serde_json::{Value, json};

use crate::shortcuts::{Combo, MenuShortcut, Overrides, combo_id, effective, format_shortcut};

const RULES: &str = "externalLinkRules";

/// A destination as the pop-ups name it: "space:<id>", "mostRecentSpace", "littleBay" or "newWindow".
pub fn selected_of(destination: &Value) -> String {
    match destination.get("kind").and_then(Value::as_str) {
        Some("space") => format!(
            "space:{}",
            destination
                .get("spaceId")
                .and_then(Value::as_str)
                .unwrap_or_default()
        ),
        Some(kind) => kind.to_owned(),
        None => "mostRecentSpace".to_owned(),
    }
}

/// A pop-up's choice as a destination.
pub fn destination_of(selected: &str) -> Value {
    match selected.strip_prefix("space:") {
        Some(space) => json!({ "kind": "space", "spaceId": space }),
        None => json!({ "kind": selected }),
    }
}

/// Where links from other apps go when no rule matches (defaultLinkDestination): the setting, else Little Bay or the
/// most recent space as the older switch says.
pub fn default_destination(external_default: Option<&Value>, open_in_little_bay: bool) -> Value {
    match external_default.filter(|v| v.is_object()) {
        Some(value) => value.clone(),
        None if open_in_little_bay => json!({ "kind": "littleBay" }),
        None => json!({ "kind": "mostRecentSpace" }),
    }
}

/// What a rule's row says: "1. pattern", and "Contains · Any app → Space".
pub fn rule_row(
    index: usize,
    rule: &bay_state::store::ExternalLinkRule,
    space_name: impl Fn(&str) -> Option<String>,
) -> (String, String) {
    let target = match &rule.destination {
        LinkDestination::Space { space_id, .. } => space_name(space_id)
            .unwrap_or_else(|| "Missing space. Edit this rule to choose another.".to_owned()),
        LinkDestination::MostRecentSpace => "Most Recent Space".to_owned(),
        LinkDestination::LittleBay => "Little Bay".to_owned(),
        LinkDestination::NewWindow => "New Window".to_owned(),
    };
    let kind = match rule.match_type {
        Some(LinkMatchType::Domain) => "Domain and subdomains",
        Some(LinkMatchType::Contains) => "Contains",
        Some(LinkMatchType::Equals) => "Is equal to",
        None => "Wildcard (existing rule)",
    };
    (
        format!("{}. {}", index + 1, rule.pattern),
        format!(
            "{kind} · {} → {target}",
            rule.source_app.as_deref().unwrap_or("Any app")
        ),
    )
}

/// The rules with one moved up (-1) or down (1); unchanged at an end.
pub fn moved(rules: &[Value], id: &str, direction: i32) -> Vec<Value> {
    let mut next = rules.to_vec();
    let Some(from) = next
        .iter()
        .position(|r| r.get("id").and_then(Value::as_str) == Some(id))
    else {
        return next;
    };
    let to = from as i64 + i64::from(direction);
    if to >= 0 && (to as usize) < next.len() {
        next.swap(from, to as usize);
    }
    next
}

/// The rules as saved.
pub fn rules(b: &Browser) -> Vec<Value> {
    b.settings
        .value(RULES)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

pub fn save_rules(b: &mut Browser, rules: Vec<Value>) {
    b.update_settings([(RULES.to_owned(), Value::Array(rules))]);
}

/// Moves a saved rule up (-1) or down (1).
pub fn move_rule(b: &mut Browser, id: &str, direction: i32) {
    let next = moved(&rules(b), id, direction);
    save_rules(b, next);
}

pub fn delete_rule(b: &mut Browser, id: &str) {
    let mut next = rules(b);
    next.retain(|r| r.get("id").and_then(Value::as_str) != Some(id));
    save_rules(b, next);
}

/// The spaces a rule can send links to, in the sidebar's order: (id, name), private ones left out.
pub fn rule_spaces(b: &Browser) -> Vec<(String, String)> {
    b.space_order
        .iter()
        .filter_map(|id| b.spaces.get(id))
        .filter(|s| !bay_state::store::is_incognito_space(&s.id))
        .map(|s| (s.id.clone(), s.name.clone()))
        .collect()
}

/// What the rule editor holds when saved.
pub struct RuleInput<'a> {
    pub pattern: &'a str,
    /// "domain", "contains", "equals" or "wildcard".
    pub match_type: &'a str,
    pub source_app: &'a str,
    pub destination: Value,
}

/// The rules with the editor's rule saved (in place when `editing`, else at the end), or what's wrong with it.
/// `space_exists` says whether a space id is one of the store's.
pub fn saved(
    rules: &[Value],
    editing: Option<&str>,
    new_id: impl FnOnce() -> String,
    input: &RuleInput,
    space_exists: impl Fn(&str) -> bool,
) -> Result<Vec<Value>, String> {
    let pattern = input.pattern.trim();
    let source = input.source_app.trim();
    let kind = match input.match_type {
        "domain" => Some(LinkMatchType::Domain),
        "contains" => Some(LinkMatchType::Contains),
        "equals" => Some(LinkMatchType::Equals),
        _ => None,
    };
    if let Some(error) = validate_link_pattern(pattern, kind) {
        return Err(error.to_owned());
    }
    if !source.is_empty()
        && !source
            .chars()
            .all(|c| c.is_alphanumeric() || "_.-".contains(c))
    {
        return Err(
            "Enter an app bundle ID without spaces, or leave it blank for any app.".to_owned(),
        );
    }
    if input.destination.get("kind").and_then(Value::as_str) == Some("space") {
        let space = input
            .destination
            .get("spaceId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !space_exists(space) {
            return Err("Choose an existing space for this rule.".to_owned());
        }
    }
    let id = editing.map_or_else(new_id, str::to_owned);
    let mut rule = json!({ "id": id, "pattern": pattern });
    if kind.is_some() {
        rule["matchType"] = json!(input.match_type);
    }
    if !source.is_empty() {
        rule["sourceApp"] = json!(source);
    }
    rule["destination"] = input.destination.clone();
    let mut next = rules.to_vec();
    match next
        .iter_mut()
        .find(|r| editing.is_some() && r.get("id").and_then(Value::as_str) == editing)
    {
        Some(existing) => *existing = rule,
        None => next.push(rule),
    }
    Ok(next)
}

/// The rules the store keeps that are fine to show, in order.
pub fn shown_rules(setting: Option<&Value>) -> Vec<bay_state::store::ExternalLinkRule> {
    normalize_external_link_rules(setting)
}

/// Little Bay's put-away choices, with a time chosen elsewhere kept as itself (PUT_AWAY_CHOICES).
pub fn put_away_choices(hours: Option<f64>) -> (String, Vec<(String, String)>) {
    let mut choices: Vec<(String, String)> = [
        ("1", "After 1 hour"),
        ("6", "After 6 hours"),
        ("12", "After 12 hours"),
        ("24", "After 24 hours"),
        ("never", "Never"),
    ]
    .iter()
    .map(|(v, t)| ((*v).to_owned(), (*t).to_owned()))
    .collect();
    let value = hours.map_or_else(|| "never".to_owned(), |h| format!("{h}"));
    if !choices.iter().any(|(v, _)| *v == value) {
        choices.push((value.clone(), format!("After {value} hours")));
    }
    (value, choices)
}

/// A recorded shortcut with the key code the host resolved from its current keyboard layout.
pub fn little_bay_shortcut_with_code(combo: &Combo, code: Option<u16>) -> Option<Value> {
    let modifiers: Vec<&str> = combo
        .modifiers
        .iter()
        .map(String::as_str)
        .filter(|m| *m != "function")
        .collect();
    if !modifiers.iter().any(|m| *m != "shift") {
        return None;
    }
    let code = code?;
    Some(json!({ "key": combo.key, "keyCode": code, "modifiers": modifiers }))
}

/// The saved Little Bay shortcut as keys.
pub fn little_bay_combo(setting: Option<&Value>) -> Option<Combo> {
    let value = setting.filter(|v| v.is_object())?;
    Some(Combo {
        key: value.get("key")?.as_str()?.to_owned(),
        modifiers: value
            .get("modifiers")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|m| m.as_str().map(str::to_owned))
            .collect(),
    })
}

/// What the Little Bay shortcut row says (shortcutDescription): when another app holds the keys (`taken`), or when
/// one of Bay's own menu items has them (not New Little Bay Window), where the shortcut wins.
pub fn little_bay_description(
    shortcut: Option<&Combo>,
    taken: bool,
    items: &[MenuShortcut],
    overrides: &Overrides,
) -> String {
    let Some(shortcut) = shortcut else {
        return "A shortcut that opens Little Bay ready to type, even when Bay is in the background.".to_owned();
    };
    let keys = format_shortcut(shortcut);
    if taken {
        return format!("{keys} is taken by another app or by macOS. Choose another.");
    }
    let target = if cfg!(target_os = "macos") {
        combo_id(shortcut)
    } else if shortcut.key.is_empty() {
        String::new()
    } else {
        let mut raw = Vec::with_capacity(1 + shortcut.modifiers.len());
        raw.push(shortcut.key.clone());
        raw.extend(shortcut.modifiers.iter().cloned());
        combo_id(&crate::desktop_shortcuts::native_combo(&raw))
    };
    let clash = items.iter().find(|item| {
        item.title != "New Little Bay Window" && combo_id(&effective(item, overrides)) == target
    });
    match clash {
        Some(item) => format!(
            "Also Bay’s {}: in Bay, {keys} opens Little Bay instead.",
            item.title
        ),
        None => format!("{keys} opens Little Bay ready to type, from any app."),
    }
}

/// Turning the Little Bay shortcut on gives it ⌥⌘N (DEFAULT_LITTLE_BAY_SHORTCUT).
pub fn default_little_bay_shortcut() -> Value {
    json!({ "key": "n", "keyCode": 45, "modifiers": ["option", "command"] })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input<'a>(pattern: &'a str, kind: &'a str, source: &'a str, to: &str) -> RuleInput<'a> {
        RuleInput {
            pattern,
            match_type: kind,
            source_app: source,
            destination: destination_of(to),
        }
    }

    #[test]
    fn destinations_round_trip_through_the_pop_ups() {
        for selected in ["space:s1", "littleBay", "mostRecentSpace", "newWindow"] {
            assert_eq!(selected_of(&destination_of(selected)), selected);
        }
        assert_eq!(selected_of(&default_destination(None, true)), "littleBay");
        assert_eq!(
            selected_of(&default_destination(Some(&Value::Null), false)),
            "mostRecentSpace"
        );
        let chosen = json!({"kind": "space", "spaceId": "s2"});
        assert_eq!(
            selected_of(&default_destination(Some(&chosen), true)),
            "space:s2"
        );
    }

    #[test]
    fn saves_new_and_edited_rules_and_says_whats_wrong() {
        let exists = |s: &str| s == "s1";
        let added = saved(
            &[],
            None,
            || "r1".into(),
            &input(" github.com ", "contains", "", "space:s1"),
            exists,
        )
        .unwrap();
        assert_eq!(
            added,
            vec![
                json!({"id": "r1", "pattern": "github.com", "matchType": "contains", "destination": {"kind": "space", "spaceId": "s1"}})
            ]
        );
        let edited = saved(
            &added,
            Some("r1"),
            || unreachable!(),
            &input("github.com/*", "wildcard", "com.apple.mail", "littleBay"),
            exists,
        )
        .unwrap();
        assert_eq!(edited.len(), 1);
        assert_eq!(edited[0]["sourceApp"], "com.apple.mail");
        assert!(edited[0].get("matchType").is_none());
        assert_eq!(
            saved(
                &[],
                None,
                || "r".into(),
                &input("", "contains", "", "littleBay"),
                exists
            )
            .unwrap_err(),
            "Enter the URL or text to match."
        );
        assert_eq!(
            saved(
                &[],
                None,
                || "r".into(),
                &input("x", "contains", "com apple", "littleBay"),
                exists
            )
            .unwrap_err(),
            "Enter an app bundle ID without spaces, or leave it blank for any app."
        );
        assert_eq!(
            saved(
                &[],
                None,
                || "r".into(),
                &input("x", "contains", "", "space:gone"),
                exists
            )
            .unwrap_err(),
            "Choose an existing space for this rule."
        );
    }

    #[test]
    fn moves_rules_within_the_list() {
        let rules = vec![json!({"id": "a"}), json!({"id": "b"})];
        assert_eq!(moved(&rules, "b", -1)[0]["id"], "b");
        assert_eq!(moved(&rules, "a", -1)[0]["id"], "a");
        assert_eq!(moved(&rules, "b", 1)[1]["id"], "b");
    }

    #[test]
    fn moves_and_deletes_saved_rules() {
        let mut b = Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
        let rule = |id: &str| json!({"id": id, "pattern": format!("{id}.com"), "matchType": "contains", "destination": {"kind": "mostRecentSpace"}});
        save_rules(&mut b, vec![rule("a"), rule("b"), rule("c")]);
        let ids = |b: &Browser| -> Vec<String> {
            rules(b)
                .iter()
                .filter_map(|r| r["id"].as_str().map(str::to_owned))
                .collect()
        };
        move_rule(&mut b, "c", -1);
        assert_eq!(ids(&b), ["a", "c", "b"]);
        move_rule(&mut b, "a", -1);
        assert_eq!(ids(&b), ["a", "c", "b"]);
        delete_rule(&mut b, "c");
        assert_eq!(ids(&b), ["a", "b"]);
        assert!(
            rule_spaces(&b)
                .iter()
                .all(|(id, _)| !bay_state::store::is_incognito_space(id))
        );
    }
}
