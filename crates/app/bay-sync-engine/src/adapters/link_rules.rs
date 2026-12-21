//! The rules that say where links from other apps open (sync/linkRules.ts): one record, so their order stays whole.

use std::sync::Arc;

use bay_core::sync::scope::{Adapter, Extraction};
use bay_state::Browser;
use bay_state::store::{
    LinkDestination, normalize_external_link_rules, normalize_link_destination,
};
use indexmap::{IndexMap, IndexSet};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Links, extraction, from_val};
use crate::host::{Host, on_store};

const KEY: &str = "linkRules:ordered";
const SETTING: &str = "externalLinkRules";

#[derive(Deserialize)]
struct SyncedDest {
    kind: String,
    #[serde(default, rename = "profileId")]
    profile_id: Option<String>,
}

#[derive(Deserialize)]
struct RulesRecord {
    rules: Vec<Value>,
}

fn rules_of(b: &Browser) -> Vec<Value> {
    b.settings
        .value(SETTING)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn space_of(rule: &Value) -> Option<(String, Option<String>)> {
    match normalize_link_destination(rule.get("destination")?)? {
        LinkDestination::Space {
            space_id,
            sync_profile_id,
        } => Some((space_id, sync_profile_id)),
        _ => None,
    }
}

fn profile_for(
    b: &Browser,
    links: &IndexMap<String, String>,
    rule: &Value,
    (space, profile): &(String, Option<String>),
) -> Option<String> {
    if b.spaces.contains_key(space) {
        return links.get(space).cloned();
    }
    Some(
        profile
            .clone()
            .or_else(|| links.get(space).cloned())
            .unwrap_or_else(|| {
                format!(
                    "unlinked-rule:{}",
                    rule.get("id").and_then(Value::as_str).unwrap_or_default()
                )
            }),
    )
}

fn local_space(b: &Browser, links: &IndexMap<String, String>, profile: &str) -> String {
    links
        .iter()
        .find(|(space, linked)| *linked == profile && b.spaces.contains_key(*space))
        .map_or_else(
            || format!("sync-profile:{profile}"),
            |(space, _)| space.clone(),
        )
}

fn with_dest(rule: &Value, dest: Value) -> Value {
    let mut rule = rule.clone();
    if let Some(map) = rule.as_object_mut() {
        map.insert("destination".into(), dest);
    }
    rule
}

fn local_dest(space_id: String, profile: String) -> Value {
    json!(LinkDestination::Space {
        space_id,
        sync_profile_id: Some(profile)
    })
}

/// Ties the rules to their spaces as they're linked.
pub fn resolve_link_rule_spaces(b: &mut Browser, links: &IndexMap<String, String>) {
    let mut changed = false;
    let rules: Vec<Value> = rules_of(b)
        .into_iter()
        .map(|rule| {
            let Some(dest) = space_of(&rule) else {
                return rule;
            };
            let Some(profile) = profile_for(b, links, &rule, &dest) else {
                return rule;
            };
            let space = local_space(b, links, &profile);
            if dest == (space.clone(), Some(profile.clone())) {
                return rule;
            }
            changed = true;
            with_dest(&rule, local_dest(space, profile))
        })
        .collect();
    if changed {
        b.update_settings([(SETTING.to_owned(), Value::Array(rules))]);
    }
}

fn synced_rules(
    b: &Browser,
    links: &IndexMap<String, String>,
    rules: &[Value],
) -> Option<Vec<Value>> {
    rules
        .iter()
        .map(|rule| match space_of(rule) {
            None => Some(rule.clone()),
            Some(dest) => {
                let profile = profile_for(b, links, rule, &dest)?;
                Some(with_dest(
                    rule,
                    json!({ "kind": "space", "profileId": profile }),
                ))
            }
        })
        .collect()
}

fn local_rules(
    b: &Browser,
    links: &IndexMap<String, String>,
    rules: &[Value],
) -> Option<Vec<Value>> {
    let local: Vec<Value> = rules
        .iter()
        .map(|rule| {
            let dest: SyncedDest = from_val(rule.get("destination")?)?;
            if dest.kind != "space" {
                return Some(rule.clone());
            }
            let profile = dest.profile_id.filter(|id| !id.is_empty())?;
            Some(with_dest(
                rule,
                local_dest(local_space(b, links, &profile), profile),
            ))
        })
        .collect::<Option<_>>()?;
    (normalize_external_link_rules(Some(&Value::Array(local.clone()))).len() == local.len())
        .then_some(local)
}

pub struct LinkRulesAdapter {
    host: Arc<dyn Host>,
    links: Links,
    read: Option<Vec<Value>>,
}

impl LinkRulesAdapter {
    pub fn new(host: Arc<dyn Host>, links: Links) -> Self {
        Self {
            host,
            links,
            read: None,
        }
    }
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
        Some(extraction(IndexMap::from([(
            KEY.to_owned(),
            json!({ "rules": synced? }),
        )])))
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
            .and_then(from_val::<RulesRecord>)
            .map(|r| r.rules);
        let (links, read) = ((self.links)(), self.read.clone());
        on_store(&self.host, move |b| {
            let mine = rules_of(b);
            if synced_rules(b, &links, &mine).is_none() || read.is_some_and(|r| r != mine) {
                return false;
            }
            if let Some(local) = rules.and_then(|r| local_rules(b, &links, &r)) {
                b.update_settings([(SETTING.to_owned(), Value::Array(local))]);
            }
            true
        })
        .unwrap_or(false)
    }
}
