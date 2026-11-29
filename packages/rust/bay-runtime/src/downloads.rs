//! Downloads (components/downloads/DownloadRow.tsx, pages/DownloadsPage.tsx): the engine's reports as the store's
//! downloads, and what a row says about one.

use bay_state::model::Download;
use serde_json::Value;

use crate::history_page::matches_query;

/// A download as nn_downloads_list or downloads.changed reports it, of `profile` (NNCoreServices adds the profile).
pub fn parse_download(value: &Value, profile: &str) -> Option<Download> {
    let mut d: Download = serde_json::from_value(value.clone()).ok()?;
    if d.id.is_empty() {
        return None;
    }
    d.profile = Some(profile.to_owned());
    Some(d)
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
        "failed" | "interrupted" => "Failed to Download".to_owned(),
        "cancelled" => "Cancelled".to_owned(),
        _ => {
            let progress = if total > 0. {
                format!("{} of {}", format_bytes(received), format_bytes(total))
            } else {
                format_bytes(received)
            };
            if d.paused == Some(true) {
                format!("{progress} \u{2014} Paused")
            } else if speed > 0. && total > 0. {
                format!(
                    "{progress}, {}/s \u{2014} {}",
                    format_bytes(speed),
                    format_duration((total - received) / speed)
                )
            } else {
                progress
            }
        }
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

/// The downloads whose name or address match the search.
pub fn matching<'a>(downloads: &[&'a Download], query: &str) -> Vec<&'a Download> {
    downloads
        .iter()
        .filter(|d| matches_query(query, &[&d.filename, &d.url]))
        .copied()
        .collect()
}
