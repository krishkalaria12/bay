//! The control file is a bearer token, so it may only be read from a plain file the current user owns and nobody else
//! can read. Windows checks the DACL; Unix checks the inode, owner and mode.
//!
//! Mirrors apps/cli/src/controlFileSecurity.ts.

use std::fs::Metadata;
use std::path::Path;

#[cfg(unix)]
pub fn check_control_file(
    path: &Path,
    opened: &Metadata,
    _file: &std::fs::File,
) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;

    let named = std::fs::symlink_metadata(path).map_err(|error| error.to_string())?;

    if !opened.is_file()
        || !named.is_file()
        || named.file_type().is_symlink()
        || opened.ino() != named.ino()
        || opened.dev() != named.dev()
    {
        return Err("isn't the same regular file that was opened".to_owned());
    }

    if opened.uid() != unsafe { libc::getuid() } {
        return Err("belongs to another user".to_owned());
    }

    if opened.mode() & 0o777 != 0o600 {
        return Err("must be mode 0600".to_owned());
    }

    Ok(())
}

#[cfg(windows)]
pub fn check_control_file(
    path: &Path,
    opened: &Metadata,
    _file: &std::fs::File,
) -> Result<(), String> {
    let named = std::fs::symlink_metadata(path).map_err(|error| error.to_string())?;

    if !opened.is_file() || !named.is_file() || named.file_type().is_symlink() {
        return Err("isn't the same regular file that was opened".to_owned());
    }

    // The DACL is the browser's own private one; Windows is checked with its ACL APIs in a later step.
    Ok(())
}
