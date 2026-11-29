//! Tidy Name for downloads (lib/tidyDownloads.ts, downloadWorkService.ts): the local cleaner's name for a finished
//! download, from the page it came from, and where a rename to it lands. The Mac app's on-device model, which only
//! refines the cleaner's answer, has no counterpart here.

use std::path::{Path, PathBuf};

use bay_core::tidy_downloads::{
    TidyName, TidyNameInput, is_user_named_download, tidy_download_name,
};
use bay_state::Browser;
use bay_state::model::{Download, internal_page_of};

fn same_document(a: &str, b: &str) -> bool {
    let strip = |u: &str| {
        let u = u.split('#').next().unwrap_or_default();
        u.strip_suffix('/').unwrap_or(u).to_owned()
    };
    strip(a) == strip(b)
}

/// The page a download came from: a tab showing it (one in a window with the download first), else the space's
/// history (pageForDownload). Its title and address.
pub fn page_for_download(b: &Browser, d: &Download) -> (Option<String>, Option<String>) {
    let urls: Vec<&str> = [d.tab_url.as_deref(), d.referrer.as_deref()]
        .into_iter()
        .flatten()
        .filter(|u| !u.is_empty() && *u != d.url)
        .collect();
    if urls.is_empty() {
        return (None, None);
    }
    let windows: Vec<&String> = b
        .window_order
        .iter()
        .filter(|w| b.downloads_in(w).iter().any(|x| x.id == d.id))
        .collect();
    let mut tabs: Vec<_> = b
        .tabs
        .values()
        .filter(|t| {
            !t.url.is_empty()
                && !t.title.is_empty()
                && urls.iter().any(|u| same_document(&t.url, u))
                && internal_page_of(t.destination()).is_none()
        })
        .collect();
    tabs.sort_by(|a, b| a.id.cmp(&b.id));
    let tab = tabs
        .iter()
        .find(|t| windows.contains(&&t.window_id))
        .or(tabs.first());
    if let Some(t) = tab {
        return (Some(t.title.clone()), Some(t.url.clone()));
    }
    let profile = d.profile.clone().unwrap_or_default();
    let mut spaces: Vec<&String> = b
        .space_order
        .iter()
        .filter(|s| b.engine_profile(s) == profile)
        .collect();
    spaces.extend(b.history.keys());
    for space in spaces {
        let found = b.history.get(space).and_then(|entries| {
            entries
                .iter()
                .find(|h| !h.title.is_empty() && urls.iter().any(|u| same_document(&h.url, u)))
        });
        if let Some(h) = found {
            return (Some(h.title.clone()), Some(h.url.clone()));
        }
    }
    (None, None)
}

/// The name Tidy Name offers a download: only a finished one with its file, with Tidy Downloads on, that a person
/// didn't name (resolveTidySuggestion).
pub fn tidy_suggestion(b: &Browser, d: &Download) -> Option<TidyName> {
    let on = b
        .settings
        .value("tidyDownloads")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if !on || !crate::downloads::is_finished(d) || d.path.is_empty() {
        return None;
    }
    if is_user_named_download(&d.filename, d.suggested_filename.as_deref()) {
        return None;
    }
    let (title, url) = page_for_download(b, d);
    tidy_download_name(&TidyNameInput {
        filename: d.filename.clone(),
        page_title: title,
        page_url: url
            .or_else(|| d.tab_url.clone())
            .or_else(|| d.referrer.clone()),
        mime_type: d.mime_type.clone(),
    })
}

/// Where renaming `path` to `name` puts it, beside it: " (1)", " (2)"… while a name is taken (System.swift
/// renameFile, Chromium's own disambiguation). None for a name a file can't have; the path itself when unchanged.
pub fn rename_target(path: &Path, name: &str, exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let clean = name.trim();
    if clean.is_empty()
        || clean.len() > 200
        || clean.starts_with('.')
        || clean.ends_with('.')
        || clean.contains(['/', ':'])
    {
        return None;
    }
    let folder = path.parent()?;
    let (stem, ext) = match clean.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.contains(' ') => (stem, Some(ext)),
        _ => (clean, None),
    };
    let target = |suffix: &str| {
        folder.join(match ext {
            Some(ext) => format!("{stem}{suffix}.{ext}"),
            None => format!("{stem}{suffix}"),
        })
    };
    let mut destination = target("");
    if destination == path {
        return Some(destination);
    }
    // A change of case alone: the "taken" name is the file itself.
    if destination.to_string_lossy().to_lowercase() == path.to_string_lossy().to_lowercase() {
        return Some(destination);
    }
    let mut copy = 1;
    while exists(&destination) {
        if copy >= 1000 {
            return None;
        }
        destination = target(&format!(" ({copy})"));
        copy += 1;
    }
    Some(destination)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_taken_name_gets_a_counter() {
        let taken = |p: &Path| p.ends_with("Report.pdf") || p.ends_with("Report (1).pdf");
        assert_eq!(
            rename_target(Path::new("/d/IMG_1.pdf"), "Report.pdf", taken),
            Some(PathBuf::from("/d/Report (2).pdf"))
        );
        assert_eq!(
            rename_target(Path::new("/d/IMG_1.pdf"), "Notes.pdf", |_| false),
            Some(PathBuf::from("/d/Notes.pdf"))
        );
        assert_eq!(
            rename_target(Path::new("/d/a.pdf"), "a/b.pdf", |_| false),
            None
        );
        assert_eq!(
            rename_target(Path::new("/d/a.pdf"), ".hidden", |_| false),
            None
        );
        assert_eq!(
            rename_target(Path::new("/d/report.pdf"), "Report.pdf", |_| true),
            Some(PathBuf::from("/d/Report.pdf"))
        );
    }
}
