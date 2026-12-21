//! The spaces' names, colours and icons (adapters.ts profilesAdapter): one record a profile of the chain.

use std::sync::Arc;

use bay_core::sync::scope::{Adapter, Extraction};
use bay_state::Browser;
use bay_state::store::{DEFAULT_SPACE_ID, SpacePatch};
use indexmap::{IndexMap, IndexSet};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Links, from_val};
use crate::host::{Host, on_store};

/// A space as the chain has it: its name, colour, icon, whether it's the default one, and folded.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProfileRecord {
    pub n: String,
    pub c: String,
    #[serde(default)]
    pub i: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub d: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub f: Option<bool>,
}

impl ProfileRecord {
    pub fn of(value: &Value) -> Option<Self> {
        from_val(value)
    }
}

pub struct SpacesAdapter {
    host: Arc<dyn Host>,
    links: Links,
    read: IndexMap<String, ProfileRecord>,
}

impl SpacesAdapter {
    pub fn new(host: Arc<dyn Host>, links: Links) -> Self {
        Self {
            host,
            links,
            read: IndexMap::new(),
        }
    }
}

fn record_of(b: &Browser, id: &str) -> Option<ProfileRecord> {
    let s = b.spaces.get(id)?;
    Some(ProfileRecord {
        n: s.name.clone(),
        c: s.color.clone(),
        i: s.icon.clone(),
        d: (id == DEFAULT_SPACE_ID).then_some(true),
        f: Some(s.folded == Some(true)),
    })
}

impl Adapter for SpacesAdapter {
    fn prefix(&self) -> &str {
        "prof:"
    }
    fn adopt_remote_on_join(&self) -> bool {
        true
    }

    fn extract(&mut self, _base: &dyn Fn(&str) -> Option<Value>) -> Option<Extraction> {
        let links = (self.links)();
        let l = links.clone();
        self.read = on_store(&self.host, move |b| {
            l.keys()
                .filter_map(|id| Some((id.clone(), record_of(b, id)?)))
                .collect()
        })?;
        let values: IndexMap<String, Value> = self
            .read
            .iter()
            .filter_map(|(id, rec)| Some((format!("prof:{}", links.get(id)?), json!(rec))))
            .collect();
        let mine: IndexSet<String> = values.keys().cloned().collect();
        Some(Extraction {
            values,
            ignore: Some(Box::new(move |key, _| !mine.contains(key))),
        })
    }

    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        changed: &IndexSet<String>,
        _base: &dyn Fn(&str) -> Option<Value>,
    ) -> bool {
        let patches: Vec<_> = (self.links)()
            .into_iter()
            .filter_map(|(id, sync_id)| {
                let key = format!("prof:{sync_id}");
                Some((
                    id,
                    ProfileRecord::of(visible.get(&key).filter(|_| changed.contains(&key))?)?,
                ))
            })
            .collect();
        if patches.is_empty() {
            return true;
        }
        let read = self.read.clone();
        on_store(&self.host, move |b| {
            if patches
                .iter()
                .any(|(id, _)| read.contains_key(id) && read.get(id) != record_of(b, id).as_ref())
            {
                return false;
            }
            for (id, r) in patches {
                b.update_space(
                    &id,
                    SpacePatch {
                        name: Some(r.n),
                        color: Some(r.c),
                        icon: r.i,
                        folded: r.f,
                        ..Default::default()
                    },
                );
            }
            true
        })
        .unwrap_or(false)
    }
}
