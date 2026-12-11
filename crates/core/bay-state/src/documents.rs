//! The folder the app keeps its documents in, and reading and writing one, as the React Native app's shell does
//! (packages/desktop/macos/ShellModule.swift: documentURL, write).

use std::fs::{self, File};
use std::io::{self, Write};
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

    /// The document's text, or `None` when there is none.
    pub fn read(&self, name: &str) -> Result<Option<String>, DocumentError> {
        let path = self.path(name)?;
        match fs::read_to_string(&path) {
            Ok(text) => Ok(Some(text)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(source) => Err(DocumentError::Io {
                name: name.to_owned(),
                source,
            }),
        }
    }

    /// Writes the document whole: into a file beside it, then moved over it, so a reader never sees half of one.
    pub fn write(&self, name: &str, contents: &str) -> Result<(), DocumentError> {
        let path = self.path(name)?;
        let io_error = |source| DocumentError::Io {
            name: name.to_owned(),
            source,
        };
        fs::create_dir_all(&self.root).map_err(io_error)?;
        let staging = self
            .root
            .join(format!(".{name}.{}.tmp", std::process::id()));
        let written = File::create(&staging).and_then(|mut file| {
            file.write_all(contents.as_bytes())?;
            file.sync_all()
        });
        if let Err(source) = written.and_then(|()| fs::rename(&staging, &path)) {
            let _ = fs::remove_file(&staging);
            return Err(io_error(source));
        }
        Ok(())
    }
}
