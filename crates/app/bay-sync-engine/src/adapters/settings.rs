//! The settings that follow the person (adapters.ts settingsAdapter), one record a setting.

use std::sync::Arc;

use bay_core::sync::scope::{Adapter, Extraction};
use indexmap::{IndexMap, IndexSet};
use serde_json::{Value, json};

use crate::host::{Host, on_store};

const PREFIX: &str = "set:";

pub use bay_state::store::SYNCED_SETTINGS;
use bay_state::store::Settings;

pub struct SettingsAdapter {
    host: Arc<dyn Host>,
    /// The settings as last read.
    read: Option<IndexMap<String, Value>>,
}

impl SettingsAdapter {
    pub fn new(host: Arc<dyn Host>) -> Self {
        Self { host, read: None }
    }
}

fn decode_synced(name: &str, value: &Value) -> Option<Value> {
    let setting = Settings::descriptor(name)?;
    setting.synced.then_some(())?;
    setting.decode(value)
}

impl Adapter for SettingsAdapter {
    fn prefix(&self) -> &str {
        PREFIX
    }

    fn adopt_remote_on_join(&self) -> bool {
        true
    }

    fn extract(&mut self, _base: &dyn Fn(&str) -> Option<Value>) -> Option<Extraction> {
        let settings: IndexMap<String, Value> = on_store(&self.host, |b| {
            SYNCED_SETTINGS
                .iter()
                .map(|name| {
                    let value = b.settings.value(name).cloned().unwrap_or_default();
                    ((*name).to_owned(), value)
                })
                .collect()
        })?;
        let values = settings
            .iter()
            .map(|(name, value)| (format!("{PREFIX}{name}"), json!({ "v": value })))
            .collect();
        self.read = Some(settings);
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
        let patch: Vec<(String, Value)> = changed
            .iter()
            .filter_map(|key| {
                let name = key.strip_prefix(PREFIX)?;
                let value = visible.get(key)?.get("v")?;
                Some((name.to_owned(), decode_synced(name, value)?))
            })
            .collect();
        if patch.is_empty() {
            return true;
        }
        let read = self.read.clone();
        on_store(&self.host, move |b| {
            let edited = patch.iter().any(|(name, _)| {
                read.as_ref().is_some_and(|read| {
                    read.get(name) != Some(b.settings.value(name).unwrap_or(&Value::Null))
                })
            });
            if !edited {
                b.update_settings(patch);
            }
            !edited
        })
        .unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_valid_managed_sync_records_are_applied() {
        assert_eq!(
            decode_synced("warnBeforeQuitting", &json!(false)),
            Some(json!(false))
        );
        assert_eq!(
            decode_synced("cleanUpInactiveTabsAfterHours", &Value::Null),
            Some(Value::Null)
        );
        assert_eq!(
            decode_synced("siteEngines", &json!({"www.example.com":"webkit"})),
            Some(json!({"example.com":"webkit"}))
        );
        for (key, value) in [
            ("warnBeforeQuitting", json!("true")),
            ("siteEngines", json!({"example.com":42})),
            ("cleanUpInactiveTabsAfterHours", json!(-2)),
            ("scrollPictureInPicture", json!(true)),
            ("rightDragNavigation", json!(true)),
            ("unknown", json!(true)),
        ] {
            assert_eq!(decode_synced(key, &value), None, "{key}");
        }
    }
}
