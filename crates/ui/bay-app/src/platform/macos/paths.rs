//! macOS document identities, kept beside the host that selects them.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

pub(crate) fn document_root(home: Option<&OsStr>, distribution: bool) -> Option<PathBuf> {
    let bundle_id = if distribution {
        "in.krishkalaria.bay"
    } else {
        "in.krishkalaria.bay.gpui"
    };
    Some(
        Path::new(home?)
            .join("Library/Application Support")
            .join(bundle_id),
    )
}

pub(crate) fn development_data_dir(home: Option<&OsStr>) -> Option<PathBuf> {
    Some(document_root(home, false)?.join("Spike"))
}
