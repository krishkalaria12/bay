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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::DocumentInfo;

    #[test]
    fn says_how_long_ago() {
        assert_eq!(ago(0, 30_000), "just now");
        assert_eq!(ago(0, 5 * MINUTE), "5 min ago");
        assert_eq!(ago(0, 125 * MINUTE), "2 hr ago");
        assert_eq!(ago(0, 30 * 60 * MINUTE), "yesterday");
        assert_eq!(ago(0, 80 * 60 * MINUTE), "3 days ago");
        assert_eq!(ago(10, 0), "just now");
    }

    #[test]
    fn initials_of_a_name() {
        assert_eq!(initials("octo-dev"), "OD");
        assert_eq!(initials("Mira Chen Li"), "MC");
        assert_eq!(initials(""), "?");
    }

    #[test]
    fn a_pull_requests_lines() {
        let item = &crate::github::map_github(
            &crate::github::tests::fixture(),
            crate::types::Filters::ALL,
        )[0];
        let mut info = item.pr.clone().unwrap();
        info.review = Some(Review::Required);
        assert_eq!(
            review_line(&info, Some(Section::Authored)).unwrap().2,
            "Review required"
        );
        assert_eq!(
            review_line(&info, Some(Section::Review)).unwrap().2,
            "Needs your review"
        );
        info.review = Some(Review::Approved);
        info.approved_by = Some(vec!["Ada".into(), "Lin".into()]);
        assert_eq!(review_line(&info, None).unwrap().2, "Approved by Ada, Lin");
        info.comments = 1;
        info.unresolved_threads = 2;
        assert_eq!(comments_text(&info), "1 comment · 2 unresolved");
        info.changed_files = 1;
        assert_eq!(files_text(&info), " · 1 file");
    }

    #[test]
    fn a_documents_lines() {
        let item = LiveItem {
            id: "notion:a".into(),
            source: "notion".into(),
            url: String::new(),
            title: "Roadmap".into(),
            subtitle: "Acme".into(),
            icon: None,
            updated_at: 1,
            section: None,
            pr: None,
            doc: Some(DocumentInfo {
                kind: "Page".into(),
                edited_by: Some("Mira".into()),
                place: None,
            }),
        };
        assert_eq!(doc_place(&item), "Page · Acme");
        assert_eq!(
            doc_edited(&item, 5 * MINUTE).as_deref(),
            Some("Edited 4 min ago by Mira")
        );
    }
}
