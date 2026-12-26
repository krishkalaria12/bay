//! Files pinned from Finder (sync/localFiles.ts): their paths and names. A path describes a pin and grants no access on
//! another device.

use std::sync::{Arc, Mutex, PoisonError};

use bay_core::sync::order::assign_positions;
use bay_core::sync::scope::{Adapter, BaseToken, Extraction, PublishPlan};
use bay_state::model::LocalFilePin;
use bay_state::store::{is_incognito_space, normalize_local_files};
use bay_state::{Browser, JsNumber};
use indexmap::{IndexMap, IndexSet};
use serde_json::{Value, json};

use super::{text, valid_position};
use crate::host::{Host, on_store};

const PREFIX: &str = "file:";

/// Persistent cache across sync cycles for one space's pinned local files.
#[derive(Default)]
pub struct LocalFilesSyncState {
    last_synced: Option<(Vec<LocalFilePin>, BaseToken)>,
}

pub struct LocalFilesAdapter {
    host: Arc<dyn Host>,
    space: String,
    read: Option<Vec<LocalFilePin>>,
    pending: Option<Vec<LocalFilePin>>,
    state: Arc<Mutex<LocalFilesSyncState>>,
}

impl LocalFilesAdapter {
    pub fn new(host: Arc<dyn Host>, space: &str) -> Self {
        Self::with_state(
            host,
            space,
            Arc::new(Mutex::new(LocalFilesSyncState::default())),
        )
    }

    pub fn with_state(
        host: Arc<dyn Host>,
        space: &str,
        state: Arc<Mutex<LocalFilesSyncState>>,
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

/// The space's pins in order; None for a space that's gone or private.
fn pins_of(b: &Browser, space: &str) -> Option<Vec<LocalFilePin>> {
    if !b.spaces.contains_key(space) || is_incognito_space(space) {
        return None;
    }
    let pins = normalize_local_files(b.local_files.values(), Some(&b.spaces));
    let mut pins: Vec<LocalFilePin> = pins.into_values().filter(|p| p.space_id == space).collect();
    pins.sort_by(|a, b| {
        a.order
            .0
            .total_cmp(&b.order.0)
            .then_with(|| a.id.cmp(&b.id))
    });
    Some(pins)
}

/// The pin a record describes, as this device would keep it.
fn pin_of(b: &Browser, space: &str, id: &str, value: &Value) -> Option<LocalFilePin> {
    let old = b.local_files.get(id);
    if id.is_empty() || old.is_some_and(|pin| pin.space_id != space) {
        return None;
    }
    let pin = LocalFilePin {
        id: id.to_owned(),
        space_id: space.to_owned(),
        path: text(value, "p")?,
        name: text(value, "n")?,
        kind: text(value, "k")?,
        created_at: JsNumber(value.get("a").and_then(Value::as_f64).unwrap_or(0.)),
        order: JsNumber(0.),
        expanded: old.is_some_and(|pin| pin.expanded),
        extra: Default::default(),
    };
    normalize_local_files([&pin], Some(&b.spaces)).shift_remove(id)
}

impl Adapter for LocalFilesAdapter {
    fn prefix(&self) -> &str {
        PREFIX
    }

    fn plan_publish(&mut self, base: &IndexMap<String, String>, token: BaseToken) -> PublishPlan {
        let space = self.space.clone();
        let Some(pins) = on_store(&self.host, move |b| pins_of(b, &space)).flatten() else {
            self.read = None;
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
        let known: Vec<Option<String>> = pins
            .iter()
            .map(|pin| {
                let raw = base.get(&format!("{PREFIX}{}", pin.id))?;
                let val: Value = serde_json::from_str(raw).ok()?;
                text(&val, "pos").filter(|p| valid_position(p))
            })
            .collect();
        let values = pins
            .iter()
            .zip(assign_positions(&known))
            .map(|(pin, pos)| {
                let record = json!({
                    "p": pin.path, "n": pin.name, "k": pin.kind, "a": pin.created_at, "pos": pos
                });
                (format!("{PREFIX}{}", pin.id), record)
            })
            .collect();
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
        self.read = on_store(&self.host, move |b| pins_of(b, &space))?;
        let pins = self.read.as_ref()?;
        let known: Vec<Option<String>> = pins
            .iter()
            .map(|pin| text(&base(&format!("{PREFIX}{}", pin.id))?, "pos"))
            .map(|position| position.filter(|p| valid_position(p)))
            .collect();
        let values = pins
            .iter()
            .zip(assign_positions(&known))
            .map(|(pin, pos)| {
                let record = json!({
                    "p": pin.path, "n": pin.name, "k": pin.kind, "a": pin.created_at, "pos": pos
                });
                (format!("{PREFIX}{}", pin.id), record)
            })
            .collect();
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
        let (space, read) = (self.space.clone(), self.read.take());
        let gone: Vec<String> = changed
            .iter()
            .filter(|key| !visible.contains_key(*key))
            .filter_map(|key| key.strip_prefix(PREFIX).map(str::to_owned))
            .collect();
        let visible = visible.clone();
        on_store(&self.host, move |b| {
            if read.is_none() || pins_of(b, &space) != read {
                return false;
            }
            let mut incoming: Vec<(String, LocalFilePin)> = visible
                .iter()
                .filter_map(|(key, value)| {
                    let position = text(value, "pos").filter(|p| valid_position(p))?;
                    let pin = pin_of(b, &space, key.strip_prefix(PREFIX)?, value)?;
                    Some((position, pin))
                })
                .collect();
            incoming.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.id.cmp(&b.1.id)));
            // A malformed record erases no pin: only a removed one does.
            for id in gone {
                if b.local_files
                    .get(&id)
                    .is_some_and(|pin| pin.space_id == space)
                {
                    b.local_files.shift_remove(&id);
                }
            }
            for (order, (_, pin)) in incoming.into_iter().enumerate() {
                let order = JsNumber(order as f64);
                b.local_files
                    .insert(pin.id.clone(), LocalFilePin { order, ..pin });
            }
            true
        })
        .unwrap_or(false)
    }
}
