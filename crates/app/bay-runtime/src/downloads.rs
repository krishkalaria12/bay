//! Downloads (components/downloads/DownloadRow.tsx, pages/DownloadsPage.tsx): the engine's reports as the store's
//! downloads, and what a row says about one.

pub mod icons;

use bay_state::{Browser, model::Download, store::is_incognito_space};
use serde_json::Value;

use crate::history_page::{matches_query, site_beside};

/// A download as nn_downloads_list or downloads.changed reports it, of `profile` (NNCoreServices adds the profile).
pub fn parse_download(value: &Value, profile: &str) -> Option<Download> {
    if value.get("offTheRecord").and_then(Value::as_bool) == Some(true)
        && !is_incognito_space(profile)
    {
        return None;
    }
    let mut d: Download = serde_json::from_value(value.clone()).ok()?;
    if d.id.is_empty() {
        return None;
    }
    d.profile = Some(profile.to_owned());
    Some(d)
}

/// Chromium reports OTR downloads through their original profile. Keep UI ownership private,
/// while retaining the original manager for pause/resume/cancel calls.
pub fn parse_engine_download(
    value: &Value,
    profile: &str,
    b: &Browser,
    pages: &crate::Pages,
) -> Option<Download> {
    let owner = if value.get("offTheRecord").and_then(Value::as_bool) == Some(true) {
        let id = value.get("id").and_then(Value::as_str)?;
        b.downloads
            .iter()
            .find(|d| d.id == id)
            .and_then(|d| d.profile.as_deref())
            .filter(|owner| is_incognito_space(owner))
            .map(str::to_owned)
            .or_else(|| {
                let source = value
                    .get("sourceTabId")
                    .and_then(Value::as_i64)
                    .filter(|id| *id > 0)?;
                let tab = b.tabs.values().find(|tab| {
                    is_incognito_space(&tab.space_id) && pages.facts(&tab.id).chrome_tab == source
                })?;
                Some(b.engine_profile(&tab.space_id))
            })?
    } else {
        profile.to_owned()
    };
    let mut download = parse_download(value, &owner)?;
    download
        .extra
        .insert("engineProfile".into(), Value::String(profile.to_owned()));
    Some(download)
}

/// The engine only holds fresh, known GET transfers. Prefer a running job,
/// even when a newer saved copy exists. Old reports without method metadata
/// and dangerous files are never offered for automatic reuse.
pub fn duplicate<'a>(
    incoming: &Download,
    downloads: &'a [Download],
    exists: impl Fn(&str) -> bool,
) -> Option<&'a Download> {
    use bay_core::store::handle::download_url;
    let eligible = |item: &Download| {
        item.extra.get("repeatable").and_then(Value::as_bool) == Some(true)
            && item.extra.get("dangerous").and_then(Value::as_bool) != Some(true)
    };
    if incoming.profile.is_none() || !eligible(incoming) {
        return None;
    }
    let key = download_url(&incoming.url)?;
    let mut saved = None;
    for d in downloads {
        if d.id == incoming.id
            || d.profile != incoming.profile
            || !eligible(d)
            || download_url(&d.url) != Some(key)
        {
            continue;
        }
        if d.state == "downloading" {
            return Some(d);
        }
        if saved.is_none() && is_finished(d) && !d.path.is_empty() && exists(&d.path) {
            saved = Some(d);
        }
    }
    saved
}

pub fn started_this_session(d: &Download, launch_ms: f64) -> bool {
    // Chromium can report a resumed transfer before the list. WebKit's
    // live events have no startTime and use session-local IDs.
    let started = d.extra.get("startTime").and_then(Value::as_f64);
    started.is_none_or(|ms| ms >= launch_ms)
}

/// Only live reports pass through here. A profile's initial list can arrive long
/// after the first frame and includes history as well as resumed transfers.
pub fn flight_target<'a>(b: &'a Browser, d: &Download, launch_ms: f64) -> Option<&'a str> {
    let window = b.ui.focused_window_id.as_deref()?;
    (d.state == "downloading"
        && started_this_session(d, launch_ms)
        && bay_state::store::download_visible_in(d, b.windows.get(window))
        && !b.downloads.iter().any(|known| known.id == d.id))
    .then_some(window)
}

/// "1.5 MB" (formatBytes): decimal units, one decimal place under ten.
pub fn format_bytes(n: f64) -> String {
    if n < 0. {
        return String::new();
    }
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let (mut n, mut i) = (n, 0);
    while n >= 1000. && i < UNITS.len() - 1 {
        n /= 1000.;
        i += 1;
    }
    if n < 10. && i > 0 {
        format!("{n:.1} {}", UNITS[i])
    } else {
        format!("{} {}", n.round(), UNITS[i])
    }
}

/// "3 min left" (formatDuration).
pub fn format_duration(seconds: f64) -> String {
    if seconds < 60. {
        format!("{} sec left", seconds.round().max(1.))
    } else if seconds < 3600. {
        format!("{} min left", (seconds / 60.).round())
    } else {
        format!("{} hr left", (seconds / 3600.).round())
    }
}

fn number(n: Option<bay_state::JsNumber>) -> f64 {
    n.map_or(0., |n| n.0)
}

/// A download's line under its name (downloadStatus): its size, how far it got, or what happened.
pub fn download_status(d: &Download, exists: bool) -> String {
    let (received, total, speed) = (number(d.received), number(d.total), number(d.speed));
    match d.state.as_str() {
        "finished" | "complete" => {
            if exists {
                format_bytes(if total > 0. { total } else { received })
            } else {
                "Deleted".to_owned()
            }
        }
        "failed" | "interrupted" => "Couldn\u{2019}t download".to_owned(),
        "cancelled" => "Canceled".to_owned(),
        _ => {
            let progress = if total > 0. {
                format!("{} of {}", format_bytes(received), format_bytes(total))
            } else {
                format_bytes(received)
            };
            if d.paused == Some(true) {
                format!("{progress} · Paused")
            } else if speed > 0. && total > 0. {
                format!(
                    "{progress} · {}/s · {}",
                    format_bytes(speed),
                    format_duration((total - received) / speed)
                )
            } else {
                progress
            }
        }
    }
}

/// The line under a download's name: the site it came from, then how it's doing.
pub fn download_detail(d: &Download, exists: bool) -> String {
    let from = [d.tab_url.as_deref(), d.referrer.as_deref(), Some(&d.url)]
        .into_iter()
        .flatten()
        .find(|url| !url.is_empty())
        .and_then(|url| site_beside(&d.filename, url))
        .unwrap_or_default();
    let status = download_status(d, exists);
    match (from.is_empty(), status.is_empty()) {
        (true, _) => status,
        (false, true) => from,
        (false, false) => format!("{from} · {status}"),
    }
}

/// What the command that shows a file in the system's file manager is called.
pub const fn show_file_title() -> &'static str {
    if cfg!(target_os = "macos") {
        "Show in Finder"
    } else if cfg!(target_os = "windows") {
        "Show in File Explorer"
    } else {
        "Show in Files"
    }
}

/// Whether it finished, so its file can be opened.
pub fn is_finished(d: &Download) -> bool {
    matches!(d.state.as_str(), "finished" | "complete")
}

/// How far it got, 0 to 1.
pub fn progress(d: &Download) -> f64 {
    let total = number(d.total);
    if total > 0. {
        (number(d.received) / total).clamp(0., 1.)
    } else {
        0.
    }
}

/// Whether the download's name or address matches the search.
pub fn matches(d: &Download, query: &str) -> bool {
    matches_query(query, &[&d.filename, &d.url])
}

/// What the button that clears finished downloads says: how many the search found, else all.
pub fn clear_label(query: &str, found: usize) -> String {
    match found {
        _ if query.trim().is_empty() => "Clear Downloads".to_owned(),
        1 => "Clear 1 Result".to_owned(),
        n => format!("Clear {n} Results"),
    }
}

/// The downloads whose name or address match the search.
pub fn matching<'a>(downloads: &[&'a Download], query: &str) -> Vec<&'a Download> {
    downloads
        .iter()
        .filter(|d| matches(d, query))
        .copied()
        .collect()
}

/// The panel's file-type filter (DownloadsPanel FILTERS).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    All,
    Images,
    Documents,
    Archives,
    Videos,
    Audio,
}

/// Each filter's id, title and symbol, in the menu's order.
pub const FILTERS: [(Filter, &str, &str); 6] = [
    (Filter::All, "All Files", "arrow.down.circle"),
    (Filter::Images, "Images", "photo"),
    (Filter::Documents, "Documents", "doc.text"),
    (Filter::Archives, "Archives", "doc.zipper"),
    (Filter::Videos, "Videos", "film"),
    (Filter::Audio, "Audio", "waveform"),
];

const EXTENSIONS: [(Filter, &[&str]); 5] = [
    (
        Filter::Images,
        &[
            "png", "jpg", "jpeg", "gif", "webp", "heic", "heif", "avif", "svg", "bmp", "tif",
            "tiff", "ico", "raw",
        ],
    ),
    (
        Filter::Documents,
        &[
            "pdf", "doc", "docx", "pages", "txt", "rtf", "md", "csv", "xls", "xlsx", "numbers",
            "ppt", "pptx", "key", "odt", "ods", "odp", "epub", "json", "html",
        ],
    ),
    (
        Filter::Archives,
        &[
            "zip", "dmg", "pkg", "tar", "gz", "tgz", "bz2", "xz", "7z", "rar", "iso",
        ],
    ),
    (Filter::Videos, &["mp4", "mov", "m4v", "webm", "mkv", "avi"]),
    (
        Filter::Audio,
        &["mp3", "m4a", "wav", "aac", "flac", "ogg", "aiff", "opus"],
    ),
];

/// The kind of file a download is (kindOf): by its type, else its name's extension.
pub fn kind_of(d: &Download) -> Option<Filter> {
    let mime = d
        .mime_type
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase();
    for (prefix, kind) in [
        ("image/", Filter::Images),
        ("video/", Filter::Videos),
        ("audio/", Filter::Audio),
    ] {
        if mime.starts_with(prefix) {
            return Some(kind);
        }
    }
    let name = if d.filename.is_empty() {
        &d.path
    } else {
        &d.filename
    };
    kind_named(name)
}

/// The kind of file a name's extension says it is.
pub fn kind_named(name: &str) -> Option<Filter> {
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    EXTENSIONS
        .iter()
        .find(|(_, list)| list.contains(&ext.as_str()))
        .map(|(kind, _)| *kind)
}

/// The panel's rows (shownIn): the window's downloads of the kind, matching the search.
pub fn shown_in<'a>(downloads: &[&'a Download], query: &str, filter: Filter) -> Vec<&'a Download> {
    downloads
        .iter()
        .filter(|d| filter == Filter::All || kind_of(d) == Some(filter))
        .filter(|d| matches_query(query, &[&d.filename, &d.url]))
        .copied()
        .collect()
}

/// What ↩ does to the selected row (primaryOf).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Primary {
    Open,
    Pause,
    Resume,
    Remove,
    Folder,
}

pub fn primary_of(d: Option<&Download>, exists: bool) -> Primary {
    match d {
        None => Primary::Folder,
        Some(d) if d.state == "downloading" => {
            if d.paused == Some(true) {
                Primary::Resume
            } else {
                Primary::Pause
            }
        }
        Some(d) if is_finished(d) && exists => Primary::Open,
        Some(_) => Primary::Remove,
    }
}

pub fn primary_title(p: Primary) -> &'static str {
    match p {
        Primary::Open => "Open",
        Primary::Pause => "Pause",
        Primary::Resume => "Resume",
        Primary::Remove => "Remove from List",
        Primary::Folder => "Open Downloads Folder",
    }
}
