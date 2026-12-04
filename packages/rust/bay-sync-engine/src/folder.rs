//! The sync folder: which one sync uses unless the person picks another, and what the pane says of one
//! (SyncModule.swift folderInfo, SyncVault.swift SyncFolder).

use std::path::{Path, PathBuf};

use bay_core::sync::bytes::is_tag;

/// Where sync's folders are on this Mac.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folders {
    /// The folder unless the person picks another.
    pub default: PathBuf,
    pub icloud_drive: PathBuf,
    /// A test's folder stands in for iCloud Drive's.
    pub test: bool,
    /// Folders in iCloud Drive are refused: an app that checks drive must not reach the person's own chain.
    pub forbid_icloud: bool,
}

/// What the pane shows of a folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FolderInfo {
    pub path: String,
    pub is_default: bool,
    pub icloud_available: bool,
    pub exists: bool,
    pub has_sync_data: bool,
}

impl Folders {
    /// The process's: "Bay Sync" in iCloud Drive, in a test instance's data folder, or `BAY_SYNC_DEFAULT_FOLDER`.
    pub fn for_process() -> Self {
        let var = |name: &str| {
            std::env::var_os(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        Self::new(
            &var("HOME").unwrap_or_default(),
            var("BAY_DATA_DIR").as_deref(),
            var("BAY_SYNC_DEFAULT_FOLDER"),
            var("BAY_BACKGROUND").is_some(),
        )
    }

    pub fn new(home: &Path, data: Option<&Path>, test: Option<PathBuf>, background: bool) -> Self {
        let icloud_drive = home.join("Library/Mobile Documents/com~apple~CloudDocs");
        Self {
            default: test
                .clone()
                .unwrap_or_else(|| data.unwrap_or(&icloud_drive).join("Bay Sync")),
            test: test.is_some(),
            forbid_icloud: background || data.is_some(),
            icloud_drive,
        }
    }

    /// Whether sync may use the folder at all.
    pub fn allows(&self, folder: &Path) -> bool {
        !self.forbid_icloud
            || !(folder.starts_with(&self.icloud_drive)
                || folder
                    .canonicalize()
                    .is_ok_and(|real| real.starts_with(&self.icloud_drive)))
    }

    /// What the folder at `path` is (the default one when there's none picked).
    pub fn info(&self, path: Option<&str>) -> FolderInfo {
        let folder = path.map_or_else(|| self.default.clone(), PathBuf::from);
        let exists = folder.is_dir();
        FolderInfo {
            path: folder.to_string_lossy().into_owned(),
            is_default: folder == self.default,
            icloud_available: self.test || self.icloud_drive.is_dir(),
            exists,
            has_sync_data: exists && has_sync_data(&folder),
        }
    }
}

/// Whether a chain (anyone's) is in the folder.
pub fn has_sync_data(folder: &Path) -> bool {
    std::fs::read_dir(folder).is_ok_and(|entries| {
        entries
            .flatten()
            .any(|entry| entry.file_name().to_str().is_some_and(is_tag))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_folder_follows_the_environment() {
        let home = Path::new("/Users/ada");
        let icloud = "/Users/ada/Library/Mobile Documents/com~apple~CloudDocs";
        let usual = Folders::new(home, None, None, false);
        assert_eq!(usual.default, Path::new(icloud).join("Bay Sync"));
        assert!(usual.allows(&usual.default));
        let scratch = Folders::new(home, Some(Path::new("/d")), None, true);
        assert_eq!(scratch.default, Path::new("/d/Bay Sync"));
        assert!(scratch.allows(&scratch.default));
        assert!(
            !scratch.allows(&usual.default),
            "a check never reaches iCloud Drive"
        );
        let test = Folders::new(home, Some(Path::new("/d")), Some("/t".into()), true);
        assert_eq!(test.default, Path::new("/t"));
        assert!(test.info(None).icloud_available);
    }

    #[test]
    fn a_folder_with_a_chain_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let folders = Folders::new(dir.path(), Some(dir.path()), None, true);
        assert!(!folders.info(None).exists);
        let chain = folders.default.join("abcdefghijklmnopqrstuvwxyz");
        std::fs::create_dir_all(&folders.default).unwrap();
        assert!(!folders.info(None).has_sync_data);
        std::fs::create_dir_all(&chain).unwrap();
        let info = folders.info(None);
        assert!(info.exists && info.has_sync_data && info.is_default);
    }
}
