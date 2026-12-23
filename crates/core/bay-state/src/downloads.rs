//! downloads.json: the Downloads list.
//! Version 2. Each download is typed, the fields it doesn't model carried through.

use serde::{Deserialize, Serialize};

use crate::documents::{DataDir, DocumentError};
use crate::model::{Download, Extra};

pub const DOWNLOADS: &str = "downloads.json";
pub const DOWNLOADS_VERSION: u32 = 2;

/// A download taken off the list, which the engine may still have a record of.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemovedDownload {
    pub id: String,
    /// The engine profile with the record.
    pub profile: String,
    /// When it left the list, or this launch began.
    #[serde(skip)]
    pub at: f64,
    /// The engine was asked to erase the record since then.
    #[serde(skip)]
    pub asked: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Downloads {
    pub version: u32,
    #[serde(default)]
    pub downloads: Vec<Download>,
    /// Taken off the list, until the engine has no record of them either.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<RemovedDownload>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Downloads {
    /// The saved downloads, or `None` when there are none.
    pub fn load(dir: &DataDir) -> Result<Option<Self>, DocumentError> {
        let Some(text) = dir.read(DOWNLOADS)? else {
            return Ok(None);
        };
        let downloads: Self = serde_json::from_str(&text)
            .map_err(|source| DocumentError::unreadable(DOWNLOADS, source))?;
        if downloads.version != DOWNLOADS_VERSION {
            return Err(DocumentError::OtherVersion {
                name: DOWNLOADS.to_owned(),
            });
        }
        Ok(Some(downloads))
    }

    pub fn to_json(&self) -> Result<String, DocumentError> {
        serde_json::to_string(self).map_err(|source| DocumentError::unreadable(DOWNLOADS, source))
    }

    pub fn save(&self, dir: &DataDir) -> Result<(), DocumentError> {
        dir.write(DOWNLOADS, &self.to_json()?)
    }
}
