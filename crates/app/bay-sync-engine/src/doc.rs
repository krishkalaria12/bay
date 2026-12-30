//! What sync keeps on this device beside its sealed state: sync.json (sync/engine.ts SyncDoc), with fields a newer build
//! added kept as they are.

use std::collections::HashSet;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const SYNC_DOC: &str = "sync.json";
#[cfg(test)]
pub use bay_core::sync::scope::local::STATE_FILE;
pub const JOURNAL_FILE: &str = "sync-journal.nns";
pub const APP_SCOPE: &str = "app";

/// What syncs, each on its own (DATA_TYPES).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataTypes {
    pub bookmarks: bool,
    pub history: bool,
    pub tabs: bool,
    pub pinned: bool,
    pub passwords: bool,
    pub settings: bool,
}

impl Default for DataTypes {
    fn default() -> Self {
        Self {
            bookmarks: true,
            history: true,
            tabs: true,
            pinned: true,
            passwords: true,
            settings: true,
        }
    }
}

impl DataTypes {
    fn slot(&mut self, kind: &str) -> Option<&mut bool> {
        Some(match kind {
            "bookmarks" => &mut self.bookmarks,
            "history" => &mut self.history,
            "tabs" => &mut self.tabs,
            "pinned" => &mut self.pinned,
            "passwords" => &mut self.passwords,
            "settings" => &mut self.settings,
            _ => return None,
        })
    }

    pub fn get(&self, kind: &str) -> bool {
        self.clone().slot(kind).is_some_and(|on| *on)
    }

    pub fn set(&mut self, kind: &str, on: bool) {
        if let Some(slot) = self.slot(kind) {
            *slot = on;
        }
    }
}

/// A space's profile on the chain, and whether it syncs here; `retire` takes this device's records out first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileLink {
    pub sync_id: String,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retire: Option<bool>,
}

/// Each scope's files seen both in the folder and on the relay (mirror.rs).
pub type MirrorState = IndexMap<String, Vec<String>>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncDoc {
    pub v: u8,
    pub enabled: bool,
    #[serde(default)]
    pub folder: Option<String>,
    #[serde(default)]
    pub device_id: Option<String>,
    #[serde(default)]
    pub clock: Option<String>,
    #[serde(default)]
    pub types: DataTypes,
    #[serde(default)]
    pub profiles: IndexMap<String, ProfileLink>,
    #[serde(default)]
    pub last_synced_at: Option<i64>,
    #[serde(default)]
    pub setup_at: Option<i64>,
    #[serde(default)]
    pub joining: bool,
    /// Syncing goes through Bay's relay too, for phones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror: Option<MirrorState>,
    /// Immutable folder files refused by the relay. Never infer deletion from their absence.
    #[serde(default, skip_serializing_if = "MirrorState::is_empty")]
    pub mirror_deferred: MirrorState,
    /// The last batch of each scope known to be in the folder, kept beside the sealed state so a crash can't reuse one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seqs: Option<IndexMap<String, i64>>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for SyncDoc {
    fn default() -> Self {
        Self {
            v: 1,
            enabled: false,
            folder: None,
            device_id: None,
            clock: None,
            types: DataTypes::default(),
            profiles: IndexMap::new(),
            last_synced_at: None,
            setup_at: None,
            joining: false,
            relay: None,
            mirror: None,
            mirror_deferred: MirrorState::new(),
            seqs: None,
            extra: Map::new(),
        }
    }
}

impl SyncDoc {
    /// The document as saved. An empty file holds no settings (one turned up on a Windows install): sync is off.
    pub fn parse(json: Option<&str>) -> Result<Self, String> {
        let Some(json) = json.filter(|json| !json.is_empty()) else {
            return Ok(Self::default());
        };
        let mut doc: Self = serde_json::from_str(json).map_err(|error| error.to_string())?;
        // The scopes were here once; they're sealed in their own file.
        doc.extra.shift_remove("scopes");
        let seqs_fine = doc.seqs.iter().flatten().all(|(_, seq)| *seq >= 0);
        if doc.v != 1
            || !seqs_fine
            || (doc.enabled && (doc.folder.is_none() || doc.device_id.is_none()))
        {
            return Err("Invalid sync metadata".into());
        }
        Ok(doc)
    }

    /// The document with sync off: only the folder and what would sync stay.
    pub fn turned_off(&self) -> Self {
        Self {
            folder: self.folder.clone(),
            types: self.types.clone(),
            ..Self::default()
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// The chain's profile ids taken here.
    pub fn linked(&self) -> HashSet<String> {
        self.profiles.values().map(|l| l.sync_id.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_of_a_newer_build_stay_and_old_scopes_go() {
        let json = r#"{"v":1,"enabled":false,"scopes":{},"later":{"a":1}}"#;
        let doc = SyncDoc::parse(Some(json)).unwrap();
        assert!(doc.to_json().contains(r#""later":{"a":1}"#));
        assert!(!doc.to_json().contains("scopes"));
    }

    #[test]
    fn an_empty_file_is_sync_off_and_a_broken_one_is_refused() {
        assert_eq!(SyncDoc::parse(None), Ok(SyncDoc::default()));
        assert_eq!(SyncDoc::parse(Some("")), Ok(SyncDoc::default()));
        for broken in [
            "{broken",
            "null",
            "[]",
            "{}",
            r#"{"v":1,"enabled":true,"types":null}"#,
            r#"{"v":1,"enabled":true}"#,
            r#"{"v":2,"enabled":false}"#,
            r#"{"v":1,"enabled":false,"seqs":{"app":-1}}"#,
        ] {
            assert!(SyncDoc::parse(Some(broken)).is_err(), "{broken}");
        }
    }

    #[test]
    fn seeded_sync_documents_preserve_unknown_fields_and_reject_invalid_metadata() {
        const SEED: u64 = 0xd0c0_2026_1208;
        let mut state = SEED;
        for case in 0..64 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let seq = (state & i64::MAX as u64) as i64;
            let value = serde_json::json!({
                "v": 1, "enabled": true, "folder": format!("/sync/{case}"), "deviceId": format!("device-{case}"),
                "seqs": {"app": seq}, "futureField": {"nested": [case, seq]}, "scopes": {"retired": true}
            });
            let doc = SyncDoc::parse(Some(&value.to_string())).unwrap();
            assert_eq!(
                doc.extra.get("futureField"),
                value.get("futureField"),
                "seed={SEED:#x} case={case}"
            );
            assert!(
                !doc.extra.contains_key("scopes"),
                "seed={SEED:#x} case={case}"
            );
            assert_eq!(
                SyncDoc::parse(Some(&doc.to_json())).unwrap(),
                doc,
                "seed={SEED:#x} case={case}"
            );
            for invalid in [
                serde_json::json!({"v": 2 + case, "enabled": false}),
                serde_json::json!({"v": 1, "enabled": false, "seqs": {"app": -1 - seq}}),
                serde_json::json!({"v": 1, "enabled": true, "folder": null, "deviceId": "dev"}),
                serde_json::json!({"v": 1, "enabled": true, "folder": "/sync", "deviceId": null}),
            ] {
                assert!(
                    SyncDoc::parse(Some(&invalid.to_string())).is_err(),
                    "seed={SEED:#x} case={case} invalid={invalid}"
                );
            }
        }
    }
}
