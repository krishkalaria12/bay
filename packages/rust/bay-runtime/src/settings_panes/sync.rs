//! Settings › Sync (Sync.tsx, SyncSheets.tsx folderLabel, sync/engine.ts DATA_TYPES): the words the pane says about
//! the sync folder, what syncs and when it last did.

/// What can sync, each on its own (DATA_TYPES): id, title, description.
pub const DATA_TYPES: [(&str, &str, &str); 6] = [
    (
        "bookmarks",
        "Bookmarks",
        "Each synced space’s bookmarks bar and other bookmarks.",
    ),
    ("history", "History", "The last 90 days."),
    (
        "tabs",
        "Open Tabs",
        "Your other devices’ tabs show in the tab overflow menu.",
    ),
    (
        "pinned",
        "Pinned Tabs and Groups",
        "Pinned tabs, folders and file paths. File access stays on each Mac.",
    ),
    (
        "passwords",
        "Passwords",
        "Saved passwords. Turning sync off never removes them from this Mac.",
    ),
    (
        "settings",
        "Settings",
        "Search engine, appearance, tab and keyboard settings.",
    ),
];

/// The pane's opening paragraph.
pub const INTRO: &str = "Sync your spaces, bookmarks, history, open tabs, pinned tabs, groups, passwords and settings across your devices. It all goes through a folder you choose, like one in iCloud Drive, and it’s end-to-end encrypted: only your devices can read it.";

/// The note under the Off state's group.
pub const NO_SERVER: &str = "No server and no account: your Macs meet in the sync folder. Your recovery phrase never leaves your devices, and without it the folder is unreadable, file names included.";

/// The sync folder as the pane names it: a path in iCloud Drive from there, any other with ~ for the home folder
/// (folderLabel).
pub fn folder_label(path: &str) -> String {
    if let Some((_, rest)) = path.split_once("com~apple~CloudDocs") {
        return std::iter::once("iCloud Drive")
            .chain(rest.split('/').filter(|p| !p.is_empty()))
            .collect::<Vec<_>>()
            .join(" › ");
    }
    if let Some(rest) = path.strip_prefix("/Users/") {
        return match rest.find('/') {
            Some(i) => format!("~{}", &rest[i..]),
            None => "~".to_owned(),
        };
    }
    path.to_owned()
}

/// How long ago, in words (ago).
pub fn ago(at_ms: f64, now_ms: f64) -> String {
    let s = ((now_ms - at_ms) / 1000.).max(0.);
    if s < 60. {
        return "just now".to_owned();
    }
    let m = (s / 60.).floor() as u64;
    if m < 60 {
        return if m == 1 {
            "1 minute ago".to_owned()
        } else {
            format!("{m} minutes ago")
        };
    }
    let h = m / 60;
    if h < 24 {
        return if h == 1 {
            "1 hour ago".to_owned()
        } else {
            format!("{h} hours ago")
        };
    }
    let d = h / 24;
    if d == 1 {
        "yesterday".to_owned()
    } else {
        format!("{d} days ago")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ages() {
        let now = 10_000_000_000.;
        assert_eq!(ago(now - 5_000., now), "just now");
        assert_eq!(ago(now - 60_000., now), "1 minute ago");
        assert_eq!(ago(now - 5. * 60_000., now), "5 minutes ago");
        assert_eq!(ago(now - 3_600_000., now), "1 hour ago");
        assert_eq!(ago(now - 25. * 3_600_000., now), "yesterday");
        assert_eq!(ago(now - 72. * 3_600_000., now), "3 days ago");
        assert_eq!(ago(now + 5_000., now), "just now");
    }
}
