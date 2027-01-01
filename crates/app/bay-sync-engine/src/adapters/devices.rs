//! This device on the chain (adapters.ts deviceAdapter, deviceTabsAdapter): its name, and each space's open tabs, for
//! the other devices to show. A device reads the others' records from the chain and puts none in its store.

use std::collections::HashSet;
use std::sync::Arc;

use bay_core::sync::canon::canonical;
use bay_core::sync::scope::{Adapter, BaseToken, Extraction, PublishPlan};
use bay_state::Browser;
use bay_state::store::is_incognito_space;
use indexmap::{IndexMap, IndexSet};
use serde_json::{Value, json};

use crate::host::{Host, on_store};

/// Open tabs a device shows the others.
const MAX_DEVICE_TABS: usize = 30;

/// One record of this device's own: every other device's under the prefix is left alone.
fn own(key: String, value: Option<Value>) -> Extraction {
    let mine = key.clone();
    Extraction {
        values: value.map(|value| (key, value)).into_iter().collect(),
        ignore: Some(Box::new(move |other, _| other != mine)),
    }
}

fn plan_device(
    base: &IndexMap<String, String>,
    key: String,
    retired: bool,
    live: impl FnOnce() -> Option<Value>,
) -> PublishPlan {
    if retired {
        return if base.contains_key(&key) {
            PublishPlan::Delta {
                upserts: IndexMap::new(),
                removals: vec![key],
            }
        } else {
            PublishPlan::Skip
        };
    }
    let Some(value) = live() else {
        return PublishPlan::Skip;
    };
    if base.get(&key).is_some_and(|raw| *raw == canonical(&value)) {
        return PublishPlan::Skip;
    }
    PublishPlan::Delta {
        upserts: IndexMap::from([(key, value)]),
        removals: Vec::new(),
    }
}

/// The device's name; `retired`, it goes.
pub struct DeviceAdapter {
    pub host: Arc<dyn Host>,
    pub device: String,
    pub retired: bool,
}

impl Adapter for DeviceAdapter {
    fn prefix(&self) -> &str {
        "dev:"
    }

    fn extract(&mut self, _base: &dyn Fn(&str) -> Option<Value>) -> Option<Extraction> {
        let name = (!self.retired).then(|| json!({ "n": self.host.device_name() }));
        Some(own(format!("dev:{}", self.device), name))
    }

    fn plan_publish(&mut self, base: &IndexMap<String, String>, _token: BaseToken) -> PublishPlan {
        let key = format!("dev:{}", self.device);
        plan_device(base, key, self.retired, || {
            Some(json!({ "n": self.host.device_name() }))
        })
    }

    fn apply(
        &mut self,
        _visible: &IndexMap<String, Value>,
        _changed: &IndexSet<String>,
        _base: &dyn Fn(&str) -> Option<Value>,
    ) -> bool {
        true
    }
}

/// A space's open tabs on this device; `retired`, they go.
pub struct DeviceTabsAdapter {
    pub host: Arc<dyn Host>,
    pub space: String,
    pub device: String,
    pub retired: bool,
}

/// The space's open tabs, the last shown first. Pinned tabs sync as pinned tabs; closed windows' tabs and
/// peeks aren't open, one still waiting to load is, and a private window's tabs are never told.
pub fn device_tabs(b: &Browser, space: &str, host: &dyn Host) -> Vec<Value> {
    if is_incognito_space(space) {
        return Vec::new();
    }
    let pinned_group_tabs: HashSet<&str> = b
        .groups
        .values()
        .filter(|g| g.pinned)
        .flat_map(|g| g.tab_ids.iter().map(String::as_str))
        .collect();
    let mut open: Vec<&bay_state::model::Tab> = b
        .tabs
        .values()
        .filter(|t| {
            t.space_id == space
                && !t.pinned
                && !(t.is_unloaded()
                    && (t.window_id.is_empty()
                        || t.pinned_page()
                        || pinned_group_tabs.contains(t.id.as_str())))
                && t.peek_of.as_ref().is_none_or(String::is_empty)
                && bay_core::input::address::is_web_url(&t.url)
                && !b.windows.get(&t.window_id).is_some_and(|w| w.incognito)
        })
        .collect();
    open.sort_by(|a, b| b.last_active_at.0.total_cmp(&a.last_active_at.0));
    open.into_iter()
        .take(MAX_DEVICE_TABS)
        .map(|t| {
            let title = t.custom_title.as_ref().filter(|title| !title.is_empty());
            bay_core::sync::tab_search::tab_record(
                &t.url,
                title.unwrap_or(&t.title),
                t.last_active_at.0 as i64,
                host.reading_percent(&t.id, &t.url),
            )
        })
        .collect()
}

impl Adapter for DeviceTabsAdapter {
    fn prefix(&self) -> &str {
        "tabs:"
    }

    fn extract(&mut self, _base: &dyn Fn(&str) -> Option<Value>) -> Option<Extraction> {
        let key = format!("tabs:{}", self.device);
        if self.retired {
            return Some(own(key, None));
        }
        let space = self.space.clone();
        let host = self.host.clone();
        let tabs = on_store(&self.host, move |b| device_tabs(b, &space, host.as_ref()))?;
        Some(own(
            key,
            Some(json!({ "n": self.host.device_name(), "tabs": tabs })),
        ))
    }

    fn plan_publish(&mut self, base: &IndexMap<String, String>, _token: BaseToken) -> PublishPlan {
        let key = format!("tabs:{}", self.device);
        plan_device(base, key, self.retired, || {
            let space = self.space.clone();
            let host = self.host.clone();
            let tabs = on_store(&self.host, move |b| device_tabs(b, &space, host.as_ref()))?;
            Some(json!({ "n": self.host.device_name(), "tabs": tabs }))
        })
    }

    fn apply(
        &mut self,
        _visible: &IndexMap<String, Value>,
        _changed: &IndexSet<String>,
        _base: &dyn Fn(&str) -> Option<Value>,
    ) -> bool {
        true
    }
}
