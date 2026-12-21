//! Files pinned from Finder (sync/localFiles.ts): their paths and names. A path describes a pin and grants no access on
//! another device.

use std::sync::Arc;

use bay_core::sync::scope::{Adapter, Extraction};
use bay_state::model::LocalFilePin;
use bay_state::store::{is_incognito_space, normalize_local_files};
use bay_state::{Browser, JsNumber};
use indexmap::{IndexMap, IndexSet};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{apply_if_unchanged, extraction, from_val, positions_for, valid_position};
use crate::host::{Host, on_store};

const PREFIX: &str = "file:";

#[derive(Serialize, Deserialize)]
struct FileRecord {
    p: String,
    n: String,
    k: String,
    #[serde(default)]
    a: JsNumber,
    pos: String,
}

pub struct LocalFilesAdapter {
    host: Arc<dyn Host>,
    space: String,
    read: Option<Vec<LocalFilePin>>,
}

impl LocalFilesAdapter {
    pub fn new(host: Arc<dyn Host>, space: &str) -> Self {
        Self {
            host,
            space: space.to_owned(),
            read: None,
        }
    }
}

/// The space's pins in order; None for a space that's gone or private.
fn pins_of(b: &Browser, space: &str) -> Option<Vec<LocalFilePin>> {
    if !b.spaces.contains_key(space) || is_incognito_space(space) {
        return None;
    }
    let mut pins: Vec<_> = normalize_local_files(b.local_files.values(), Some(&b.spaces))
        .into_values()
        .filter(|p| p.space_id == space)
        .collect();
    pins.sort_by(|a, b| {
        a.order
            .0
            .total_cmp(&b.order.0)
            .then_with(|| a.id.cmp(&b.id))
    });
    Some(pins)
}

impl Adapter for LocalFilesAdapter {
    fn prefix(&self) -> &str {
        PREFIX
    }

    fn extract(&mut self, base: &dyn Fn(&str) -> Option<Value>) -> Option<Extraction> {
        let space = self.space.clone();
        self.read = on_store(&self.host, move |b| pins_of(b, &space))?;
        let pins = self.read.as_ref()?;
        let positions = positions_for(pins, |pin| {
            from_val::<FileRecord>(&base(&format!("{PREFIX}{}", pin.id))?).map(|r| r.pos)
        });
        let values = pins
            .iter()
            .zip(positions)
            .map(|(pin, pos)| {
                let rec = FileRecord {
                    p: pin.path.clone(),
                    n: pin.name.clone(),
                    k: pin.kind.clone(),
                    a: pin.created_at,
                    pos,
                };
                (format!("{PREFIX}{}", pin.id), json!(rec))
            })
            .collect();
        Some(extraction(values))
    }

    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        changed: &IndexSet<String>,
        _base: &dyn Fn(&str) -> Option<Value>,
    ) -> bool {
        let gone: Vec<String> = changed
            .iter()
            .filter(|k| !visible.contains_key(*k))
            .filter_map(|k| k.strip_prefix(PREFIX).map(str::to_owned))
            .collect();
        let parsed: Vec<(String, FileRecord)> = visible
            .iter()
            .filter_map(|(k, v)| {
                let id = k.strip_prefix(PREFIX).filter(|id| !id.is_empty())?;
                let rec: FileRecord =
                    from_val(v).filter(|r: &FileRecord| valid_position(&r.pos))?;
                Some((id.to_owned(), rec))
            })
            .collect();
        let (space, read) = (self.space.clone(), self.read.take());
        let s2 = space.clone();
        apply_if_unchanged(
            &self.host,
            read.map(Some),
            move |b| pins_of(b, &s2),
            move |b| {
                let mut incoming: Vec<(String, LocalFilePin)> = parsed
                    .into_iter()
                    .filter_map(|(id, r)| {
                        let old = b.local_files.get(&id);
                        if old.is_some_and(|p| p.space_id != space) {
                            return None;
                        }
                        let pin = LocalFilePin {
                            id: id.clone(),
                            space_id: space.clone(),
                            path: r.p,
                            name: r.n,
                            kind: r.k,
                            created_at: r.a,
                            order: JsNumber(0.),
                            expanded: old.is_some_and(|p| p.expanded),
                            extra: Default::default(),
                        };
                        Some((
                            r.pos,
                            normalize_local_files([&pin], Some(&b.spaces)).shift_remove(&id)?,
                        ))
                    })
                    .collect();
                incoming.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.id.cmp(&b.1.id)));
                // A malformed record erases no pin: only a removed one does.
                for id in gone {
                    if b.local_files.get(&id).is_some_and(|p| p.space_id == space) {
                        b.local_files.shift_remove(&id);
                    }
                }
                for (order, (_, pin)) in incoming.into_iter().enumerate() {
                    b.local_files.insert(
                        pin.id.clone(),
                        LocalFilePin {
                            order: JsNumber(order as f64),
                            ..pin
                        },
                    );
                }
                true
            },
        )
    }
}
