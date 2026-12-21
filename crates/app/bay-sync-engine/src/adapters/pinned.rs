//! A space's pinned tabs, folders and groups (adapters.ts pinnedAdapter).

use std::sync::Arc;

use bay_core::sync::scope::{Adapter, Extraction};
use bay_state::store::{SyncedPin, SyncedPinGroup, SyncedPins};
use bay_state::{Browser, JsNumber};
use indexmap::{IndexMap, IndexSet};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{apply_if_unchanged, extraction, from_val, positions_for};
use crate::host::{Host, on_store};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct PinRecord {
    #[serde(default)]
    g: Option<String>,
    u: String,
    #[serde(default)]
    t: Option<String>,
    #[serde(default)]
    i: Option<String>,
    #[serde(default)]
    ti: String,
    #[serde(default)]
    pos: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    r: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    o: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fo: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct GroupRecord {
    n: String,
    #[serde(default)]
    i: Option<String>,
    #[serde(default)]
    c: Option<String>,
    #[serde(default)]
    pos: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    f: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "::serde_with::rust::double_option"
    )]
    p: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "::serde_with::rust::double_option"
    )]
    b: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    a: Option<JsNumber>,
}

#[derive(Clone, Debug, PartialEq)]
struct Pin {
    id: String,
    record: PinRecord,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Pins {
    loose: Vec<Pin>,
    groups: IndexMap<String, (GroupRecord, Vec<Pin>)>,
    rows: Vec<String>,
}

fn read(b: &Browser, space: &str) -> Pins {
    let mut pins = Pins::default();
    let folder_rec = |id: &str| {
        b.pinned_folders.get(id).map(|f| GroupRecord {
            n: f.name.clone(),
            i: f.icon.clone(),
            c: None,
            pos: String::new(),
            f: Some(true),
            p: Some(f.parent_id.clone()),
            b: Some(f.before_id.clone()),
            a: Some(f.created_at),
        })
    };
    for id in b.list_ids(&b.space_list_key(space)) {
        let Some(t) = b.tabs.get(id).filter(|t| t.space_id == space) else {
            continue;
        };
        let folder = t
            .folder_id
            .as_ref()
            .filter(|f| t.is_row() && b.pinned_folders.contains_key(*f));
        let group = b
            .groups
            .values()
            .rfind(|g| g.pinned && g.space_id == space && g.tab_ids.contains(id));
        let holder = if t.pinned || (t.is_row() && folder.is_none()) {
            None
        } else if let Some(folder) = folder {
            Some((folder.clone(), folder_rec(folder)))
        } else if let Some(g) = group {
            let rec = GroupRecord {
                n: g.name.clone(),
                i: g.icon.clone(),
                c: g.color.clone(),
                pos: String::new(),
                f: None,
                p: None,
                b: None,
                a: None,
            };
            Some((g.id.clone(), Some(rec)))
        } else {
            continue;
        };
        let pinned_url = t.pinned_url.as_ref().filter(|u| !u.is_empty());
        let in_group = holder.is_some() && !t.is_row();
        let pin = Pin {
            id: id.clone(),
            record: PinRecord {
                g: holder.as_ref().map(|(id, _)| id.clone()),
                u: pinned_url.filter(|_| !in_group).unwrap_or(&t.url).clone(),
                t: t.custom_title.clone(),
                i: t.custom_icon.clone(),
                ti: t.title.clone(),
                pos: String::new(),
                r: t.is_row().then_some(true),
                o: None,
                fo: t.favorite_order.filter(|_| t.pinned),
            },
        };
        if t.is_row() {
            pins.rows.push(id.clone());
        }
        match holder {
            Some((id, Some(rec))) => pins
                .groups
                .entry(id)
                .or_insert_with(|| (rec, Vec::new()))
                .1
                .push(pin),
            _ => pins.loose.push(pin),
        }
    }
    for folder in b.pinned_folders.values().filter(|f| f.space_id == space) {
        if let Some(rec) = folder_rec(&folder.id) {
            pins.groups
                .entry(folder.id.clone())
                .or_insert_with(|| (rec, Vec::new()));
        }
    }
    pins
}

fn records(pins: &Pins, base: &dyn Fn(&str) -> Option<Value>) -> IndexMap<String, Value> {
    let known = |id: &str| {
        base(&format!("pin:t:{id}"))
            .as_ref()
            .and_then(from_val::<PinRecord>)
    };
    let row_places: IndexMap<&String, String> = pins
        .rows
        .iter()
        .zip(positions_for(&pins.rows, |id| known(id).and_then(|p| p.o)))
        .collect();
    let mut values = IndexMap::new();
    let place = |values: &mut IndexMap<String, Value>, tabs: &[Pin]| {
        let places = positions_for(tabs, |pin| {
            known(&pin.id)
                .filter(|k| k.g == pin.record.g)
                .map(|k| k.pos)
        });
        for (pin, pos) in tabs.iter().zip(places) {
            let rec = PinRecord {
                pos,
                o: row_places.get(&pin.id).cloned(),
                ..pin.record.clone()
            };
            values.insert(format!("pin:t:{}", pin.id), json!(rec));
        }
    };
    place(&mut values, &pins.loose);
    let group_ids: Vec<&String> = pins.groups.keys().collect();
    let group_places = positions_for(&group_ids, |id| {
        base(&format!("pin:g:{id}"))
            .as_ref()
            .and_then(from_val::<GroupRecord>)
            .map(|g| g.pos)
    });
    for ((id, (group, tabs)), pos) in pins.groups.iter().zip(group_places) {
        values.insert(
            format!("pin:g:{id}"),
            json!(GroupRecord {
                pos,
                ..group.clone()
            }),
        );
        place(&mut values, tabs);
    }
    values
}

fn synced(visible: &IndexMap<String, Value>, changed: &IndexSet<String>) -> SyncedPins {
    let mut out = SyncedPins::default();
    for (key, value) in visible {
        if let Some((id, p)) = key.strip_prefix("pin:t:").zip(from_val::<PinRecord>(value)) {
            out.pins.insert(
                id.to_owned(),
                SyncedPin {
                    group: p.g.filter(|g| !g.is_empty()),
                    url: p.u,
                    custom_title: p.t,
                    custom_icon: p.i,
                    title: p.ti,
                    position: p.pos,
                    row: p.r == Some(true),
                    row_position: p.o,
                    favorite_order: p.fo,
                },
            );
        } else if let Some((id, g)) = key
            .strip_prefix("pin:g:")
            .zip(from_val::<GroupRecord>(value))
        {
            let some = |v: Option<Option<String>>| v.flatten().filter(|s| !s.is_empty());
            out.groups.insert(
                id.to_owned(),
                SyncedPinGroup {
                    name: g.n,
                    icon: g.i,
                    color: g.c,
                    position: g.pos,
                    folder: g.f == Some(true),
                    parent_id: some(g.p),
                    before_id: some(g.b),
                    created_at: g.a.map(|at| at.0),
                },
            );
        }
    }
    for key in changed.iter().filter(|k| !visible.contains_key(*k)) {
        if let Some(id) = key.strip_prefix("pin:t:") {
            out.gone_pins.push(id.to_owned());
        } else if let Some(id) = key.strip_prefix("pin:g:") {
            out.gone_groups.push(id.to_owned());
        }
    }
    out
}

pub struct PinnedAdapter {
    host: Arc<dyn Host>,
    space: String,
    read: Option<Pins>,
}

impl PinnedAdapter {
    pub fn new(host: Arc<dyn Host>, space: &str) -> Self {
        Self {
            host,
            space: space.to_owned(),
            read: None,
        }
    }
}

impl Adapter for PinnedAdapter {
    fn prefix(&self) -> &str {
        "pin:"
    }

    fn extract(&mut self, base: &dyn Fn(&str) -> Option<Value>) -> Option<Extraction> {
        let space = self.space.clone();
        let pins = on_store(&self.host, move |b| read(b, &space))?;
        let values = records(&pins, base);
        self.read = Some(pins);
        Some(extraction(values))
    }

    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        changed: &IndexSet<String>,
        _base: &dyn Fn(&str) -> Option<Value>,
    ) -> bool {
        let synced = synced(visible, changed);
        let (s1, s2) = (self.space.clone(), self.space.clone());
        apply_if_unchanged(
            &self.host,
            self.read.take(),
            move |b| read(b, &s1),
            move |b| b.apply_synced_pins(&s2, &synced),
        )
    }
}
