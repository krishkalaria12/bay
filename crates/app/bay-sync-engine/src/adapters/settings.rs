//! The settings that follow the person (adapters.ts settingsAdapter), one record a setting.

use std::sync::Arc;

use bay_core::sync::scope::{Adapter, Extraction};
use indexmap::{IndexMap, IndexSet};
use serde_json::{Value, json};

use crate::host::{Host, on_store};

const PREFIX: &str = "set:";

pub const SYNCED_SETTINGS: [&str; 45] = [
    "warnBeforeQuitting",
    "warnBeforeClosingWindow",
    "searchEngine",
    "searchShortcutMode",
    "customSearchUrl",
    "customSearchEngines",
    "searchSuggestions",
    "calculatorEnabled",
    "commandBarPreference",
    "tabLayout",
    "hideToolbarWhileScrolling",
    "newTabPosition",
    "warnBeforeClosingLastTab",
    "warnBeforeMovingTabsToSpace",
    "tabReorderHaptics",
    "extendWebsiteColor",
    "cmdClickCreatesTabGroup",
    "optShiftClickOpensInGroup",
    "autoGroupMeetingTabs",
    "tidyTabTitles",
    "tidyTabs",
    "cleanUpInactiveTabsAfterHours",
    "awakeSites",
    "tidyDownloads",
    "mutedSites",
    "autoPictureInPicture",
    "noAutoPictureInPictureSites",
    "previewFolders",
    "previewGmail",
    "previewGithub",
    "showFullUrl",
    "bookmarksBar",
    "appearance",
    "density",
    "addressBar",
    "sidebarPosition",
    "shortcuts",
    // Engine choice: only a Mac reads these; Windows and Linux keep every page in Chromium.
    "engineMode",
    "defaultEngine",
    "siteEngines",
    "streamingInWebKit",
    "protectedVideoFallback",
    "engineSwitchKeepsPage",
    "engineSwitchCarriesSignIns",
    "webKitFraudWarnings",
];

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

/// Whether a record's value is one the setting can hold: a list read as a switch would stick.
fn accepts(name: &str, value: &Value) -> bool {
    match name {
        "awakeSites" => value.is_array(),
        "density" => matches!(value.as_str(), Some("comfortable" | "compact")),
        "searchShortcutMode" => matches!(value.as_str(), Some("arc" | "duckduckgo")),
        "calculatorEnabled" | "tidyDownloads" | "tidyTabs" => value.is_boolean(),
        _ => true,
    }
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
                (SYNCED_SETTINGS.contains(&name) && accepts(name, value))
                    .then(|| (name.to_owned(), value.clone()))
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
