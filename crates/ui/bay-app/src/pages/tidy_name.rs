//! Tidy Name (lib/tidyDownloads.ts tidyRename): a finished download renamed to the local cleaner's name, beside it,
//! with the app's record following the file.

use bay_core::tidy_downloads::TidyName;
use bay_state::model::Download;
use gpui::{App, Entity};

use crate::app::{Shell, update_store};

/// The name Tidy Name offers `d`, if any.
pub fn suggestion(shell: &Entity<Shell>, d: &Download, cx: &App) -> Option<TidyName> {
    bay_runtime::tidy::tidy_suggestion(&shell.read(cx).store, d)
}

/// Renames the download's file to `name` (" (1)" if taken) and records where it went; the new path, or None when
/// the file couldn't take the name.
pub fn rename(shell: &Entity<Shell>, d: &Download, name: &str, cx: &mut App) -> Option<String> {
    let from = std::path::Path::new(&d.path);
    if !from.is_file() {
        return None;
    }
    let to = bay_runtime::tidy::rename_target(from, name, |p| p.exists())?;
    if to != from {
        std::fs::rename(from, &to).ok()?;
    }
    let path = to.to_string_lossy().into_owned();
    let filename = to
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let id = d.id.clone();
    update_store(shell, cx, |b| b.update_download_file(&id, &filename, &path));
    Some(path)
}
