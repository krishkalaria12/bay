//! Picker edits are local, like scripts. Keeping them beside the synced Boost
//! protects page labels and avoids sending a bare selector to an older client.

use super::{Boost, all, patch};
pub use bay_core::browser::element_rule_label;
use bay_core::browser::save_element_rule;
use serde_json::{Map, Value, json};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Edits {
    pub legacy: Vec<String>,
    pub local: Vec<String>,
}

impl Edits {
    pub fn read(doc: &Map<String, Value>, boost: &Boost) -> Self {
        let local = doc
            .get("elementRules")
            .and_then(|rules| rules.get(&boost.id))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|s| s.starts_with('{') && s.len() <= 8192)
            .take(300)
            .map(str::to_owned)
            .collect();
        Self {
            legacy: boost.zaps.clone(),
            local,
        }
    }

    pub fn rules(&self) -> impl Iterator<Item = &String> {
        self.legacy.iter().chain(&self.local)
    }

    pub fn save(&mut self, host: &str, data: &Value, layout: bool) -> bool {
        let Some(rules) = data["rules"].as_array() else {
            return false;
        };
        if rules.is_empty() || rules.len() > 100 || (layout && rules.len() != 1) {
            return false;
        }
        let mut local = self.local.clone();
        for rule in rules {
            let Some(next) = save_element_rule(local, host, &rule.to_string(), layout) else {
                return false;
            };
            local = next;
        }
        if local.len() + self.legacy.len() > 300 {
            return false;
        }
        self.local = local;
        true
    }

    pub fn write(&self, doc: &mut Map<String, Value>, boost: &Boost, now: f64) {
        if self.legacy != boost.zaps {
            patch(doc, &boost.id, &json!({"zaps":self.legacy}), now);
        }
        if self.local.is_empty() {
            if let Some(map) = doc.get_mut("elementRules").and_then(Value::as_object_mut) {
                map.remove(&boost.id);
            }
        } else {
            let map = doc.entry("elementRules").or_insert_with(|| json!({}));
            if !map.is_object() {
                *map = json!({});
            }
            map[&boost.id] = json!(self.local);
        }
    }
}

pub fn for_site(doc: &Map<String, Value>, site: &str) -> Vec<String> {
    if doc.get("on") == Some(&Value::Bool(false)) {
        return Vec::new();
    }
    let mut rules = Vec::new();
    for boost in all(doc).iter().filter(|b| b.host == site && b.enabled) {
        let edits = Edits::read(doc, boost);
        rules.extend(edits.legacy);
        rules.extend(edits.local);
    }
    rules
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boosts::{export_boost, new_boost, put, user_css};

    #[test]
    fn edits_are_local_and_suspended_when_the_boost_or_site_changes() {
        let mut doc = Map::new();
        let mut boost = new_boost("1", "example.com", 1., "Example").unwrap();
        boost.zaps = vec!["div:first-child".into()];
        put(&mut doc, &boost);
        let mut edits = Edits::read(&doc, &boost);
        let rule = json!({"version":1, "host":"example.com", "selector":"#ad",
            "fingerprint":"0123456789abcdef","label":"Sponsored"});
        assert!(!edits.save(&boost.host, &json!({"rules":[rule,{}]}), false));
        assert!(edits.local.is_empty());
        assert!(edits.save(&boost.host, &json!({"rules":[rule]}), false));
        edits.write(&mut doc, &boost, 2.);
        let restored: Map<String, Value> =
            serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
        assert_eq!(Edits::read(&restored, &boost), edits);
        assert!(!export_boost(&boost, None).contains("Sponsored"));
        assert!(!user_css(&boost).contains("first-child"));
        assert_eq!(for_site(&doc, "example.com").len(), 2);
        assert!(for_site(&doc, "other.com").is_empty());
        doc.insert("on".into(), json!(false));
        assert!(for_site(&doc, "example.com").is_empty());
        doc.insert("on".into(), json!(true));
        Edits::default().write(&mut doc, &boost, 3.);
        assert!(for_site(&doc, "example.com").is_empty());
    }
}
