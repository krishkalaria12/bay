//! Checked reads and atomic exports. Failed disk work must not become a sync baseline.

use std::{io, path::Path};

use bay_runtime::sharing::folders::{
    DirectoryLink, FolderStatus, Known, Link, LinkFormat, WriteFile, link_text, parse_link,
    valid_file_name,
};
use bay_state::DataDir;

pub(super) fn write_files(path: &Path, files: &[WriteFile], format: LinkFormat) -> io::Result<()> {
    if !path.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Shared folder is missing",
        ));
    }
    let dir = DataDir::new(path);
    for file in files {
        if !valid_file_name(&file.name) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid shared link name",
            ));
        }
        let link = Link {
            url: file.url.clone(),
            title: file.title.clone(),
        };
        dir.write(&file.name, &link_text(&link, format))
            .map_err(io::Error::other)?;
    }
    Ok(())
}

const MAX_FILE: u64 = 64 * 1024;
const MAX_ENTRIES: usize = 2000;

/// The directory's link files, read as SharedFolderFiles.read does: regular files with a link's name, small enough;
/// a binary .webloc (what Finder writes) through plutil as XML.
pub(super) fn read_dir(path: &str, known: &Known) -> Result<Vec<DirectoryLink>, FolderStatus> {
    let dir = Path::new(path);
    if !dir.is_dir() {
        return Err(FolderStatus::Missing);
    }
    let entries = std::fs::read_dir(dir).map_err(|_| FolderStatus::Inaccessible)?;
    let mut links = Vec::new();
    for (index, entry) in entries.enumerate() {
        if index >= MAX_ENTRIES {
            return Err(FolderStatus::Inaccessible);
        }
        let entry = entry.map_err(|_| FolderStatus::Inaccessible)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !valid_file_name(&name) {
            continue;
        }
        let meta =
            std::fs::symlink_metadata(entry.path()).map_err(|_| FolderStatus::Inaccessible)?;
        if !meta.is_file() || meta.len() > MAX_FILE {
            if known.contains_key(&name) {
                return Err(FolderStatus::Inaccessible);
            }
            continue;
        }
        let bytes = std::fs::read(entry.path()).map_err(|_| FolderStatus::Inaccessible)?;
        let text = if bytes.starts_with(b"bplist") {
            std::process::Command::new("/usr/bin/plutil")
                .args(["-convert", "xml1", "-o", "-", "--"])
                .arg(entry.path())
                .output()
                .ok()
                .filter(|o| o.status.success())
                .and_then(|o| String::from_utf8(o.stdout).ok())
        } else {
            String::from_utf8(bytes).ok()
        };
        if let Some(link) = text.and_then(|t| parse_link(&name, &t)) {
            links.push(DirectoryLink {
                name,
                url: link.url,
                title: link.title,
            });
        } else if known.contains_key(&name) {
            return Err(FolderStatus::Inaccessible);
        }
    }
    Ok(links)
}
