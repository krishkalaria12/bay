//! The rules that say where links from other apps open (sync/linkRules.ts): one record, so their order, which is their
//! priority, stays whole. A rule that opens a space names the chain's profile there, never this device's space.

use std::sync::Arc;

use bay_core::sync::scope::{Adapter, Extraction};
use bay_state::Browser;
use bay_state::store::{
    LinkDestination, normalize_external_link_rules, normalize_link_destination,
};
use indexmap::{IndexMap, IndexSet};
use serde_json::{Value, json};

use super::{Links, text};
use crate::host::{Host, on_store};

const KEY: &str = "linkRules:ordered";
const SETTING: &str = "externalLinkRules";

fn rules_of(b: &Browser) -> Vec<Value> {
    b.settings
        .value(SETTING)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// The space a rule opens and the chain's profile it was last tied to; None for one that opens no space.
fn space_of(rule: &Value) -> Option<(String, Option<String>)> {
    match normalize_link_destination(rule.get("destination")?)? {
        LinkDestination::Space {
            space_id,
            sync_profile_id,
        } => Some((space_id, sync_profile_id)),
        _ => None,
    }
}

/// The chain's profile a rule opens; None while its space has none yet.
fn profile_for(
    b: &Browser,
    links: &IndexMap<String, String>,
    rule: &Value,
    (space, profile): &(String, Option<String>),
) -> Option<String> {
    // A new sync chain gives spaces new profile ids.
    if b.spaces.contains_key(space) {
        return links.get(space).cloned();
    }
    // A deleted space that never synced can't be linked elsewhere: its rule stays, opening nothing.
    let unlinked = || format!("unlinked-rule:{}", text(rule, "id").unwrap_or_default());
    Some(
        profile
            .clone()
            .or_else(|| links.get(space).cloned())
            .unwrap_or_else(unlinked),
    )
}

/// The space here for the chain's profile, else a name that stands for it until there is one.
fn local_space(b: &Browser, links: &IndexMap<String, String>, profile: &str) -> String {
    links
        .iter()
        .find(|(space, linked)| *linked == profile && b.spaces.contains_key(*space))
        .map_or_else(
            || format!("sync-profile:{profile}"),
            |(space, _)| space.clone(),
        )
}

fn with_destination(rule: &Value, destination: Value) -> Value {
    let mut rule = rule.clone();
    if let Some(map) = rule.as_object_mut() {
        map.insert("destination".into(), destination);
    }
    rule
}

/// Ties the rules to their spaces as they're linked: the links can arrive after the rules, with no new record to apply.
pub fn resolve_link_rule_spaces(b: &mut Browser, links: &IndexMap<String, String>) {
    let mut changed = false;
    let rules: Vec<Value> = rules_of(b)
        .into_iter()
        .map(|rule| {
            let Some(destination) = space_of(&rule) else {
                return rule;
            };
            let Some(profile) = profile_for(b, links, &rule, &destination) else {
                return rule;
            };
            let space = local_space(b, links, &profile);
            if destination == (space.clone(), Some(profile.clone())) {
                return rule;
            }
            changed = true;
            with_destination(
                &rule,
                json!({ "kind": "space", "spaceId": space, "syncProfileId": profile }),
            )
        })
        .collect();
    if changed {
        b.update_settings([(SETTING.to_owned(), Value::Array(rules))]);
    }
}

pub struct LinkRulesAdapter {
    host: Arc<dyn Host>,
    links: Links,
    read: Option<Vec<Value>>,
}

impl LinkRulesAdapter {
    /// `links`: every linked space, synced here or not.
    pub fn new(host: Arc<dyn Host>, links: Links) -> Self {
        Self {
            host,
            links,
            read: None,
        }
    }
}

/// The rules as the chain has them; None while one opens a space with no profile yet.
fn synced_rules(
    b: &Browser,
    links: &IndexMap<String, String>,
    rules: &[Value],
) -> Option<Vec<Value>> {
    rules
        .iter()
        .map(|rule| match space_of(rule) {
            None => Some(rule.clone()),
            Some(destination) => {
                let profile = profile_for(b, links, rule, &destination)?;
                Some(with_destination(
                    rule,
                    json!({ "kind": "space", "profileId": profile }),
                ))
            }
        })
        .collect()
}

/// The chain's rules as this device's settings keep them. A malformed list is ignored as a whole, so a damaged one can't
/// silently remove a rule.
fn local_rules(
    b: &Browser,
    links: &IndexMap<String, String>,
    rules: &[Value],
) -> Option<Vec<Value>> {
    let local: Vec<Value> = rules
        .iter()
        .map(|rule| {
            let destination = rule.get("destination")?;
            if text(destination, "kind").as_deref() != Some("space") {
                return Some(rule.clone());
            }
            let profile = text(destination, "profileId").filter(|id| !id.is_empty())?;
            let space = local_space(b, links, &profile);
            Some(with_destination(
                rule,
                json!({ "kind": "space", "spaceId": space, "syncProfileId": profile }),
            ))
        })
        .collect::<Option<_>>()?;
    let kept = normalize_external_link_rules(Some(&Value::Array(local.clone())));
    (kept.len() == local.len()).then_some(local)
}

impl Adapter for LinkRulesAdapter {
    fn prefix(&self) -> &str {
        "linkRules:"
    }

    fn adopt_remote_on_join(&self) -> bool {
        true
    }

    fn extract(&mut self, _base: &dyn Fn(&str) -> Option<Value>) -> Option<Extraction> {
        let links = (self.links)();
        let (rules, synced) = on_store(&self.host, move |b| {
            let rules = rules_of(b);
            let synced = synced_rules(b, &links, &rules);
            (rules, synced)
        })?;
        self.read = Some(rules);
        // A new space gets its profile after the first cycle: until then nothing goes out.
        let values = IndexMap::from([(KEY.to_owned(), json!({ "rules": synced? }))]);
        Some(Extraction {
            values,
            ignore: None,
        })
    }

    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        changed: &IndexSet<String>,
        _base: &dyn Fn(&str) -> Option<Value>,
    ) -> bool {
        if !changed.contains(KEY) {
            return true;
        }
        let rules = visible
            .get(KEY)
            .and_then(|record| record.get("rules"))
            .and_then(Value::as_array)
            .cloned();
        let (links, read) = ((self.links)(), self.read.clone());
        on_store(&self.host, move |b| {
            let mine = rules_of(b);
            // Edits that can't go out yet stay: their spaces' profiles let them out first, then the chain's list lands.
            if synced_rules(b, &links, &mine).is_none() || read.is_some_and(|read| read != mine) {
                return false;
            }
            if let Some(local) = rules.and_then(|rules| local_rules(b, &links, &rules)) {
                b.update_settings([(SETTING.to_owned(), Value::Array(local))]);
            }
            true
        })
        .unwrap_or(false)
    }
}
