use super::*;
use crate::capabilities::{CapabilityKind, RootAccess, Scope};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::json;

const MAX_FILE: usize = 64 * 1024;
const MAX_PRIVATE: u64 = 4 * 1024 * 1024;
const MAX_FILES: usize = 128;

// Do not accept hidden paths, Windows device names, alternate streams or
// components which Win32 would normalize to another path.
fn allowed(name: &str) -> bool {
    if name.is_empty()
        || name.starts_with('.')
        || name.ends_with([' ', '.'])
        || name.contains([':', '\\'])
        || name.chars().any(char::is_control)
    {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    !matches!(
        lower.as_str(),
        "library"
            | "appdata"
            | "programdata"
            | "windows"
            | "system volume information"
            | "node_modules"
            | "keychains"
            | "launchagents"
            | "launchdaemons"
    ) && !matches!(
        lower.split('.').next().unwrap_or_default().trim(),
        "con" | "prn" | "aux" | "nul" | "conin$" | "conout$"
    ) && !["com", "lpt"].iter().any(|p| {
        lower
            .strip_prefix(p)
            .is_some_and(|s| s.starts_with(|c: char| c.is_numeric()))
    })
}

fn selected(path: &Path, base: &Path) -> Result<Dir> {
    if !path.is_absolute() || !path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(DENIED.into());
    }
    let root = path.canonicalize().map_err(|_| DENIED)?;
    let protected = base
        .parent()
        .ok_or(INVALID)?
        .canonicalize()
        .map_err(|_| DENIED)?;
    let checked = PathBuf::from(root.to_string_lossy().to_lowercase());
    let protected = PathBuf::from(protected.to_string_lossy().to_lowercase());
    const SYSTEM: &[&str] = &[
        "/etc",
        "/private/etc",
        "/dev",
        "/proc",
        "/sys",
        "/usr",
        "/bin",
        "/sbin",
        "/system",
        "/applications",
        "/root",
        "/boot",
        "/run",
        "/private/var/db",
    ];
    let sensitive = checked.iter().any(|c| {
        c.to_str().is_some_and(|s| {
            s.starts_with('.')
                || matches!(
                    s,
                    "library"
                        | "appdata"
                        | "programdata"
                        | "windows"
                        | "program files"
                        | "program files (x86)"
                )
        })
    });
    if checked.starts_with(&protected)
        || protected.starts_with(&checked)
        || root.components().count() < 3
        || SYSTEM.iter().any(|dir| checked.starts_with(dir))
        || sensitive
    {
        return Err(DENIED.into());
    }
    // Re-open the checked absolute name from its volume root, declining a
    // symlink in *any* component swapped in during the check.
    let mut prefix = PathBuf::new();
    let mut components = root.components().peekable();
    while let Some(c) = components.next_if(|c| !matches!(c, std::path::Component::Normal(_))) {
        prefix.push(c);
    }
    let mut dir = Dir::open_ambient_dir(prefix, ambient_authority()).map_err(|_| DENIED)?;
    for part in components {
        dir = dir
            .open_dir_nofollow(part.as_os_str())
            .map_err(|_| DENIED)?;
    }
    Ok(dir)
}

fn check_quota(dir: &Dir, previous: Option<&File>, len: usize) -> Result<()> {
    let mut count = usize::from(previous.is_none());
    let mut total = len as u64;
    for e in dir.entries().map_err(|_| IO_ERROR)? {
        let entry = e.map_err(|_| IO_ERROR)?;
        count += 1;
        if count > MAX_FILES {
            return Err(QUOTA.into());
        }
        let m = dir
            .symlink_metadata(entry.file_name())
            .map_err(|_| IO_ERROR)?;
        if !m.is_file() {
            return Err(DENIED.into());
        }
        total = total.saturating_add(m.len());
    }
    if let Some(file) = previous {
        total = total.saturating_sub(file.metadata().map_err(|_| IO_ERROR)?.len());
    }
    if total > MAX_PRIVATE {
        return Err(QUOTA.into());
    }
    Ok(())
}

impl Disk {
    /// Only a successful native directory picker may supply this path. Handles
    /// survive renames, never persist and are scoped to this plugin instance.
    pub fn grant(&self, name: &str, path: PathBuf) -> Result<()> {
        if name.is_empty() || name.len() > 100 || matches!(name, "private" | "profile") {
            return Err(INVALID.into());
        }
        self.insert_grant(name, selected(&path, &self.base)?)
    }

    /// Scratch sessions never use an ambient picker path.
    pub fn grant_scratch(&self, name: &str) -> Result<()> {
        if name.is_empty() || name.len() > 100 || matches!(name, "private" | "profile") {
            return Err(INVALID.into());
        }
        let _lock = TRANSACTION.lock().map_err(|_| IO_ERROR)?;
        self.active()?;
        let dir = child(&self.data(false)?, &digest(name))?;
        self.insert_grant(name, dir)
    }

    fn insert_grant(&self, name: &str, dir: Dir) -> Result<()> {
        let mut grants = self.grants.lock().map_err(|_| IO_ERROR)?;
        self.active()?;
        if grants.len() >= 16 && !grants.contains_key(name) {
            return Err(QUOTA.into());
        }
        grants.insert(name.to_owned(), dir);
        Ok(())
    }

    pub(super) fn files(&self, manifest: &Manifest, method: &str, args: &Value) -> Result<Value> {
        let root = args["root"].as_str().ok_or(INVALID)?;
        let access = match method {
            "files.read" => RootAccess::Read,
            "files.write" => RootAccess::Write,
            "files.watch" => RootAccess::Watch,
            _ => return Err(INVALID.into()),
        };
        if !manifest.capabilities.iter().flatten().any(|c| {
            c.kind == CapabilityKind::Files
                && matches!(&c.scope, Scope::Root{name, access:a} if name == root && *a == access)
        }) {
            return Err(DENIED.into());
        }
        let path = args["path"].as_str().ok_or(INVALID)?;
        if !crate::manifest::valid_path(path)
            || path.split('/').count() > 8
            || !path.split('/').all(allowed)
        {
            return Err(DENIED.into());
        }
        let private = matches!(root, "private" | "profile");
        let mut dir = if private {
            // Private roots are flat so the file count also bounds enumeration.
            if path.contains('/') {
                return Err(DENIED.into());
            }
            child(&self.data(root == "profile")?, "files")?
        } else {
            self.grants
                .lock()
                .map_err(|_| IO_ERROR)?
                .get(root)
                .ok_or(DENIED)?
                .try_clone()
                .map_err(|_| IO_ERROR)?
        };
        let mut parts = path.split('/');
        let name = parts.next_back().ok_or(INVALID)?;
        for part in parts {
            dir = dir.open_dir_nofollow(part).map_err(|_| DENIED)?;
        }
        let file = plain(&dir, name)?;
        match access {
            RootAccess::Read => Ok(STANDARD
                .encode(read(file.ok_or("File not found")?, MAX_FILE)?)
                .into()),
            RootAccess::Write => {
                let bytes = STANDARD
                    .decode(args["data"].as_str().ok_or(INVALID)?)
                    .map_err(|_| INVALID)?;
                if bytes.len() > MAX_FILE {
                    return Err(QUOTA.into());
                }
                if private {
                    check_quota(&dir, file.as_ref(), bytes.len())?;
                }
                drop(file);
                self.replace(&dir, name, &bytes)?;
                Ok(true.into())
            }
            RootAccess::Watch => {
                // A cursor observes metadata only. A watch grant never exposes
                // file contents, and no idle task survives plugin shutdown.
                let cursor = if let Some(f) = file {
                    let m = f.metadata().map_err(|_| IO_ERROR)?;
                    digest(&format!(
                        "{}:{}:{:?}",
                        m.ino(),
                        m.len(),
                        m.modified().map_err(|_| IO_ERROR)?
                    ))
                } else {
                    "absent".to_owned()
                };
                let changed = args["cursor"].as_str().is_some_and(|old| old != cursor);
                Ok(json!({"changed":changed,"cursor":cursor}))
            }
        }
    }
}
