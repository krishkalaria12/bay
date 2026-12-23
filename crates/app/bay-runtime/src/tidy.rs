//! Tidy Name for downloads (lib/tidyDownloads.ts, downloadWorkService.ts): the local cleaner's name for a finished
//! download, from the page it came from, and where a rename to it lands; and the downloads that finish while Bay watches,
//! named once each (TidyDownloads), with the Mac's on-device model refining the cleaner's answer where it can.

use std::collections::HashSet;
use std::fs::File;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use bay_core::tidy_downloads::{
    TidyName, TidyNameInput, is_user_named_download, model_tidy_name, tidy_download_name,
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
    if !tidy_downloads_on(b) || !crate::downloads::is_finished(d) || d.path.is_empty() {
        return None;
    }
    if is_user_named_download(&d.filename, d.suggested_filename.as_deref()) {
        return None;
    }
    cleaned_name(b, d)
}

fn tidy_downloads_on(b: &Browser) -> bool {
    b.settings
        .value("tidyDownloads")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// The local cleaner's name for a download (cleanedName).
fn cleaned_name(b: &Browser, d: &Download) -> Option<TidyName> {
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

/// Renames the file to `name` and returns where it went, never over another file: the name is claimed with an empty
/// file first, which only succeeds while it's free. None when the file couldn't take the name.
pub fn rename_download(from: &Path, name: &str) -> Option<PathBuf> {
    let mut claimed = false;
    let to = rename_target(from, name, |to| match File::create_new(to) {
        Ok(_) => {
            claimed = true;
            false
        }
        // Where capitals don't matter, a change of case finds the file itself.
        Err(error) => {
            error.kind() == ErrorKind::AlreadyExists
                && !same_file::is_same_file(from, to).unwrap_or(false)
        }
    })?;
    if to != from && std::fs::rename(from, &to).is_err() {
        if claimed {
            let _ = std::fs::remove_file(&to);
        }
        return None;
    }
    Some(to)
}

/// Where renaming `path` to `name` puts it, beside it: " (1)", " (2)"… while a name is taken (System.swift
/// renameFile, Chromium's own disambiguation). None for a name a file can't have; the path itself when unchanged.
pub fn rename_target(
    path: &Path,
    name: &str,
    mut taken: impl FnMut(&Path) -> bool,
) -> Option<PathBuf> {
    let clean = name.trim();
    if clean.is_empty()
        || clean.len() > 200
        || clean.starts_with('.')
        || clean.ends_with('.')
        || clean.contains(['/', '\\', ':'])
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
    let mut copy = 1;
    while taken(&destination) {
        if copy >= 1000 {
            return None;
        }
        destination = target(&format!(" ({copy})"));
        copy += 1;
    }
    Some(destination)
}

/// The window a download belongs to: the focused one when it shows it, else the first that does (windowForDownload).
pub fn window_for_download(b: &Browser, d: &Download) -> Option<String> {
    let shows = |w: &str| b.downloads_in(w).iter().any(|x| x.id == d.id);
    b.ui.focused_window_id
        .clone()
        .filter(|w| shows(w))
        .or_else(|| b.window_order.iter().find(|w| shows(w)).cloned())
}

/// A long name shortened in the middle, for a toast.
pub fn clipped(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= 44 {
        return name.to_owned();
    }
    let head: String = chars[..28].iter().collect();
    let tail: String = chars[chars.len() - 15..].iter().collect();
    format!("{head}…{tail}")
}

/// The toast after a rename: the new name and the old one (showRenamed).
pub fn renamed_text(filename: &str, original: &str) -> (String, String) {
    (
        format!("Renamed to \u{201c}{filename}\u{201d}"),
        format!("Was \u{201c}{}\u{201d}", clipped(original)),
    )
}

/// A finished download being named: the model is asked about it while the cleaner's name waits as the answer.
#[derive(Clone, Debug, PartialEq)]
pub struct NameJob {
    pub id: String,
    pub filename: String,
    pub window_id: String,
    pub cleaned: TidyName,
    pub page_title: String,
    pub page_url: String,
}

/// Downloads that finish while Bay watches get a readable name, as in Arc (tidyFinishedDownload, DownloadWorkService
/// finish): once each, so an undo sticks, and never one a person named or asked to open when done.
#[derive(Default)]
pub struct TidyDownloads {
    live: HashSet<String>,
    handled: HashSet<String>,
    kept: HashSet<String>,
}

impl TidyDownloads {
    /// This download won't be renamed when it finishes (keepDownloadName): it opens then, and a rename would pull the
    /// file from under the app opening it.
    pub fn keep(&mut self, id: &str) {
        self.kept.insert(id.to_owned());
    }

    /// The engine's report of a download: true once one seen downloading finishes. The engine replays its finished
    /// history at every launch, and those keep their names.
    pub fn finished_live(&mut self, d: &Download) -> bool {
        if d.state == "downloading" {
            self.live.insert(d.id.clone());
            return false;
        }
        self.live.remove(&d.id) && crate::downloads::is_finished(d)
    }

    /// Starts naming the store's download `id`, once: None when Tidy Downloads is off, the download was named already
    /// or kept, a person chose its name, no window shows it, or the cleaner has nothing better.
    pub fn begin(&mut self, b: &Browser, id: &str) -> Option<NameJob> {
        let d = b.downloads.iter().find(|d| d.id == id)?;
        if !tidy_downloads_on(b) || !crate::downloads::is_finished(d) || d.path.is_empty() {
            return None;
        }
        if self.kept.contains(id) || !self.handled.insert(id.to_owned()) {
            return None;
        }
        if is_user_named_download(&d.filename, d.suggested_filename.as_deref()) {
            return None;
        }
        let window_id = window_for_download(b, d)?;
        let cleaned = cleaned_name(b, d)?;
        let (title, url) = page_for_download(b, d);
        Some(NameJob {
            id: d.id.clone(),
            filename: d.filename.clone(),
            window_id,
            cleaned,
            page_title: title.unwrap_or_default(),
            page_url: url
                .or_else(|| d.tab_url.clone())
                .or_else(|| d.referrer.clone())
                .unwrap_or_default(),
        })
    }

    /// The name to give the download once the model answered (or didn't): its answer when it keeps the file's
    /// subject, else the cleaner's. None when, meanwhile, the setting went off or the file was renamed or removed.
    pub fn finish(&self, b: &Browser, job: &NameJob, answer: Option<&str>) -> Option<TidyName> {
        let current = b.downloads.iter().find(|d| d.id == job.id)?;
        if !tidy_downloads_on(b)
            || current.filename != job.filename
            || !crate::downloads::is_finished(current)
        {
            return None;
        }
        Some(
            answer
                .and_then(|a| model_tidy_name(a, &job.filename))
                .unwrap_or_else(|| job.cleaned.clone()),
        )
    }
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
            rename_target(Path::new("/d/a.pdf"), "a\\b.pdf", |_| false),
            None
        );
        assert_eq!(
            rename_target(Path::new("/d/a.pdf"), ".hidden", |_| false),
            None
        );
    }

    #[test]
    fn a_rename_never_replaces_another_file() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        let read = |name: &str| std::fs::read_to_string(at(name)).unwrap();
        std::fs::write(at("IMG_1.pdf"), "mine").unwrap();
        std::fs::write(at("Report.pdf"), "theirs").unwrap();
        assert_eq!(
            rename_download(&at("IMG_1.pdf"), "Report.pdf"),
            Some(at("Report (1).pdf"))
        );
        assert_eq!(
            (read("Report.pdf"), read("Report (1).pdf")),
            ("theirs".into(), "mine".into())
        );
        assert!(!at("IMG_1.pdf").exists());
    }

    #[test]
    fn a_change_of_case_renames_the_file_itself_and_never_another() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        let listed = || {
            let mut names: Vec<_> = std::fs::read_dir(folder.path())
                .unwrap()
                .map(|file| file.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        };
        std::fs::write(at("report.pdf"), "mine").unwrap();
        if File::create_new(at("REPORT.pdf")).is_err() {
            // Capitals don't matter on this disk.
            assert_eq!(
                rename_download(&at("report.pdf"), "Report.pdf"),
                Some(at("Report.pdf"))
            );
            assert_eq!(listed(), ["Report.pdf"]);
            return;
        }
        std::fs::write(at("Report.pdf"), "theirs").unwrap();
        assert_eq!(
            rename_download(&at("report.pdf"), "Report.pdf"),
            Some(at("Report (1).pdf"))
        );
        assert_eq!(std::fs::read_to_string(at("Report.pdf")).unwrap(), "theirs");
    }

    #[test]
    fn a_rename_that_fails_leaves_nothing_behind() {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(
            rename_download(&folder.path().join("gone.pdf"), "Report.pdf"),
            None
        );
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
    }
}
