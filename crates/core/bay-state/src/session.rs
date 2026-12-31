//! session.json: spaces, windows, tabs and what was closed. Version 2.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::documents::{DataDir, DocumentError};
use crate::model::{
    BrowserWindow, ClosedGroup, ClosedTab, ClosedWindow, Extra, LocalFilePin, PinnedFolder, Space,
    SplitView, Tab, TabGroup,
};

pub const SESSION: &str = "session.json";
pub const SESSION_VERSION: u32 = 2;

/// The saved session. Fields are in the order the app writes them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub version: u32,
    #[serde(default)]
    pub spaces: IndexMap<String, Space>,
    #[serde(default)]
    pub space_order: Vec<String>,
    /// Native profile folders no space owns any more, kept until their data is deleted.
    #[serde(default)]
    pub orphaned_profile_data: Vec<String>,
    /// The app's settings, kept as written until each has a typed home here.
    #[serde(default)]
    pub settings: Map<String, Value>,
    #[serde(default)]
    pub windows: Vec<BrowserWindow>,
    #[serde(default)]
    pub window_order: Vec<String>,
    #[serde(default)]
    pub focused_window_id: Option<String>,
    #[serde(default)]
    pub tabs: Vec<Tab>,
    /// Each list's tab ids, in order ("space:<id>" and the like).
    #[serde(default)]
    pub tab_lists: IndexMap<String, Vec<String>>,
    #[serde(default)]
    pub groups: Vec<TabGroup>,
    #[serde(default)]
    pub pinned_folders: Vec<PinnedFolder>,
    #[serde(default)]
    pub local_files: Vec<LocalFilePin>,
    #[serde(default)]
    pub splits: Vec<SplitView>,
    #[serde(default)]
    pub closed_tabs: Vec<ClosedTab>,
    #[serde(default)]
    pub closed_windows: Vec<ClosedWindow>,
    #[serde(default)]
    pub closed_groups: Vec<ClosedGroup>,
    #[serde(default)]
    pub deleted_groups: Vec<ClosedGroup>,
    #[serde(default)]
    pub cleaned_tabs: Vec<ClosedTab>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_slot: Option<crate::store::ArchiveSlot>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Session {
    /// The saved session, or `None` when there is none. A session from before spaces had that name (`profiles`) is
    /// migrated, `now` (milliseconds since 1970) stamping what the migration makes.
    pub fn load(dir: &DataDir, now: f64) -> Result<Option<Self>, DocumentError> {
        let Some((mut saved, _)) = Self::read(dir, now)? else {
            return Ok(None);
        };
        if saved.archive_slot.is_some() {
            let archive = crate::store::Archive::take(&mut saved, dir);
            archive.load()?;
            saved.cleaned_tabs = archive.to_vec();
        }
        Ok(Some(saved))
    }

    /// The saved session and whether it was migrated from before spaces, `now` stamping what the migration makes.
    pub fn read(dir: &DataDir, now: f64) -> Result<Option<(Self, bool)>, DocumentError> {
        let Some(text) = dir.read(SESSION)? else {
            return Ok(None);
        };
        let unreadable = |source| DocumentError::unreadable(SESSION, source);
        // Single-pass fast path for modern v2 sessions: deserialize directly into `Session`
        // without running a full `Probe` parse first. Fall back to `Probe` / legacy migration
        // only when the document isn't a plain v2 spaces session.
        if let Ok(session) = serde_json::from_str::<Self>(&text)
            && session.version == SESSION_VERSION
        {
            let legacy_profiles =
                session.spaces.is_empty() && session.extra.contains_key("profiles");
            if !legacy_profiles {
                return Ok(Some((session, false)));
            }
        }
        #[derive(Deserialize)]
        struct Probe {
            version: Option<u64>,
            spaces: Option<serde::de::IgnoredAny>,
            profiles: Option<serde::de::IgnoredAny>,
        }
        let probe: Probe = serde_json::from_str(&text).map_err(unreadable)?;
        if probe.version != Some(u64::from(SESSION_VERSION)) {
            return Err(DocumentError::OtherVersion {
                name: SESSION.to_owned(),
            });
        }
        let migrated = probe.spaces.is_none() && probe.profiles.is_some();
        if !migrated {
            return serde_json::from_str::<Self>(&text)
                .map(|s| Some((s, false)))
                .map_err(unreadable);
        }
        let mut value: Value = serde_json::from_str(&text).map_err(unreadable)?;
        crate::migrate::profile_session(&mut value, now);
        serde_json::from_value(value)
            .map(|s| Some((s, true)))
            .map_err(unreadable)
    }

    pub fn to_json(&self) -> Result<String, DocumentError> {
        serde_json::to_string(self).map_err(|source| DocumentError::unreadable(SESSION, source))
    }

    pub fn save(&self, dir: &DataDir) -> Result<(), DocumentError> {
        dir.write(SESSION, &self.to_json()?)
    }
}
