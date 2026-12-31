//! The folder the app keeps its documents in, and reading and writing one.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The host's scratch/test data override. macOS keeps documents directly in this folder.
pub const DATA_DIR_ENV: &str = "BAY_DATA_DIR";

#[derive(Debug, thiserror::Error)]
pub enum DocumentError {
    #[error("{name}: {source}")]
    Io {
        name: String,
        #[source]
        source: io::Error,
    },
    #[error("{name} isn't a document this build can read: {source}")]
    Unreadable {
        name: String,
        #[source]
        source: serde_json::Error,
    },
    #[error("{name} is from another version of Bay")]
    OtherVersion { name: String },
    #[error("{0} is not a plain document name")]
    BadName(String),
}

impl DocumentError {
    pub(crate) fn unreadable(name: &str, source: serde_json::Error) -> Self {
        Self::Unreadable {
            name: name.to_owned(),
            source,
        }
    }

    fn io(name: &str, source: io::Error) -> Self {
        Self::Io {
            name: name.to_owned(),
            source,
        }
    }

    /// Whether the document was read and makes no sense to this build. Reading it again won't help, unlike a disk that
    /// refused.
    pub fn is_unusable(&self) -> bool {
        match self {
            Self::Unreadable { .. } | Self::OtherVersion { .. } => true,
            // Not UTF-8.
            Self::Io { source, .. } => source.kind() == io::ErrorKind::InvalidData,
            Self::BadName(_) => false,
        }
    }
}

/// Why a change to a document wasn't saved. Either way the file is as it was.
#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    /// What's there couldn't be read, so nothing is written over it.
    #[error("nothing is saved over a document that can't be read: {0}")]
    Refused(DocumentError),
    #[error(transparent)]
    Failed(DocumentError),
}

/// The document folder named by the host, or its scratch/test override.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataDir {
    root: PathBuf,
}

impl DataDir {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Uses a nonempty scratch document root supplied by the host, otherwise its document root.
    /// Both paths name the document folder itself; no profile, bundle or `BayDocuments` suffix is added.
    /// Returns `None` if neither path is available. This does not read environment or OS settings.
    ///
    /// The macOS host supplies `BAY_DATA_DIR` directly as the scratch document root.
    /// The Windows/Linux Chromium host must supply `bay::DocumentStore::DefaultDirectory()`
    /// after Chromium resolves `chrome::DIR_USER_DATA`, including its existing `BAY_DATA_DIR`
    /// override handling. That already includes `BayDocuments`; do not replace it with the raw
    /// environment value, which names the Chromium user-data folder on those platforms.
    /// Supply `None` if resolution fails, rather than guessing another profile directory.
    pub fn from_host(
        document_root: Option<PathBuf>,
        override_root: Option<PathBuf>,
    ) -> Option<Self> {
        override_root
            .filter(|root| !root.as_os_str().is_empty())
            .or_else(|| document_root.filter(|root| !root.as_os_str().is_empty()))
            .map(Self::new)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// A document's path. Only a plain file name is a document (the shell takes the last path component too).
    pub fn path(&self, name: &str) -> Result<PathBuf, DocumentError> {
        let plain =
            !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', '\0']);
        if plain {
            Ok(self.root.join(name))
        } else {
            Err(DocumentError::BadName(name.to_owned()))
        }
    }

    /// Whether the document file exists, without reading its contents.
    pub fn exists(&self, name: &str) -> bool {
        self.path(name).is_ok_and(|path| path.is_file())
    }

    /// The document's text, or `None` when there is none.
    pub fn read(&self, name: &str) -> Result<Option<String>, DocumentError> {
        let path = self.path(name)?;
        match fs::read_to_string(&path) {
            Ok(text) => Ok(Some(text)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(source) => Err(DocumentError::io(name, source)),
        }
    }

    /// Writes the document whole: a reader never sees half of one.
    pub fn write(&self, name: &str, contents: &str) -> Result<(), DocumentError> {
        let path = self.path(name)?;
        bay_core::disk::replace_file(&path, contents.as_bytes())
            .map_err(|source| DocumentError::io(name, source))
    }

    /// The text of a document that's a JSON object, or `None` when there is none: only a missing one may start empty.
    pub fn read_object(&self, name: &str) -> Result<Option<String>, DocumentError> {
        let text = self.read(name)?;
        if let Some(text) = &text {
            serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(text)
                .map_err(|source| DocumentError::unreadable(name, source))?;
        }
        Ok(text)
    }

    /// Writes what `edit` makes of a JSON object's text now, and returns it.
    pub fn change_object(
        &self,
        name: &str,
        edit: impl FnOnce(Option<&str>) -> String,
    ) -> Result<String, SaveError> {
        let text = self.read_object(name).map_err(SaveError::Refused)?;
        let next = edit(text.as_deref());
        self.write(name, &next).map_err(SaveError::Failed)?;
        Ok(next)
    }

    /// Moves a document this build can't use out of the way, untouched, as `session.unreadable-2026-12-23.json`.
    /// Returns the path it's kept at.
    pub fn set_aside(&self, name: &str, now: f64) -> Result<PathBuf, DocumentError> {
        let path = self.path(name)?;
        let stem = name.strip_suffix(".json").unwrap_or(name);
        let time = bay_core::crashes::chrono_free_iso(now as i64);
        let day = time.split('T').next().unwrap_or_default();
        let mut kept = self.root.join(format!("{stem}.unreadable-{day}.json"));
        let mut copy = 2;
        while kept.exists() {
            kept = self
                .root
                .join(format!("{stem}.unreadable-{day}-{copy}.json"));
            copy += 1;
        }
        fs::rename(&path, &kept).map_err(|source| DocumentError::io(name, source))?;
        Ok(kept)
    }
}
