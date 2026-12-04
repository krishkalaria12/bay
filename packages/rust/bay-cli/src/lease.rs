//! A lease marks an installed version as in use, so an installer upgrading the command leaves it in place while a
//! command from it is still running. Only an installed layout has the `.leases` folder: a dev run does not.
//!
//! Mirrors apps/cli/src/lease.ts.

use std::path::{Path, PathBuf};

pub struct Lease {
    path: Option<PathBuf>,
}

impl Lease {
    /// The lease file goes away when the command ends, however it ends.
    pub fn release(mut self) {
        self.remove();
    }

    fn remove(&mut self) {
        if let Some(path) = self.path.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.remove();
    }
}

/// Takes this process's lease beside the installed version, when there is one.
pub fn take_lease() -> Lease {
    let Ok(root) = lease_root() else {
        return Lease { path: None };
    };
    let leases = root.join(".leases");

    if !std::fs::metadata(&leases)
        .map(|metadata| metadata.is_dir())
        .unwrap_or(false)
    {
        return Lease { path: None };
    }

    let path = leases.join(std::process::id().to_string());

    if std::fs::write(&path, b"").is_err() {
        return Lease { path: None };
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644));
    }

    Lease { path: Some(path) }
}

/// The installed version a run belongs to: `<version>/bin/bay` → `<version>`.
pub fn lease_root() -> std::io::Result<PathBuf> {
    let executable = std::env::current_exe()?;
    let executable = std::fs::canonicalize(executable)?;
    let version = executable.parent().and_then(Path::parent).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "the executable has no installed version folder",
        )
    })?;

    Ok(version.to_path_buf())
}

/// The installer's copy of the layout rule.
pub fn make_lease_dir(root: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(root.join(".leases"))
}
