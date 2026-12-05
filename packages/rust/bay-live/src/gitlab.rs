//! GitLab merge requests (activity/gitlab.ts), on gitlab.com or a self-managed site: the person's own open ones and
//! the ones waiting on their review, each with its head pipeline. A personal access token with read_api reads them.

use std::collections::HashSet;

use serde_json::Value;

use crate::net::{array, number, opt_text, parse_time, text};
use crate::types::{
    CheckState, CompletionState, LiveItem, Mergeable, PullRequestCheck, PullRequestInfo, Review,
    Section,
};

pub const GITLAB_SITE: &str = "https://gitlab.com";

/// A site as typed ("gitlab.example.com/", "https://gitlab.com") as its https base, or None if it isn't one.
pub fn gitlab_base(site: &str) -> Option<String> {
    let typed = site.trim().trim_end_matches('/');
    let typed = if typed.is_empty() { GITLAB_SITE } else { typed };
    let lower = typed.to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        &typed[8..]
    } else if lower.contains("://") {
        return None;
    } else {
        typed
    };
    if rest.contains(['?', '#', ' ']) {
        return None;
    }
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    if host.is_empty() {
        return None;
    }
    let path = path.trim_end_matches('/');
    let base = format!("https://{}", host.to_ascii_lowercase());
    Some(if path.is_empty() {
        base
    } else {
        format!("{base}/{path}")
    })
}

fn pipeline_state(status: &str) -> CheckState {
    match status {
        "success" => CheckState::Success,
        "failed" => CheckState::Failure,
        "running"
        | "pending"
        | "created"
        | "preparing"
        | "waiting_for_resource"
        | "waiting_for_callback" => CheckState::Pending,
        "scheduled" => CheckState::Queued,
        _ => CheckState::Neutral,
    }
}

/// The project's path, from its reference ("group/project!12") or its address.
fn project_of(mr: &Value) -> String {
    if let Some(full) = mr
        .get("references")
        .and_then(|r| r.get("full"))
        .and_then(Value::as_str)
        && let Some(at) = full.rfind('!')
    {
        return full[..at].to_owned();
    }
    let url = text(mr, "web_url");
    let path = url
        .split_once("://")
        .map_or(url.as_str(), |(_, rest)| rest)
        .split_once('/')
        .map_or("", |(_, path)| path);
    match path.find("/-/merge_requests/") {
        Some(at) => path[..at].to_owned(),
        None => path.to_owned(),
    }
}

/// What REST leaves out of a merge request: its line counts and who approved it (GitLab's GraphQL has both).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitlabStats {
    pub additions: u64,
    pub deletions: u64,
    pub approved: bool,
    pub approved_by: Vec<String>,
}

/// One GraphQL query for every merge request's stats, each under its own alias (m0, m1…).
pub fn gitlab_stats_query(mrs: &[Value]) -> String {
    let quote = |s: &str| serde_json::to_string(s).unwrap_or_default();
    let parts: Vec<String> = mrs
        .iter()
        .enumerate()
        .map(|(i, mr)| {
            format!(
                "m{i}: project(fullPath: {}) {{ mergeRequest(iid: {}) {{ approved approvedBy {{ nodes {{ name }} }} diffStatsSummary {{ additions deletions }} }} }}",
                quote(&project_of(mr)),
                quote(&number(mr, "iid").to_string())
            )
        })
        .collect();
    format!("query {{ {} }}", parts.join(" "))
}

/// The answer to gitlab_stats_query, in the merge requests' order; None for one GitLab didn't answer for.
pub fn gitlab_stats(answer: &Value, count: usize) -> Vec<Option<GitlabStats>> {
    let data = answer.get("data").filter(|d| d.is_object());
    (0..count)
        .map(|i| {
            let mr = data?
                .get(format!("m{i}"))?
                .get("mergeRequest")
                .filter(|m| m.is_object())?;
            let diff = mr.get("diffStatsSummary").filter(|d| d.is_object());
            Some(GitlabStats {
                additions: diff.map_or(0, |d| number(d, "additions")),
                deletions: diff.map_or(0, |d| number(d, "deletions")),
                approved: mr.get("approved").and_then(Value::as_bool).unwrap_or(false),
                approved_by: mr
                    .get("approvedBy")
                    .map(|a| array(a, "nodes").iter().map(|n| text(n, "name")).collect())
                    .unwrap_or_default(),
            })
        })
        .collect()
}

fn review(mr: &Value, stats: Option<&GitlabStats>) -> Option<Review> {
    let status = text(mr, "detailed_merge_status");
    if status == "requested_changes" {
        return Some(Review::ChangesRequested);
    }
    if stats.is_some_and(|s| s.approved && !s.approved_by.is_empty()) {
        return Some(Review::Approved);
    }
    (status == "not_approved").then_some(Review::Required)
}

fn mergeable(mr: &Value) -> Mergeable {
    let status = text(mr, "detailed_merge_status");
    if mr.get("has_conflicts").and_then(Value::as_bool) == Some(true)
        || status == "conflict"
        || status == "need_rebase"
    {
        return Mergeable::Conflicting;
    }
    if status == "mergeable" {
        Mergeable::Mergeable
    } else {
        Mergeable::Unknown
    }
}

/// A merge request as a live folder item, in the authored or the review section (mapGitlab).
pub fn map_gitlab(mr: &Value, section: Section, stats: Option<&GitlabStats>) -> LiveItem {
    let repo = project_of(mr);
    let iid = number(mr, "iid");
    let pipeline = mr.get("head_pipeline").filter(|p| p.is_object());
    let author = mr.get("author");
    let draft = mr
        .get("draft")
        .and_then(Value::as_bool)
        .or_else(|| mr.get("work_in_progress").and_then(Value::as_bool))
        .unwrap_or(false);
    let changed = opt_text(mr, "changes_count")
        .map(|c| {
            c.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
                .parse()
                .unwrap_or(0)
        })
        .unwrap_or(0);
    LiveItem {
        id: format!("gitlab:{}!{iid}", number(mr, "project_id")),
        source: "gitlab".into(),
        url: text(mr, "web_url"),
        title: text(mr, "title"),
        subtitle: format!("{repo} !{iid}"),
        icon: None,
        updated_at: parse_time(&text(mr, "updated_at")),
        section: Some(section),
        pr: Some(PullRequestInfo {
            number: iid,
            repo,
            author: author.map(|a| text(a, "name")).unwrap_or_default(),
            author_avatar: author.and_then(|a| opt_text(a, "avatar_url")),
            draft,
            head_ref: text(mr, "source_branch"),
            base_ref: text(mr, "target_branch"),
            review: review(mr, stats),
            mergeable: mergeable(mr),
            checks: pipeline
                .map(|p| {
                    vec![PullRequestCheck {
                        name: "Pipeline".into(),
                        state: pipeline_state(&text(p, "status")),
                        url: opt_text(p, "web_url"),
                    }]
                })
                .unwrap_or_default(),
            comments: number(mr, "user_notes_count"),
            unresolved_threads: u64::from(
                mr.get("blocking_discussions_resolved")
                    .and_then(Value::as_bool)
                    == Some(false),
            ),
            additions: stats.map_or(0, |s| s.additions),
            deletions: stats.map_or(0, |s| s.deletions),
            changed_files: changed,
            approved_by: stats
                .filter(|s| !s.approved_by.is_empty())
                .map(|s| s.approved_by.clone()),
            stack: None,
        }),
        doc: None,
    }
}

/// The authored list and the review list as one, a merge request in both shown once, as the person's own.
pub fn merge_gitlab_lists(authored: &[Value], review: &[Value]) -> Vec<(Value, Section)> {
    let seen: HashSet<u64> = authored.iter().map(|mr| number(mr, "id")).collect();
    authored
        .iter()
        .map(|mr| (mr.clone(), Section::Authored))
        .chain(
            review
                .iter()
                .filter(|mr| !seen.contains(&number(mr, "id")))
                .map(|mr| (mr.clone(), Section::Review)),
        )
        .collect()
}

/// What became of a merge request that left the lists: merged, closed, or reviewed (still open, no longer waiting).
pub fn gitlab_gone(state: &str, section: Option<Section>) -> Option<CompletionState> {
    match state {
        "merged" => Some(CompletionState::Merged),
        "closed" => Some(CompletionState::Closed),
        _ => (section == Some(Section::Review)).then_some(CompletionState::Reviewed),
    }
}

/// The project id and merge request number in an item's id ("gitlab:42!7").
pub fn gitlab_ids(item_id: &str) -> Option<(u64, u64)> {
    let (project, iid) = item_id.strip_prefix("gitlab:")?.split_once('!')?;
    let digits = |s: &str| {
        (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse().ok())
            .flatten()
    };
    Some((digits(project)?, digits(iid)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn mr(over: Value) -> Value {
        let mut base = json!({
            "id": 501, "iid": 12, "project_id": 42, "title": "Cache the runner images", "state": "opened",
            "updated_at": "2026-09-25T07:00:00Z",
            "web_url": "https://gitlab.example.com/acme/infra/runners/-/merge_requests/12",
            "source_branch": "cache", "target_branch": "main", "user_notes_count": 3,
            "author": { "name": "Octo Dev", "avatar_url": "https://gitlab.example.com/a.png" },
        });
        if let (Some(b), Value::Object(o)) = (base.as_object_mut(), over) {
            b.extend(o);
        }
        base
    }

    #[test]
    fn a_site_as_typed_becomes_its_https_base() {
        assert_eq!(gitlab_base("").as_deref(), Some("https://gitlab.com"));
        assert_eq!(
            gitlab_base("gitlab.example.com/").as_deref(),
            Some("https://gitlab.example.com")
        );
        assert_eq!(
            gitlab_base("https://code.example.com/gitlab").as_deref(),
            Some("https://code.example.com/gitlab")
        );
        assert_eq!(gitlab_base("http://gitlab.example.com"), None);
        assert_eq!(gitlab_base("https://gitlab.example.com/?x=1"), None);
    }

    #[test]
    fn a_merge_request_maps_to_a_pull_request_item() {
        let item = map_gitlab(
            &mr(
                json!({ "references": { "full": "acme/infra/runners!12" }, "detailed_merge_status": "not_approved", "head_pipeline": { "status": "failed", "web_url": "https://p" }, "changes_count": "1000+" }),
            ),
            Section::Authored,
            None,
        );
        assert_eq!(item.id, "gitlab:42!12");
        assert_eq!(item.subtitle, "acme/infra/runners !12");
        let pr = item.pr.unwrap();
        assert_eq!(pr.review, Some(Review::Required));
        assert_eq!(pr.mergeable, Mergeable::Unknown);
        assert_eq!(
            pr.checks,
            [PullRequestCheck {
                name: "Pipeline".into(),
                state: CheckState::Failure,
                url: Some("https://p".into())
            }]
        );
        assert_eq!(pr.changed_files, 1000);
        assert_eq!(
            map_gitlab(&mr(json!({})), Section::Review, None)
                .pr
                .unwrap()
                .repo,
            "acme/infra/runners"
        );
        assert_eq!(
            map_gitlab(
                &mr(json!({ "has_conflicts": true, "work_in_progress": true })),
                Section::Review,
                None
            )
            .pr
            .unwrap()
            .mergeable,
            Mergeable::Conflicting
        );
        assert!(
            map_gitlab(
                &mr(json!({ "work_in_progress": true })),
                Section::Review,
                None
            )
            .pr
            .unwrap()
            .draft
        );
        assert_eq!(
            map_gitlab(
                &mr(json!({ "head_pipeline": { "status": "manual", "web_url": "" } })),
                Section::Authored,
                None
            )
            .pr
            .unwrap()
            .checks[0]
                .state,
            CheckState::Neutral
        );
    }

    #[test]
    fn a_merge_request_in_both_lists_shows_once_as_the_persons_own() {
        let merged = merge_gitlab_lists(
            &[mr(json!({}))],
            &[mr(json!({})), mr(json!({ "id": 502, "iid": 13 }))],
        );
        let got: Vec<(u64, Section)> = merged.iter().map(|(m, s)| (number(m, "iid"), *s)).collect();
        assert_eq!(got, [(12, Section::Authored), (13, Section::Review)]);
    }

    #[test]
    fn what_became_of_one_that_left_the_lists() {
        assert_eq!(
            gitlab_gone("merged", Some(Section::Authored)),
            Some(CompletionState::Merged)
        );
        assert_eq!(
            gitlab_gone("closed", Some(Section::Review)),
            Some(CompletionState::Closed)
        );
        assert_eq!(
            gitlab_gone("opened", Some(Section::Review)),
            Some(CompletionState::Reviewed)
        );
        assert_eq!(gitlab_gone("opened", Some(Section::Authored)), None);
        assert_eq!(gitlab_ids("gitlab:42!12"), Some((42, 12)));
        assert_eq!(gitlab_ids("github:abc"), None);
    }

    #[test]
    fn graphql_fills_in_line_counts_and_who_approved() {
        let mrs = [
            mr(json!({ "references": { "full": "acme/infra/runners!12" } })),
            mr(json!({ "id": 502, "iid": 13, "references": { "full": "acme/\"odd\"!13" } })),
        ];
        let query = gitlab_stats_query(&mrs);
        assert!(
            query.contains(
                r#"m0: project(fullPath: "acme/infra/runners") { mergeRequest(iid: "12")"#
            )
        );
        assert!(query.contains(r#"m1: project(fullPath: "acme/\"odd\"")"#));
        let stats = gitlab_stats(
            &json!({ "data": {
            "m0": { "mergeRequest": { "approved": true, "approvedBy": { "nodes": [{ "name": "Ada" }, { "name": "Lin" }] }, "diffStatsSummary": { "additions": 40, "deletions": 2 } } },
            "m1": null,
        } }),
            2,
        );
        assert_eq!(
            stats,
            [
                Some(GitlabStats {
                    additions: 40,
                    deletions: 2,
                    approved: true,
                    approved_by: vec!["Ada".into(), "Lin".into()]
                }),
                None
            ]
        );
        let item = map_gitlab(&mrs[0], Section::Authored, stats[0].as_ref())
            .pr
            .unwrap();
        assert_eq!(item.review, Some(Review::Approved));
        assert_eq!(
            (item.additions, item.deletions, item.approved_by),
            (40, 2, Some(vec!["Ada".into(), "Lin".into()]))
        );
        assert_eq!(
            map_gitlab(
                &mr(json!({ "detailed_merge_status": "requested_changes" })),
                Section::Authored,
                stats[0].as_ref()
            )
            .pr
            .unwrap()
            .review,
            Some(Review::ChangesRequested)
        );
        assert_eq!(
            gitlab_stats(&json!({ "errors": [{ "message": "nope" }] }), 1),
            [None]
        );
    }
}
