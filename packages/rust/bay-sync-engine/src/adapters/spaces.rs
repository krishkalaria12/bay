//! The spaces' names, colours and icons (adapters.ts profilesAdapter): one record a profile of the chain.

use std::sync::Arc;

use bay_core::sync::scope::{Adapter, Extraction};
use bay_state::store::{DEFAULT_SPACE_ID, SpacePatch};
use indexmap::{IndexMap, IndexSet};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::Links;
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
        serde_json::from_value(value.clone()).ok()
    }
}

pub struct SpacesAdapter {
    host: Arc<dyn Host>,
    links: Links,
    read: IndexMap<String, ProfileRecord>,
}

impl SpacesAdapter {
    /// `links`: the spaces that sync.
    pub fn new(host: Arc<dyn Host>, links: Links) -> Self {
        Self {
            host,
            links,
            read: IndexMap::new(),
        }
    }

    fn records(&self) -> Option<IndexMap<String, ProfileRecord>> {
        let links = (self.links)();
        on_store(&self.host, move |b| {
            links
                .iter()
                .filter_map(|(id, _)| Some((id.clone(), record_of(b, id)?)))
                .collect()
        })
    }
}

fn record_of(b: &bay_state::Browser, id: &str) -> Option<ProfileRecord> {
    let space = b.spaces.get(id)?;
    Some(ProfileRecord {
        n: space.name.clone(),
        c: space.color.clone(),
        i: space.icon.clone(),
        d: (id == DEFAULT_SPACE_ID).then_some(true),
        f: Some(space.folded == Some(true)),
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
        self.read = self.records()?;
        let values: IndexMap<String, Value> = self
            .read
            .iter()
            .filter_map(|(id, record)| Some((format!("prof:{}", links.get(id)?), json!(record))))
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
        let patches: Vec<(String, ProfileRecord)> = (self.links)()
            .into_iter()
            .filter_map(|(id, sync_id)| {
                let key = format!("prof:{sync_id}");
                let record =
                    ProfileRecord::of(visible.get(&key).filter(|_| changed.contains(&key))?)?;
                Some((id, record))
            })
            .collect();
        if patches.is_empty() {
            return true;
        }
        let read = self.read.clone();
        on_store(&self.host, move |b| {
            let edited = patches
                .iter()
                .any(|(id, _)| read.contains_key(id) && read.get(id) != record_of(b, id).as_ref());
            if edited {
                return false;
            }
            for (id, record) in patches {
                let patch = SpacePatch {
                    name: Some(record.n),
                    color: Some(record.c),
                    icon: record.i,
                    folded: record.f,
                    ..SpacePatch::default()
                };
                b.update_space(&id, patch);
            }
            true
        })
        .unwrap_or(false)
    }
}
