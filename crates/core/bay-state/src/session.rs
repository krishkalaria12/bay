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
    #[serde(flatten)]
    pub extra: Extra,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            version: SESSION_VERSION,
            spaces: IndexMap::new(),
            space_order: Vec::new(),
            orphaned_profile_data: Vec::new(),
            settings: Map::new(),
            windows: Vec::new(),
            window_order: Vec::new(),
            focused_window_id: None,
            tabs: Vec::new(),
            tab_lists: IndexMap::new(),
            groups: Vec::new(),
            pinned_folders: Vec::new(),
            local_files: Vec::new(),
            splits: Vec::new(),
            closed_tabs: Vec::new(),
            closed_windows: Vec::new(),
            closed_groups: Vec::new(),
            deleted_groups: Vec::new(),
            cleaned_tabs: Vec::new(),
            extra: Extra::new(),
        }
    }
}

impl Session {
    /// The saved session, or `None` when there is none or it is another version (the app then starts afresh). A session
    /// from before spaces had that name (`profiles`) is migrated.
    pub fn load(dir: &DataDir) -> Result<Option<Self>, DocumentError> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_millis() as f64);
        Ok(Self::read(dir, now)?.map(|(session, _)| session))
    }

    /// The saved session and whether it was migrated from before spaces, `now` stamping what the migration makes.
    pub fn read(dir: &DataDir, now: f64) -> Result<Option<(Self, bool)>, DocumentError> {
        let Some(text) = dir.read(SESSION)? else {
            return Ok(None);
        };
        let unreadable = |source| DocumentError::unreadable(SESSION, source);
        // Fast path: deserialize modern sessions directly without an intermediate `serde_json::Value` DOM.
        #[derive(Deserialize)]
        struct Probe {
            version: Option<u64>,
            spaces: Option<serde::de::IgnoredAny>,
            profiles: Option<serde::de::IgnoredAny>,
        }
        let probe: Probe = serde_json::from_str(&text).map_err(unreadable)?;
        if probe.version != Some(u64::from(SESSION_VERSION)) {
            return Ok(None);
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
