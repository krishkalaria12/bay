//! The share sheet (Capture.swift's CaptureFiles.share and shareQuote, SharedFoldersModule's share, sharePage), asked
//! of bay-engine's Swift (swift/Sharing.swift). A test instance only notes in its log what it would share.

use bay_platform::services::{self, Verb};
use serde_json::json;

/// A file under its own name, with the link it stands for when it has one: whether the sheet opened.
pub fn share_file(path: &str, name: &str, link: Option<&str>, window_id: &str) -> bool {
    services::ask(
        Verb::SharingFile,
        &json!({ "path": path, "name": name, "url": link, "windowId": window_id }),
    ) == true
}

/// A link under its page's title, the sheet opening at `at` (points from the window's top left) or else at the top of
/// the window: whether it opens.
pub fn share_link(url: &str, title: &str, window_id: &str, at: Option<[f64; 2]>) -> bool {
    services::ask(
        Verb::SharingLink,
        &json!({
            "url": url,
            "title": title,
            "windowId": window_id,
            "anchor": at.map(|[x, y]| [x, y, 1., 1.]),
        }),
    ) == true
}

/// A folder, where iCloud Drive's Collaborate invites people to it (Invite People…).
pub fn share_folder(path: &str, window_id: &str) -> bool {
    services::ask(
        Verb::SharingFolder,
        &json!({ "path": path, "windowId": window_id }),
    ) == true
}
