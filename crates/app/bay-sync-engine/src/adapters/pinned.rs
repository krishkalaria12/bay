//! A space's pinned tabs, folders and groups (adapters.ts pinnedAdapter). A folder's record reads as a flat pinned group
//! on older devices; what makes it a folder is optional beside that.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use bay_core::sync::order::assign_positions;
use bay_core::sync::scope::{Adapter, BaseToken, Extraction, PublishPlan};
use bay_state::store::{SyncedPin, SyncedPinGroup, SyncedPins};
use bay_state::{Browser, JsNumber};
use indexmap::{IndexMap, IndexSet};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::valid_position;
use crate::host::{Host, on_store};

/// A pinned tab: its group or folder, address, the person's title and icon, the page's title, and its place; a row's
/// place among all rows too.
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

/// A pinned group, or (`f`) a folder with its parent, the sibling it sits before, and when it was made.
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

fn pin_of(value: &Value) -> Option<PinRecord> {
    PinRecord::deserialize(value).ok()
}

fn group_of(value: &Value) -> Option<GroupRecord> {
    GroupRecord::deserialize(value).ok()
}

/// A pinned tab as the store has it, its place left to work out.
#[derive(Clone, Debug, PartialEq)]
struct Pin {
    id: String,
    record: PinRecord,
}

/// The space's pins in its list's order: the loose ones, then each group or folder with its own.
#[derive(Clone, Debug, Default, PartialEq)]
struct Pins {
    loose: Vec<Pin>,
    groups: IndexMap<String, (GroupRecord, Vec<Pin>)>,
    /// Every row of the Pinned section, in order.
    rows: Vec<String>,
}

fn read(b: &Browser, space: &str) -> Pins {
    let mut pins = Pins::default();
    let folder_record = |id: &str| {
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
    // Map each tab id to the last pinned group in this space holding it (matches `groups.values().rfind`).
    let mut tab_group: HashMap<&str, &bay_state::model::TabGroup> = HashMap::new();
    for g in b.groups.values() {
        if g.pinned && g.space_id == space {
            for tab_id in &g.tab_ids {
                tab_group.insert(tab_id.as_str(), g);
            }
        }
    }
    for id in b.list_ids(&b.space_list_key(space)) {
        let Some(t) = b.tabs.get(id).filter(|t| t.space_id == space) else {
            continue;
        };
        let folder = t
            .folder_id
            .as_ref()
            .filter(|f| t.is_row() && b.pinned_folders.contains_key(*f));
        let (holder_id, holder_folder, holder_group) =
            if t.pinned || (t.is_row() && folder.is_none()) {
                (None, None, None)
            } else if let Some(folder) = folder {
                (Some(folder), Some(folder), None)
            } else if let Some(g) = tab_group.get(id.as_str()).copied() {
                (Some(&g.id), None, Some(g))
            } else {
                continue;
            };
        let pinned_url = t.pinned_url.as_ref().filter(|url| !url.is_empty());
        let in_group = holder_id.is_some() && !t.is_row();
        let pin = Pin {
            id: id.clone(),
            record: PinRecord {
                g: holder_id.cloned(),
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
        if let Some(folder) = holder_folder {
            if let Some(entry) = pins.groups.get_mut(folder) {
                entry.1.push(pin);
            } else if let Some(record) = folder_record(folder) {
                pins.groups.insert(folder.clone(), (record, vec![pin]));
            } else {
                pins.loose.push(pin);
            }
        } else if let Some(g) = holder_group {
            if let Some(entry) = pins.groups.get_mut(&g.id) {
                entry.1.push(pin);
            } else {
                let record = GroupRecord {
                    n: g.name.clone(),
                    i: g.icon.clone(),
                    c: g.color.clone(),
                    pos: String::new(),
                    f: None,
                    p: None,
                    b: None,
                    a: None,
                };
                pins.groups.insert(g.id.clone(), (record, vec![pin]));
            }
        } else {
            pins.loose.push(pin);
        }
    }
    for folder in b.pinned_folders.values().filter(|f| f.space_id == space) {
        if !pins.groups.contains_key(&folder.id)
            && let Some(record) = folder_record(&folder.id)
        {
            pins.groups.insert(folder.id.clone(), (record, Vec::new()));
        }
    }
    pins
}

fn records(pins: &Pins, base: &dyn Fn(&str) -> Option<Value>) -> IndexMap<String, Value> {
    let known = |id: &str| base(&format!("pin:t:{id}")).as_ref().and_then(pin_of);
    let fine = |position: Option<String>| position.filter(|p| valid_position(p));
    let rows: Vec<Option<String>> = pins
        .rows
        .iter()
        .map(|id| fine(known(id).and_then(|pin| pin.o)))
        .collect();
    let row_places: IndexMap<&String, String> =
        pins.rows.iter().zip(assign_positions(&rows)).collect();
    let mut values = IndexMap::new();
    let place = |values: &mut IndexMap<String, Value>, tabs: &[Pin]| {
        let places: Vec<Option<String>> = tabs
            .iter()
            .map(|pin| {
                let known = known(&pin.id);
                let group = known.as_ref().and_then(|known| known.g.clone());
                fine(
                    known
                        .map(|known| known.pos)
                        .filter(|_| group == pin.record.g),
                )
            })
            .collect();
        for (pin, pos) in tabs.iter().zip(assign_positions(&places)) {
            let record = PinRecord {
                pos,
                o: row_places.get(&pin.id).cloned(),
                ..pin.record.clone()
            };
            values.insert(format!("pin:t:{}", pin.id), json!(record));
        }
    };
    place(&mut values, &pins.loose);
    let groups: Vec<Option<String>> = pins
        .groups
        .keys()
        .map(|id| {
            fine(
                base(&format!("pin:g:{id}"))
                    .as_ref()
                    .and_then(group_of)
                    .map(|g| g.pos),
            )
        })
        .collect();
    for ((id, (group, tabs)), pos) in pins.groups.iter().zip(assign_positions(&groups)) {
        let record = GroupRecord {
            pos,
            ..group.clone()
        };
        values.insert(format!("pin:g:{id}"), json!(record));
        place(&mut values, tabs);
    }
    values
}

fn synced(visible: &IndexMap<String, Value>, changed: &IndexSet<String>) -> SyncedPins {
    let mut synced = SyncedPins::default();
    for (key, value) in visible {
        if let Some((id, pin)) = key.strip_prefix("pin:t:").zip(pin_of(value)) {
            let pin = SyncedPin {
                group: pin.g.filter(|g| !g.is_empty()),
                url: pin.u,
                custom_title: pin.t,
                custom_icon: pin.i,
                title: pin.ti,
                position: pin.pos,
                row: pin.r == Some(true),
                row_position: pin.o,
                favorite_order: pin.fo,
            };
            synced.pins.insert(id.to_owned(), pin);
        } else if let Some((id, group)) = key.strip_prefix("pin:g:").zip(group_of(value)) {
            let some = |id: Option<Option<String>>| id.flatten().filter(|id| !id.is_empty());
            let group = SyncedPinGroup {
                name: group.n,
                icon: group.i,
                color: group.c,
                position: group.pos,
                folder: group.f == Some(true),
                parent_id: some(group.p),
                before_id: some(group.b),
                created_at: group.a.map(|at| at.0),
            };
            synced.groups.insert(id.to_owned(), group);
        }
    }
    for key in changed.iter().filter(|key| !visible.contains_key(*key)) {
        if let Some(id) = key.strip_prefix("pin:t:") {
            synced.gone_pins.push(id.to_owned());
        } else if let Some(id) = key.strip_prefix("pin:g:") {
            synced.gone_groups.push(id.to_owned());
        }
    }
    synced
}

/// Persistent cache across sync cycles for one space's pinned tabs/folders/groups.
#[derive(Default)]
pub struct PinnedSyncState {
    last_synced: Option<(Pins, BaseToken)>,
}

pub struct PinnedAdapter {
    host: Arc<dyn Host>,
    space: String,
    read: Option<Pins>,
    pending: Option<Pins>,
    state: Arc<Mutex<PinnedSyncState>>,
}

impl PinnedAdapter {
    pub fn new(host: Arc<dyn Host>, space: &str) -> Self {
        Self::with_state(
            host,
            space,
            Arc::new(Mutex::new(PinnedSyncState::default())),
        )
    }

    pub fn with_state(
        host: Arc<dyn Host>,
        space: &str,
        state: Arc<Mutex<PinnedSyncState>>,
    ) -> Self {
        Self {
            host,
            space: space.to_owned(),
            read: None,
            pending: None,
            state,
        }
    }
}

impl Adapter for PinnedAdapter {
    fn prefix(&self) -> &str {
        "pin:"
    }

    fn plan_publish(&mut self, base: &IndexMap<String, String>, token: BaseToken) -> PublishPlan {
        let space = self.space.clone();
        let Some(pins) = on_store(&self.host, move |b| read(b, &space)) else {
            return PublishPlan::Skip;
        };
        {
            let cached = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some((last_pins, last_token)) = &cached.last_synced
                && *last_token == token
                && *last_pins == pins
            {
                self.read = Some(pins);
                return PublishPlan::Skip;
            }
        }
        let values = records(&pins, &|key| {
            base.get(key).and_then(|raw| serde_json::from_str(raw).ok())
        });
        self.pending = Some(pins.clone());
        self.read = Some(pins);
        PublishPlan::Full(Extraction {
            values,
            ignore: None,
        })
    }

    fn on_base_synced(&mut self, token: BaseToken) {
        if let Some(pins) = self.pending.take() {
            self.state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .last_synced = Some((pins, token));
        }
    }

    fn extract(&mut self, base: &dyn Fn(&str) -> Option<Value>) -> Option<Extraction> {
        let space = self.space.clone();
        let pins = on_store(&self.host, move |b| read(b, &space))?;
        let values = records(&pins, base);
        self.read = Some(pins);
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
        let synced = synced(visible, changed);
        let (space, pins) = (self.space.clone(), self.read.take());
        on_store(&self.host, move |b| {
            pins.is_some_and(|pins| pins == read(b, &space)) && b.apply_synced_pins(&space, &synced)
        })
        .unwrap_or(false)
    }
}
