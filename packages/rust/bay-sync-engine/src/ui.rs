//! What Settings › Sync, its sheets and the tab menu say (Sync.tsx, SyncSheets.tsx, sync/menu.ts, RecoveryKit.swift):
//! the words, worked out here so the app only draws them.

use crate::engine::{Found, PhraseOutcome, RemoteTabs, SyncStatus};

/// The status line under Sync (statusLine); `ago` says how long ago a time was.
pub fn status_line(
    status: SyncStatus,
    last_synced_at: Option<i64>,
    pending: i64,
    ago: impl Fn(i64) -> String,
) -> String {
    let since = last_synced_at.map(&ago);
    let line = match status {
        SyncStatus::Starting => "starting up".to_owned(),
        SyncStatus::Updating => "updating".to_owned(),
        SyncStatus::Offline => "offline".to_owned(),
        SyncStatus::Stalled | SyncStatus::Locked => match &since {
            Some(since) => format!("not syncing · last synced {since}"),
            None => "not syncing".to_owned(),
        },
        _ => match since.filter(|s| s != "just now") {
            Some(since) => format!("updated {since}"),
            None => "updated just now".to_owned(),
        },
    };
    match pending {
        0 => line,
        1 => format!("{line} · waiting for 1 file to download"),
        n => format!("{line} · waiting for {n} files to download"),
    }
}

/// Why the phrase wasn't taken (phraseError); None when it was.
pub fn phrase_error(outcome: &PhraseOutcome) -> Option<String> {
    Some(match outcome {
        PhraseOutcome::Ok => return None,
        PhraseOutcome::WordCount(_) => "Recovery phrase must be exactly 24 words.".into(),
        PhraseOutcome::UnknownWord(word) => format!("“{word}” is not a valid recovery phrase word."),
        PhraseOutcome::Checksum => "This recovery phrase is not valid. Please check for typos.".into(),
        PhraseOutcome::Mismatch => "This recovery phrase doesn’t match the synced data in this folder. Check the phrase, or choose the folder your other devices sync to.".into(),
        PhraseOutcome::NoData => "There’s no synced data in this folder yet. Choose the folder your other devices sync to, or wait for it to finish downloading.".into(),
        PhraseOutcome::Keychain => "Couldn’t save the sync key in the Keychain.".into(),
        PhraseOutcome::Unavailable => "Sync isn’t available in this build.".into(),
        PhraseOutcome::Quitting => "Sync is paused while Bay is quitting. Cancel quit to try again.".into(),
        PhraseOutcome::SavedData => "Couldn't open the saved sync data. Your existing files have been preserved.".into(),
    })
}

/// Why no phone was found to let in (phoneProblem).
pub fn phone_problem(found: Found) -> &'static str {
    match found {
        Found::NotFound => {
            "No phone is waiting under that code. Check it, or get a new one on your phone: a code lasts ten minutes."
        }
        Found::NotVerified => {
            "That code was answered by something other than your phone. Get a new code on your phone and try again."
        }
        Found::Taken => "That code has been used. Get a new one on your phone.",
        Found::Locked => "Sync is locked on this Mac. Enter your recovery phrase first.",
        Found::Offline => "Couldn’t reach Bay’s sync. Check your connection and try again.",
    }
}

/// How many words are typed (the phrase sheet's count): runs of letters.
pub fn word_count(text: &str) -> usize {
    text.to_lowercase()
        .split(|c: char| !c.is_ascii_lowercase())
        .filter(|w| !w.is_empty())
        .count()
}

/// The words the recovery kit says before the phrase (RecoveryKit.text).
pub fn kit_text(words: &[String], date: &str, device: &str) -> String {
    let mut lines = vec![
        "Bay Recovery Kit".to_owned(),
        format!("Created {date} on {device}"),
        String::new(),
        "If you don’t have access to the Mac on which you first turned on sync, you can still get your synced data on another Mac:".into(),
        String::new(),
    ];
    for (i, step) in [
        "Open Bay › Settings › Sync, and choose the same sync folder.",
        "Click Enter Recovery Phrase.",
        "Paste the 24 words below.",
    ]
    .iter()
    .enumerate()
    {
        lines.push(format!("{}. {step}", i + 1));
    }
    lines.extend([String::new(), "Recovery phrase:".into(), String::new()]);
    lines.extend(
        words
            .iter()
            .enumerate()
            .map(|(i, w)| format!("{:>2}. {w}", i + 1)),
    );
    lines.extend([
        String::new(),
        "Keep this kit somewhere safe, like a password manager or a printed copy. Anyone with these words and your sync folder can read your synced data. Bay can’t recover the words for you: there’s no server and no other copy.".into(),
        String::new(),
    ]);
    lines.join("\n")
}

/// What kind of device a name says ("Ada’s MacBook Pro" → "MacBook Pro"), or the name (deviceKind).
pub fn device_kind(name: &str) -> String {
    let kind = ["’s ", "'s "]
        .iter()
        .find_map(|mark| {
            name.split_once(mark)
                .map(|(_, rest)| rest.trim().to_owned())
        })
        .filter(|kind| !kind.is_empty());
    kind.unwrap_or_else(|| name.to_owned())
}

/// A line of the tab menu's synced devices item (syncedDevicesMenuItem).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuLine {
    pub id: String,
    pub title: String,
    pub symbol: Option<&'static str>,
    pub enabled: bool,
    pub children: Vec<MenuLine>,
}

fn line(id: String, title: String) -> MenuLine {
    MenuLine {
        id,
        title,
        symbol: None,
        enabled: true,
        children: Vec::new(),
    }
}

/// The tab menu's item for the other devices' tabs in a space; None when there are none.
pub fn synced_devices_menu(devices: &[RemoteTabs]) -> Option<MenuLine> {
    let tabs = |d: &RemoteTabs| {
        let mut out = vec![MenuLine {
            enabled: false,
            ..line("synced-header".into(), "Recent Tabs".into())
        }];
        out.extend(d.tabs.iter().enumerate().map(|(i, t)| {
            let title = if t.title.is_empty() { &t.url } else { &t.title };
            line(format!("synced:{}:{i}", d.device_id), title.clone())
        }));
        out
    };
    let item = match devices {
        [] => return None,
        [d] => MenuLine {
            symbol: Some("macbook.and.iphone"),
            children: tabs(d),
            ..line(
                "synced".into(),
                format!("Your {} Tabs", device_kind(&d.name)),
            )
        },
        _ => MenuLine {
            symbol: Some("macbook.and.iphone"),
            children: devices
                .iter()
                .map(|d| MenuLine {
                    symbol: Some("laptopcomputer"),
                    children: tabs(d),
                    ..line(format!("device:{}", d.device_id), d.name.clone())
                })
                .collect(),
            ..line("synced".into(), "Your Devices".into())
        },
    };
    Some(item)
}

/// The address a synced tab menu choice opens (openSyncedTab); None for a choice that isn't one.
pub fn synced_tab_url(choice: &str, devices: &[RemoteTabs]) -> Option<String> {
    let rest = choice.strip_prefix("synced:")?;
    let (device, index) = rest.rsplit_once(':')?;
    let index: usize = index.parse().ok()?;
    let d = devices.iter().find(|d| d.device_id == device)?;
    Some(d.tabs.get(index)?.url.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::RemoteTab;

    fn device(id: &str, name: &str) -> RemoteTabs {
        RemoteTabs {
            device_id: id.into(),
            name: name.into(),
            tabs: vec![RemoteTab {
                url: "https://a.example/".into(),
                title: String::new(),
            }],
        }
    }

    #[test]
    fn the_status_line_says_what_sync_is_doing() {
        let ago = |_| "5 minutes ago".to_owned();
        assert_eq!(
            status_line(SyncStatus::Updated, Some(1), 0, ago),
            "updated 5 minutes ago"
        );
        assert_eq!(
            status_line(SyncStatus::Updated, None, 2, ago),
            "updated just now · waiting for 2 files to download"
        );
        assert_eq!(
            status_line(SyncStatus::Locked, Some(1), 0, ago),
            "not syncing · last synced 5 minutes ago"
        );
        assert_eq!(
            status_line(SyncStatus::Stalled, None, 1, ago),
            "not syncing · waiting for 1 file to download"
        );
        assert_eq!(
            status_line(SyncStatus::Updated, Some(1), 0, |_| "just now".into()),
            "updated just now"
        );
    }

    #[test]
    fn one_device_is_named_by_its_kind_and_several_by_their_names() {
        assert_eq!(device_kind("Ada’s MacBook Pro"), "MacBook Pro");
        assert_eq!(device_kind("Studio"), "Studio");
        let one = synced_devices_menu(&[device("d1", "Ada's iPhone")]).unwrap();
        assert_eq!(one.title, "Your iPhone Tabs");
        assert_eq!(one.children[1].title, "https://a.example/");
        assert!(!one.children[0].enabled);
        let two = synced_devices_menu(&[device("d1", "A"), device("d2", "B")]).unwrap();
        assert_eq!(two.title, "Your Devices");
        assert_eq!(two.children[1].id, "device:d2");
        assert!(synced_devices_menu(&[]).is_none());
        let devices = [device("d1", "A")];
        assert_eq!(
            synced_tab_url("synced:d1:0", &devices).as_deref(),
            Some("https://a.example/")
        );
        assert_eq!(synced_tab_url("synced:d1:3", &devices), None);
        assert_eq!(synced_tab_url("tab:x", &devices), None);
    }

    #[test]
    fn the_kit_lists_the_words_numbered() {
        let words: Vec<String> = (1..=24).map(|i| format!("w{i}")).collect();
        let kit = kit_text(&words, "4 December 2026", "Ada’s Mac");
        assert!(kit.starts_with("Bay Recovery Kit\nCreated 4 December 2026 on Ada’s Mac\n"));
        assert!(kit.contains("\n 1. w1\n") && kit.contains("\n24. w24\n"));
        assert_eq!(word_count("  Abandon, ability\nable "), 3);
    }
}
