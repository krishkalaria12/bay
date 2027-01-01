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
    Arc, Mutex, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard, Weak,
    atomic::{AtomicBool, Ordering},
};

type Result<T> = std::result::Result<T, String>;
const IO_ERROR: &str = "Plugin storage is unavailable or full";
const INVALID: &str = "Invalid plugin storage request";
const DENIED: &str = "File access denied";
const QUOTA: &str = "Plugin storage limit exceeded";

// Lock ordering everywhere: MAINTENANCE -> SCOPES -> ScopeState -> Disk::grants.
// Normal plugin disk operations take a shared read lock on MAINTENANCE plus
// their per-(base, plugin, scope) ScopeState mutex so independent plugins
// never block each other. Rare uninstall/purge_profile take an exclusive write
// lock on MAINTENANCE to invalidate caches and release open directory handles
// before removing directories.
static MAINTENANCE: RwLock<()> = RwLock::new(());

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ScopeKey {
    base: PathBuf,
    plugin: String,
    scope: String,
}

#[derive(Default)]
struct ScopeState {
    dir: Option<Dir>,
    store: Option<store::CachedEntry>,
}

static SCOPES: Mutex<BTreeMap<ScopeKey, Weak<Mutex<ScopeState>>>> = Mutex::new(BTreeMap::new());

fn read_maintenance() -> RwLockReadGuard<'static, ()> {
    MAINTENANCE.read().unwrap_or_else(PoisonError::into_inner)
}

fn write_maintenance() -> RwLockWriteGuard<'static, ()> {
    MAINTENANCE.write().unwrap_or_else(PoisonError::into_inner)
}

fn scope_slot(base: &Path, plugin_digest: &str, scope: &str) -> Arc<Mutex<ScopeState>> {
    let key = ScopeKey {
        base: base.to_path_buf(),
        plugin: plugin_digest.to_owned(),
        scope: scope.to_owned(),
    };
    let mut map = lock(&SCOPES);
    if let Some(existing) = map.get(&key).and_then(Weak::upgrade) {
        return existing;
    }
    map.retain(|_, weak| weak.strong_count() > 0);
    let slot = Arc::new(Mutex::new(ScopeState::default()));
    map.insert(key, Arc::downgrade(&slot));
    slot
}

/// Must be called while holding `write_maintenance()`.
fn invalidate_scopes(mut predicate: impl FnMut(&ScopeKey) -> bool) {
    let mut map = lock(&SCOPES);
    map.retain(|key, weak| {
        let Some(slot) = weak.upgrade() else {
            return false;
        };
        if predicate(key) {
            let mut state = lock(&slot);
            state.dir = None;
            state.store = None;
        }
        true
    });
}

pub struct Disk {
    base: PathBuf,
    plugin: String,
    plugin_digest: String,
    profile_digest: Option<String>,
    global_slot: Arc<Mutex<ScopeState>>,
    profile_slot: Option<Arc<Mutex<ScopeState>>>,
    grants: Mutex<BTreeMap<String, Dir>>,
    stopped: AtomicBool,
}

impl Disk {
    pub fn new(base: PathBuf, plugin: &str, profile: &str) -> Self {
        let plugin_digest = digest(plugin);
        let profile_digest = (!profile.is_empty()).then(|| digest(profile));
        let global_slot = scope_slot(&base, &plugin_digest, "global");
        let profile_slot = profile_digest
            .as_deref()
            .map(|pd| scope_slot(&base, &plugin_digest, pd));
        Self {
            base,
            plugin: plugin.to_owned(),
            plugin_digest,
            profile_digest,
            global_slot,
            profile_slot,
            grants: Mutex::default(),
            stopped: AtomicBool::new(false),
        }
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        // Release open directory handles immediately so uninstall can delete plugin
        // storage on Windows without hitting sharing violations.
        lock(&self.grants).clear();
        lock(&self.global_slot).dir = None;
        if let Some(slot) = &self.profile_slot {
            lock(slot).dir = None;
        }
    }

    fn active(&self) -> Result<()> {
        if self.stopped.load(Ordering::Acquire) {
            return Err("Plugin stopped".into());
        }
        Ok(())
    }

    fn data(&self, profile: bool) -> Result<Dir> {
        let plugin = child(&base_dir(&self.base)?, &self.plugin_digest)?;
        if profile {
            let Some(profile_digest) = self.profile_digest.as_deref() else {
                return Err(DENIED.into());
            };
            child(&plugin, profile_digest)
        } else {
            child(&plugin, "global")
        }
    }

    fn cached_dir<'a>(&self, state: &'a mut ScopeState, profile: bool) -> Result<&'a Dir> {
        if state.dir.is_none() {
            state.dir = Some(self.data(profile)?);
        }
        state.dir.as_ref().ok_or_else(|| IO_ERROR.to_owned())
    }

    pub fn call(&self, manifest: &Manifest, method: &str, args: Value) -> Result<Value> {
        if manifest.manifest_version != 2 || manifest.id != self.plugin || !args.is_object() {
            return Err(INVALID.into());
        }
        // A picked folder may be a remote mount. Never hold the private
        // database lock while waiting for an unrelated external filesystem.
        if method.starts_with("files.") {
            let root = args["root"].as_str();
            if matches!(root, Some("private" | "profile")) {
                let _maintenance = read_maintenance();
                let profile = root == Some("profile");
                let slot = if profile {
                    self.active()?;
                    self.profile_slot.as_ref().ok_or(DENIED)?
                } else {
                    &self.global_slot
                };
                let _state = lock(slot);
                self.active()?;
                return self.files(manifest, method, &args);
            }
            self.active()?;
            return self.files(manifest, method, &args);
        }
        let profile = match args.get("scope") {
            None => false,
            Some(v) if v == "plugin" => false,
            Some(v) if v == "profile" => true,
            _ => return Err(INVALID.into()),
        };
        let _maintenance = read_maintenance();
        self.active()?;
        let slot = if profile {
            self.profile_slot.as_ref().ok_or(DENIED)?
        } else {
            &self.global_slot
        };
        let mut state = lock(slot);
        self.active()?;
        self.storage(&mut state, profile, method, &args)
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
    let _maintenance = write_maintenance();
    let plugin_digest = digest(plugin);
    invalidate_scopes(|key| key.plugin == plugin_digest);
    remove(&base_dir(base)?, &plugin_digest)
}

pub fn purge_profile(base: &Path, profile: &str) -> Result<()> {
    let _maintenance = write_maintenance();
    let name = digest(profile);
    invalidate_scopes(|key| key.scope == name);
    let dir = base_dir(base)?;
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
