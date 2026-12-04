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
        let home = home.canonicalize().unwrap_or_else(|_| home.to_owned());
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
        if !self.forbid_icloud {
            return true;
        }
        if folder.starts_with(&self.icloud_drive) {
            return false;
        }
        resolved_location(folder).is_some_and(|resolved| !resolved.starts_with(&self.icloud_drive))
    }

    /// What the folder at `path` is (the default one when there's none picked).
    pub fn info(&self, path: Option<&str>) -> FolderInfo {
        let folder = path.map_or_else(|| self.default.clone(), PathBuf::from);
        let allowed = self.allows(&folder);
        let exists = allowed && folder.is_dir();
        FolderInfo {
            path: folder.to_string_lossy().into_owned(),
            is_default: folder == self.default,
            icloud_available: self.test || !self.forbid_icloud && self.icloud_drive.is_dir(),
            exists,
            has_sync_data: exists && has_sync_data(&folder),
        }
    }
}

/// Resolves existing ancestors before adding a not-yet-created suffix, including paths under a symlink.
fn resolved_location(path: &Path) -> Option<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(path)
    };
    let mut candidate = absolute.as_path();
    let mut suffix = Vec::new();
    loop {
        if let Ok(mut real) = candidate.canonicalize() {
            for component in suffix.into_iter().rev() {
                if component == ".." {
                    real.pop();
                } else if component != "." {
                    real.push(component);
                }
            }
            return Some(real);
        }
        suffix.push(candidate.file_name()?.to_owned());
        candidate = candidate.parent()?;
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

    #[cfg(unix)]
    #[test]
    fn a_missing_folder_under_a_symlink_into_icloud_is_refused() {
        let home = tempfile::tempdir().unwrap();
        let folders = Folders::new(home.path(), Some(home.path()), None, true);
        std::fs::create_dir_all(&folders.icloud_drive).unwrap();
        let alias = home.path().join("alias");
        std::os::unix::fs::symlink(&folders.icloud_drive, &alias).unwrap();
        let missing = alias.join("not-created");
        assert!(!folders.allows(&missing));
        let info = folders.info(missing.to_str());
        assert!(!info.exists && !info.has_sync_data && !info.icloud_available);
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
