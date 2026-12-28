//! What Settings › Sync, its sheets and the recovery kit say (Sync.tsx, SyncSheets.tsx, RecoveryKit.swift):
//! the words, worked out here so the app only draws them.

use crate::engine::{Found, PhraseOutcome, SyncStatus};

/// The status line under Sync (statusLine); `ago` says how long ago a time was.
pub fn status_line(
    status: SyncStatus,
    last_synced_at: Option<i64>,
    pending: i64,
    ago: impl Fn(i64) -> String,
) -> String {
    let since = last_synced_at.map(&ago);
    let line = match status {
        SyncStatus::Starting => "Starting up".to_owned(),
        SyncStatus::Updating => "Updating".to_owned(),
        SyncStatus::Offline => "Offline".to_owned(),
        SyncStatus::Stalled | SyncStatus::Locked => match &since {
            Some(since) => format!("Not syncing · last synced {since}"),
            None => "Not syncing".to_owned(),
        },
        _ => match since.filter(|s| s != "just now") {
            Some(since) => format!("Updated {since}"),
            None => "Updated just now".to_owned(),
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
        PhraseOutcome::UnknownWord(word) => format!("“{word}” isn’t a recovery phrase word."),
        PhraseOutcome::Checksum => "This recovery phrase isn’t valid. Check it for typos.".into(),
        PhraseOutcome::Mismatch => "This recovery phrase doesn’t match the synced data in this folder. Check the phrase, or choose the folder your other devices sync to.".into(),
        PhraseOutcome::NoData => "There’s no synced data in this folder yet. Choose the folder your other devices sync to, or wait for it to finish downloading.".into(),
        PhraseOutcome::Keychain => "Couldn’t save the sync key in the Keychain.".into(),
        PhraseOutcome::Unavailable => "Sync isn’t available in this build.".into(),
        PhraseOutcome::Quitting => "Sync is paused while Bay is quitting. Cancel quit to try again.".into(),
        PhraseOutcome::SavedData => "Couldn’t open the saved sync data. Your existing files have been preserved.".into(),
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
        "Open Bay › Settings › Spaces & Sync, and choose the same sync folder.",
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
