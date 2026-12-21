//! This device on the chain (adapters.ts deviceAdapter, deviceTabsAdapter): its name, and each space's open tabs.

use std::sync::Arc;

use bay_core::sync::scope::{Adapter, Extraction};
use bay_state::Browser;
use bay_state::store::shown_in_history;
use indexmap::{IndexMap, IndexSet};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::host::{Host, on_store};

const MAX_DEVICE_TABS: usize = 30;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct DeviceRecord {
    #[serde(default)]
    pub n: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct TabEntry {
    #[serde(default)]
    pub u: String,
    #[serde(default)]
    pub t: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct TabsRecord {
    #[serde(default)]
    pub n: String,
    #[serde(default)]
    pub tabs: Vec<TabEntry>,
}

/// One record of this device's own: every other device's under the prefix is left alone.
fn own(key: String, value: Option<Value>) -> Extraction {
    let mine = key.clone();
    Extraction {
        values: value.map(|v| (key, v)).into_iter().collect(),
        ignore: Some(Box::new(move |other, _| other != mine)),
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
        let rec = (!self.retired).then(|| {
            json!(DeviceRecord {
                n: self.host.device_name()
            })
        });
        Some(own(format!("dev:{}", self.device), rec))
    }

    fn apply(
        &mut self,
        _: &IndexMap<String, Value>,
        _: &IndexSet<String>,
        _: &dyn Fn(&str) -> Option<Value>,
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

/// The space's open tabs, the last shown first.
pub fn device_tabs(b: &Browser, space: &str) -> Vec<Value> {
    let mut open: Vec<_> = b
        .tabs
        .values()
        .filter(|t| {
            t.space_id == space
                && !t.pinned
                && !t.is_unloaded()
                && t.peek_of.as_ref().is_none_or(String::is_empty)
                && shown_in_history(&t.url)
                && !b.windows.get(&t.window_id).is_some_and(|w| w.incognito)
        })
        .collect();
    open.sort_by(|a, b| b.last_active_at.0.total_cmp(&a.last_active_at.0));
    open.into_iter()
        .take(MAX_DEVICE_TABS)
        .map(|t| {
            let title = t
                .custom_title
                .as_ref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&t.title);
            json!(TabEntry {
                u: t.url.clone(),
                t: title.clone()
            })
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
        let tabs = on_store(&self.host, move |b| device_tabs(b, &space))?;
        Some(own(
            key,
            Some(json!({ "n": self.host.device_name(), "tabs": tabs })),
        ))
    }

    fn apply(
        &mut self,
        _: &IndexMap<String, Value>,
        _: &IndexSet<String>,
        _: &dyn Fn(&str) -> Option<Value>,
    ) -> bool {
        true
    }
}
