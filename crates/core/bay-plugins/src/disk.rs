//! Local v2 storage. The only ambient paths come from the host. Plugin paths are
//! resolved one component at a time relative to open directory handles.
mod files;
mod store;

use crate::{lock, manifest::Manifest};
use cap_fs_ext::{DirExt, FollowSymlinks, MetadataExt, OpenOptions, OpenOptionsFollowExt};
use cap_tempfile::{
    TempFile, ambient_authority,
    cap_std::fs::{Dir, File},
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

type Result<T> = std::result::Result<T, String>;
const IO_ERROR: &str = "Plugin storage is unavailable or full";
const INVALID: &str = "Invalid plugin storage request";
const DENIED: &str = "File access denied";
const QUOTA: &str = "Plugin storage limit exceeded";

// Serialize read-modify-write and cleanup even across overlapping generations.
// Only acquired by the host's background disk tasks. Never wait on a plugin.
// Files are replaced whole, so a panic leaves nothing half done for the next holder.
static TRANSACTION: Mutex<()> = Mutex::new(());

pub struct Disk {
    base: PathBuf,
    plugin: String,
    profile: String,
    grants: Mutex<BTreeMap<String, Dir>>,
    stopped: AtomicBool,
}

impl Disk {
    pub fn new(base: PathBuf, plugin: &str, profile: &str) -> Self {
        Self {
            base,
            plugin: plugin.to_owned(),
            profile: profile.to_owned(),
            grants: Mutex::default(),
            stopped: AtomicBool::new(false),
        }
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        // Release open directory handles immediately so uninstall can delete plugin
        // storage on Windows without hitting sharing violations.
        lock(&self.grants).clear();
    }

    fn active(&self) -> Result<()> {
        if self.stopped.load(Ordering::Acquire) {
            return Err("Plugin stopped".into());
        }
        Ok(())
    }

    fn data(&self, profile: bool) -> Result<Dir> {
        let plugin = child(&base_dir(&self.base)?, &digest(&self.plugin))?;
        if profile {
            if self.profile.is_empty() {
                return Err(DENIED.into());
            }
            child(&plugin, &digest(&self.profile))
        } else {
            child(&plugin, "global")
        }
    }

    pub fn call(&self, manifest: &Manifest, method: &str, args: Value) -> Result<Value> {
        if manifest.manifest_version != 2 || manifest.id != self.plugin || !args.is_object() {
            return Err(INVALID.into());
        }
        // A picked folder may be a remote mount. Never hold the private
        // database lock while waiting for an unrelated external filesystem.
        let files = method.starts_with("files.");
        let private = !files || matches!(args["root"].as_str(), Some("private" | "profile"));
        let _lock = private.then(|| lock(&TRANSACTION));
        self.active()?;
        if files {
            return self.files(manifest, method, &args);
        }
        let profile = match args.get("scope") {
            None => false,
            Some(v) if v == "plugin" => false,
            Some(v) if v == "profile" => true,
            _ => return Err(INVALID.into()),
        };
        self.storage(&self.data(profile)?, method, &args)
    }

    // Build the entire replacement before renaming. A failed write (including
    // ENOSPC at sync) leaves the original file, schema and rollback point intact.
    fn replace(&self, dir: &Dir, name: &str, bytes: &[u8]) -> Result<()> {
        self.commit(dir, name, |tmp| tmp.write_all(bytes))
    }

    fn commit(
        &self,
        dir: &Dir,
        name: &str,
        write: impl FnOnce(&mut TempFile<'_>) -> io::Result<()>,
    ) -> Result<()> {
        let mut tmp = TempFile::new(dir).map_err(|_| IO_ERROR)?;
        #[cfg(unix)]
        {
            use cap_tempfile::cap_std::fs::{Permissions, PermissionsExt};
            tmp.as_file()
                .set_permissions(Permissions::from_mode(0o600))
                .map_err(|_| IO_ERROR)?;
        }
        write(&mut tmp).map_err(|_| IO_ERROR)?;
        tmp.as_file().sync_all().map_err(|_| IO_ERROR)?;
        self.active()?;
        tmp.replace(name).map_err(|_| IO_ERROR.to_owned())
    }
}

fn digest(id: &str) -> String {
    hex::encode(Sha256::digest(id.as_bytes()))
}

fn base_dir(base: &Path) -> Result<Dir> {
    let parent = Dir::open_ambient_dir(base.parent().ok_or(INVALID)?, ambient_authority())
        .map_err(|_| IO_ERROR)?;
    child(
        &parent,
        base.file_name().and_then(|s| s.to_str()).ok_or(INVALID)?,
    )
}

fn child(parent: &Dir, name: &str) -> Result<Dir> {
    match parent.create_dir(name) {
        Err(err) if err.kind() != ErrorKind::AlreadyExists => return Err(IO_ERROR.into()),
        _ => {}
    }
    parent
        .open_dir_nofollow(name)
        .map_err(|_| IO_ERROR.to_owned())
}

/// The caller supplies a single filename in a directory it has already opened.
pub(crate) fn plain(dir: &Dir, name: &str) -> Result<Option<File>> {
    match dir.symlink_metadata(name) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Ok(m) if m.is_file() => (),
        _ => return Err(DENIED.into()),
    }
    let mut opts = OpenOptions::new();
    opts.read(true).follow(FollowSymlinks::No);
    #[cfg(unix)]
    {
        use cap_fs_ext::OpenOptionsExt;
        opts.custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY);
    }
    let file = dir.open_with(name, &opts).map_err(|_| DENIED)?;
    let meta = file.metadata().map_err(|_| IO_ERROR)?;
    if !meta.is_file() || meta.nlink() != 1 {
        return Err(DENIED.into());
    }
    Ok(Some(file))
}

fn read(file: File, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| IO_ERROR)?;
    if bytes.len() > limit {
        return Err(QUOTA.into());
    }
    Ok(bytes)
}

fn remove(dir: &Dir, name: &str) -> Result<()> {
    match dir.remove_dir_all(name) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(IO_ERROR.into()),
        _ => Ok(()),
    }
}

pub fn uninstall(base: &Path, plugin: &str) -> Result<()> {
    let _lock = lock(&TRANSACTION);
    remove(&base_dir(base)?, &digest(plugin))
}

pub fn purge_profile(base: &Path, profile: &str) -> Result<()> {
    let _lock = lock(&TRANSACTION);
    let dir = base_dir(base)?;
    let name = digest(profile);
    for entry in dir.entries().map_err(|_| IO_ERROR)? {
        let plugin = entry.map_err(|_| IO_ERROR)?.file_name();
        if plugin
            .to_str()
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        {
            remove(&dir.open_dir_nofollow(plugin).map_err(|_| IO_ERROR)?, &name)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
