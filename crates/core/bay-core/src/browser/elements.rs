//! Local picker records. Keep the existing string list on disk. A versioned JSON
//! object is an invalid CSS selector, so older clients safely skip new edits.

use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    version: u8,
    host: String,
    selector: String,
    fingerprint: String,
    label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    layout: Option<Layout>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Layout {
    viewport: String,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

impl Rule {
    fn parse(raw: &str) -> Option<Self> {
        if raw.len() > 8192 {
            return None;
        }
        let rule: Self = serde_json::from_str(raw).ok()?;
        if rule.version != 1
            || rule.selector.trim().is_empty()
            || rule.selector.len() > 2000
            || rule.selector.chars().any(char::is_control)
            || rule.label.trim().is_empty()
            || rule.label.chars().any(char::is_control)
            || rule.label.chars().count() > 96
            || rule.fingerprint.len() != 16
            || !rule.fingerprint.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return None;
        }
        if let Some(l) = &rule.layout
            && (!matches!(l.viewport.as_str(), "portrait" | "landscape")
                || !(-16384..=16384).contains(&l.x)
                || !(-16384..=16384).contains(&l.y)
                || !(1..=16384).contains(&l.width)
                || !(1..=16384).contains(&l.height))
        {
            return None;
        }
        Some(rule)
    }

    fn viewport(&self) -> Option<&str> {
        self.layout.as_ref().map(|layout| layout.viewport.as_str())
    }
}

/// The app supplies the current site and action independently of the page response.
/// Updating a layout replaces only that orientation's edit.
#[uniffi::export]
pub fn save_element_rule(
    mut rules: Vec<String>,
    host: &str,
    json: &str,
    layout: bool,
) -> Option<Vec<String>> {
    let next = Rule::parse(json)?;
    if next.host != host || host.is_empty() || next.layout.is_some() != layout {
        return None;
    }
    rules.retain(|raw| {
        Rule::parse(raw).is_none_or(|old| {
            old.selector != next.selector || old.host != host || old.viewport() != next.viewport()
        })
    });
    if rules.len() >= 300 {
        return None;
    }
    rules.push(serde_json::to_string(&next).ok()?);
    Some(rules)
}

#[uniffi::export]
pub fn element_rule_label(rule: &str) -> String {
    Rule::parse(rule).map_or_else(|| rule.chars().take(80).collect(), |r| r.label)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn element_rules_keep_legacy_entries_and_other_orientations() {
        let mut rule = json!({"version":1,"host":"example.com","selector":"aside","label":"Sidebar",
            "fingerprint":"0123456789abcdef"});
        let saved = |rules, rule: &serde_json::Value| {
            save_element_rule(
                rules,
                "example.com",
                &rule.to_string(),
                rule.get("layout").is_some(),
            )
            .unwrap()
        };
        let rules = saved(vec!["#legacy".into()], &rule);
        rule["layout"] = json!({"viewport":"landscape","x":0,"y":0,"width":270,"height":400});
        let rules = saved(rules, &rule);
        rule["layout"]["viewport"] = json!("portrait");
        let rules = saved(rules, &rule);
        rule["layout"]["width"] = json!(290);
        let rules = saved(rules, &rule);
        assert_eq!(rules.len(), 4);
        assert_eq!(rules[0], "#legacy");
        assert_eq!(element_rule_label(&rules[1]), "Sidebar");
        assert_eq!(Rule::parse(&rules[3]).unwrap().layout.unwrap().width, 290);
        assert_eq!(crate::store::parse::parse_selectors(&json!(rules)), rules);
    }

    #[test]
    fn element_rules_reject_foreign_malformed_or_unbounded_edits() {
        let mut rule = json!({"version":1,"host":"example.com","selector":"aside","label":"Sidebar",
            "fingerprint":"0123456789abcdef"});
        assert!(save_element_rule(vec![], "other.com", &rule.to_string(), false).is_none());
        assert!(save_element_rule(vec![], "example.com", &rule.to_string(), true).is_none());
        rule["value"] = json!("secret");
        assert!(Rule::parse(&rule.to_string()).is_none());
        rule.as_object_mut().unwrap().remove("value");
        rule["layout"] = json!({"viewport":"portrait","x":0,"y":0,"width":-20,"height":400});
        assert!(Rule::parse(&rule.to_string()).is_none());
        rule["layout"]["width"] = json!(240);
        rule["version"] = json!(2);
        assert!(Rule::parse(&rule.to_string()).is_none());
    }
}
