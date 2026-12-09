//! What a live item's hover card says (components/activity/LiveItemCard.tsx): a pull request's review, comments and
//! size, a document's kind, place and last edit.

use crate::github::{Tone, summarize_checks};
use crate::types::{LiveItem, PullRequestInfo, Review, Section};

const MINUTE: i64 = 60_000;

/// How long ago (ago): "just now", "5 min ago", "2 hr ago", "yesterday", "3 days ago".
pub fn ago(at: i64, now: i64) -> String {
    let min = (now - at).max(0) / MINUTE;
    if min < 1 {
        return "just now".into();
    }
    if min < 60 {
        return format!("{min} min ago");
    }
    let hr = min / 60;
    if hr < 24 {
        return format!("{hr} hr ago");
    }
    let days = hr / 24;
    if days == 1 {
        "yesterday".into()
    } else {
        format!("{days} days ago")
    }
}

/// A name's initials for its avatar (Avatar): two at most, "?" for none.
pub fn initials(name: &str) -> String {
    let out: String = name
        .split(|c: char| c.is_whitespace() || matches!(c, '.' | '_' | '-'))
        .filter(|p| !p.is_empty())
        .take(2)
        .filter_map(|p| p.chars().next())
        .flat_map(char::to_uppercase)
        .collect();
    if out.is_empty() { "?".into() } else { out }
}

/// The checks' line: its symbol, its colour's name, and its words.
pub fn checks_line(pr: &PullRequestInfo) -> Option<(&'static str, &'static str, String)> {
    let summary = summarize_checks(&pr.checks)?;
    let (symbol, tone) = match summary.tone {
        Tone::Success => ("checkmark.circle.fill", "success"),
        Tone::Failure => ("xmark.circle.fill", "failure"),
        Tone::Pending => ("clock.fill", "pending"),
    };
    Some((symbol, tone, summary.text))
}

/// The review's line: its symbol, its colour's name ("secondary" for the text's own), and its words.
pub fn review_line(
    pr: &PullRequestInfo,
    section: Option<Section>,
) -> Option<(&'static str, &'static str, String)> {
    Some(match pr.review? {
        Review::Approved => (
            "checkmark.seal.fill",
            "success",
            match pr.approved_by.as_deref() {
                Some(names) if !names.is_empty() => format!("Approved by {}", names.join(", ")),
                _ => "Approved".into(),
            },
        ),
        Review::ChangesRequested => (
            "arrow.uturn.backward.circle.fill",
            "failure",
            "Changes Requested".into(),
        ),
        Review::Required => (
            "eye",
            "secondary",
            if section == Some(Section::Authored) {
                "Review required".into()
            } else {
                "Needs your review".into()
            },
        ),
    })
}

/// "3 comments · 1 unresolved".
pub fn comments_text(pr: &PullRequestInfo) -> String {
    let comments = if pr.comments == 1 {
        "1 comment".to_owned()
    } else {
        format!("{} comments", pr.comments)
    };
    if pr.unresolved_threads > 0 {
        format!("{comments} · {} unresolved", pr.unresolved_threads)
    } else {
        comments
    }
}

/// The files part after the line counts (" · 4 files"), or "" when it isn't known.
pub fn files_text(pr: &PullRequestInfo) -> String {
    match pr.changed_files {
        0 => String::new(),
        1 => " · 1 file".into(),
        n => format!(" · {n} files"),
    }
}

/// A document's kind and place ("Page · Engineering").
pub fn doc_place(item: &LiveItem) -> String {
    let doc = item.doc.as_ref();
    let place = doc
        .and_then(|d| d.place.clone())
        .unwrap_or_else(|| item.subtitle.clone());
    [doc.map(|d| d.kind.clone()).unwrap_or_default(), place]
        .into_iter()
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// When and by whom it was last edited ("Edited 2 hr ago by Mira Chen"), when it's known.
pub fn doc_edited(item: &LiveItem, now: i64) -> Option<String> {
    if item.updated_at == 0 {
        return None;
    }
    let by = item
        .doc
        .as_ref()
        .and_then(|d| d.edited_by.as_ref())
        .map_or_else(String::new, |who| format!(" by {who}"));
    Some(format!("Edited {}{by}", ago(item.updated_at, now)))
}
