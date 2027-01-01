//! GitLab merge requests (activity/gitlab.ts), on gitlab.com or a self-managed site: the person's own open ones and
//! the ones waiting on their review, each with its head pipeline. A personal access token with read_api reads them.

use std::collections::{HashMap, HashSet};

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
    match status.to_ascii_lowercase().as_str() {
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

/// Resolves a GitLab GraphQL relative pipeline `path` (e.g. `"/group/project/-/pipelines/77"`)
/// against the merge request's `web_url` origin, or passes through an absolute URL.
fn pipeline_url(mr_web_url: &str, path: &str) -> Option<String> {
    let path = path.trim();
    if path.is_empty() {
        return None;
    }
    if path.starts_with("https://") || path.starts_with("http://") {
        return Some(path.to_owned());
    }
    if path.starts_with('/')
        && let Some((scheme, rest)) = mr_web_url.split_once("://")
    {
        let authority = rest.split_once('/').map_or(rest, |(host, _)| host);
        if !authority.is_empty() {
            return Some(format!("{scheme}://{authority}{path}"));
        }
    }
    Some(path.to_owned())
}

fn project_from_url(url: &str) -> Option<String> {
    let path = url
        .split_once("://")
        .map_or(url, |(_, rest)| rest)
        .split_once('/')
        .map_or("", |(_, path)| path);
    let project = path
        .find("/-/merge_requests/")
        .map(|at| &path[..at])
        .unwrap_or("")
        .trim_matches('/');
    (!project.is_empty()).then(|| project.to_owned())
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

/// Head pipeline information returned by GitLab's GraphQL API (`headPipeline { status path }`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitlabPipeline {
    pub status: String,
    pub path: Option<String>,
}

/// What REST's list leaves out of a merge request: line counts, changed files, approvals and head pipeline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitlabStats {
    pub additions: u64,
    pub deletions: u64,
    /// `Some(n)` when GraphQL returned `diffStatsSummary` with `fileCount` (or explicitly `null` -> 0);
    /// `None` when omitted by an older GitLab server.
    pub changed_files: Option<u64>,
    pub approved: bool,
    pub approved_by: Vec<String>,
    /// `Some(Some(p))` when GraphQL returned a head pipeline, `Some(None)` when GraphQL confirmed
    /// `headPipeline: null`, `None` when the field was omitted by an older server.
    pub head_pipeline: Option<Option<GitlabPipeline>>,
}

impl GitlabStats {
    /// True when GraphQL supplied both changed-file count and head-pipeline state,
    /// so no per-MR REST detail fetch is needed.
    pub fn has_details(&self) -> bool {
        self.changed_files.is_some() && self.head_pipeline.is_some()
    }
}

/// Groups `(project_path, iid)` entries by `project_path` while preserving each entry's original index
/// and first-seen project order.
fn build_grouped_query<'a>(
    entries: impl IntoIterator<Item = (&'a str, u64)>,
    selection: &str,
) -> String {
    let quote = |s: &str| serde_json::to_string(s).unwrap_or_default();
    let mut projects: Vec<(&str, Vec<(usize, u64)>)> = Vec::new();
    let mut seen: HashMap<&str, usize> = HashMap::new();
    for (i, (project, iid)) in entries.into_iter().enumerate() {
        let idx = *seen.entry(project).or_insert_with(|| {
            let next = projects.len();
            projects.push((project, Vec::new()));
            next
        });
        projects[idx].1.push((i, iid));
    }
    let parts: Vec<String> = projects
        .into_iter()
        .enumerate()
        .map(|(p, (project, items))| {
            let mrs: Vec<String> = items
                .into_iter()
                .map(|(i, iid)| {
                    format!(
                        "m{i}: mergeRequest(iid: {}) {{ {selection} }}",
                        quote(&iid.to_string())
                    )
                })
                .collect();
            format!(
                "p{p}: project(fullPath: {}) {{ {} }}",
                quote(project),
                mrs.join(" ")
            )
        })
        .collect();
    format!("query {{ {} }}", parts.join(" "))
}

/// Extracts aliased merge request objects from either grouped (`data.p0.m0`) or flat (`data.m0.mergeRequest`)
/// GitLab GraphQL responses, in request order.
fn extract_aliased_mrs<'a>(answer: &'a Value, count: usize) -> Vec<Option<&'a Value>> {
    let mut by_index: Vec<Option<&'a Value>> = vec![None; count];
    let Some(data) = answer.get("data").and_then(Value::as_object) else {
        return by_index;
    };
    for (k, v) in data {
        if let Some(idx) = k.strip_prefix('m').and_then(|s| s.parse::<usize>().ok())
            && idx < count
        {
            by_index[idx] = v.get("mergeRequest").filter(|m| m.is_object());
        } else if k.starts_with('p')
            && let Some(proj) = v.as_object()
        {
            for (mk, mv) in proj {
                if let Some(idx) = mk.strip_prefix('m').and_then(|s| s.parse::<usize>().ok())
                    && idx < count
                    && mv.is_object()
                {
                    by_index[idx] = Some(mv);
                }
            }
        }
    }
    by_index
}

/// Returns true when GitLab rejected a GraphQL query for exceeding its complexity budget.
pub fn gitlab_is_complexity_error(answer: &Value) -> bool {
    answer
        .get("errors")
        .and_then(Value::as_array)
        .is_some_and(|errs| {
            errs.iter().any(|e| {
                e.get("message")
                    .and_then(Value::as_str)
                    .is_some_and(|m| m.to_ascii_lowercase().contains("complexity"))
            })
        })
}

/// One GraphQL query for a batch of merge requests' stats, changed files, approvals and head pipelines,
/// grouped by project path so each project is resolved once.
pub fn gitlab_stats_query(mrs: &[Value]) -> String {
    let projects: Vec<(String, u64)> = mrs
        .iter()
        .map(|mr| (project_of(mr), number(mr, "iid")))
        .collect();
    build_grouped_query(
        projects.iter().map(|(p, iid)| (p.as_str(), *iid)),
        "approved approvedBy { nodes { name } } diffStatsSummary { additions deletions fileCount } headPipeline { status path }",
    )
}

/// The answer to `gitlab_stats_query`, in the merge requests' order; None for one GitLab didn't answer for.
pub fn gitlab_stats(answer: &Value, count: usize) -> Vec<Option<GitlabStats>> {
    extract_aliased_mrs(answer, count)
        .into_iter()
        .map(|mr| {
            let mr = mr?;
            let (additions, deletions, changed_files) = match mr.get("diffStatsSummary") {
                Some(Value::Object(_)) => {
                    let diff = mr.get("diffStatsSummary").unwrap();
                    (
                        number(diff, "additions"),
                        number(diff, "deletions"),
                        diff.get("fileCount")
                            .and_then(Value::as_f64)
                            .map(|n| n.max(0.) as u64),
                    )
                }
                Some(Value::Null) => (0, 0, Some(0)),
                _ => (0, 0, None),
            };
            let head_pipeline = match mr.get("headPipeline") {
                Some(Value::Object(_)) => {
                    let p = mr.get("headPipeline").unwrap();
                    Some(Some(GitlabPipeline {
                        status: text(p, "status"),
                        path: opt_text(p, "path").or_else(|| opt_text(p, "webUrl")),
                    }))
                }
                Some(Value::Null) => Some(None),
                _ => None,
            };
            Some(GitlabStats {
                additions,
                deletions,
                changed_files,
                approved: mr.get("approved").and_then(Value::as_bool).unwrap_or(false),
                approved_by: mr
                    .get("approvedBy")
                    .map(|a| array(a, "nodes").iter().map(|n| text(n, "name")).collect())
                    .unwrap_or_default(),
                head_pipeline,
            })
        })
        .collect()
}

/// One GraphQL query for a batch of disappeared merge requests' current states (`merged`, `closed`, `opened`).
pub fn gitlab_gone_query(mrs: &[(&str, u64)]) -> String {
    build_grouped_query(mrs.iter().copied(), "state")
}

/// The answer to `gitlab_gone_query`, in the merge requests' order; None for one GitLab didn't answer for.
pub fn gitlab_gone_states(answer: &Value, count: usize) -> Vec<Option<String>> {
    extract_aliased_mrs(answer, count)
        .into_iter()
        .map(|mr| opt_text(mr?, "state"))
        .collect()
}

/// Extracts a GitLab project `fullPath` from a previously-fetched `LiveItem`, when available.
pub fn gitlab_item_project(item: &LiveItem) -> Option<String> {
    if let Some(repo) = item
        .pr
        .as_ref()
        .map(|p| p.repo.trim())
        .filter(|r| !r.is_empty())
    {
        return Some(repo.to_owned());
    }
    if let Some(repo) = project_from_url(&item.url) {
        return Some(repo);
    }
    item.subtitle
        .rsplit_once(" !")
        .map(|(repo, _)| repo.trim())
        .filter(|r| !r.is_empty())
        .map(str::to_owned)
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
    let web_url = text(mr, "web_url");
    let pipeline = mr.get("head_pipeline").filter(|p| p.is_object());
    let author = mr.get("author");
    let draft = mr
        .get("draft")
        .and_then(Value::as_bool)
        .or_else(|| mr.get("work_in_progress").and_then(Value::as_bool))
        .unwrap_or(false);
    let rest_changed = opt_text(mr, "changes_count").map(|c| {
        c.chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .parse()
            .unwrap_or(0)
    });
    let changed = stats
        .and_then(|s| s.changed_files)
        .or(rest_changed)
        .unwrap_or(0);
    let checks = if let Some(p) = pipeline {
        vec![PullRequestCheck {
            name: "Pipeline".into(),
            state: pipeline_state(&text(p, "status")),
            url: opt_text(p, "web_url"),
        }]
    } else if let Some(p) = stats
        .and_then(|s| s.head_pipeline.as_ref())
        .and_then(Option::as_ref)
    {
        vec![PullRequestCheck {
            name: "Pipeline".into(),
            state: pipeline_state(&p.status),
            url: p
                .path
                .as_deref()
                .and_then(|path| pipeline_url(&web_url, path)),
        }]
    } else {
        Vec::new()
    };
    LiveItem {
        id: format!("gitlab:{}!{iid}", number(mr, "project_id")),
        source: "gitlab".into(),
        url: web_url,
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
            checks,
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
    match state.to_ascii_lowercase().as_str() {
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
        assert_eq!(
            gitlab_gone("MERGED", Some(Section::Authored)),
            Some(CompletionState::Merged)
        );
        assert_eq!(
            gitlab_gone("CLOSED", Some(Section::Review)),
            Some(CompletionState::Closed)
        );
        assert_eq!(gitlab_ids("gitlab:42!12"), Some((42, 12)));
        assert_eq!(gitlab_ids("github:abc"), None);
    }

    #[test]
    fn graphql_stats_groups_by_project_and_maps_pipeline_and_file_count() {
        let mrs = vec![
            mr(json!({ "iid": 12, "references": { "full": "acme/infra/runners!12" } })),
            mr(json!({ "iid": 19, "references": { "full": "acme/infra/runners!19" } })),
            mr(json!({
                "iid": 3,
                "web_url": "https://gitlab.example.com/sub/acme/web/-/merge_requests/3",
                "references": { "full": "acme/web!3" }
            })),
        ];
        let query = gitlab_stats_query(&mrs);
        assert!(query.contains("p0: project(fullPath: \"acme/infra/runners\")"));
        assert!(query.contains("p1: project(fullPath: \"acme/web\")"));
        assert!(query.contains("fileCount"));
        assert!(query.contains("headPipeline { status path }"));

        let answer = json!({
            "data": {
                "p0": {
                    "m0": {
                        "approved": true,
                        "approvedBy": { "nodes": [{ "name": "Ada" }] },
                        "diffStatsSummary": { "additions": 40, "deletions": 12, "fileCount": 5 },
                        "headPipeline": { "status": "RUNNING", "path": "/acme/infra/runners/-/pipelines/77" }
                    },
                    "m1": {
                        "approved": false,
                        "approvedBy": { "nodes": [] },
                        "diffStatsSummary": null,
                        "headPipeline": null
                    }
                },
                "p1": {
                    "m2": {
                        "approved": false,
                        "approvedBy": { "nodes": [] },
                        "diffStatsSummary": { "additions": 7, "deletions": 2 },
                    }
                }
            }
        });
        let stats = gitlab_stats(&answer, 3);
        let s0 = stats[0].as_ref().unwrap();
        assert!(s0.has_details());
        assert_eq!(
            (s0.additions, s0.deletions, s0.changed_files),
            (40, 12, Some(5))
        );
        let item0 = map_gitlab(&mrs[0], Section::Authored, Some(s0));
        let pr0 = item0.pr.unwrap();
        assert_eq!(pr0.changed_files, 5);
        assert_eq!(pr0.review, Some(Review::Approved));
        assert_eq!(
            pr0.checks,
            [PullRequestCheck {
                name: "Pipeline".into(),
                state: CheckState::Pending,
                url: Some("https://gitlab.example.com/acme/infra/runners/-/pipelines/77".into()),
            }]
        );

        // Explicit null diffStatsSummary and null headPipeline count as complete (no REST fallback).
        let s1 = stats[1].as_ref().unwrap();
        assert!(s1.has_details());
        assert_eq!(s1.changed_files, Some(0));
        assert_eq!(s1.head_pipeline, Some(None));
        assert!(
            map_gitlab(&mrs[1], Section::Authored, Some(s1))
                .pr
                .unwrap()
                .checks
                .is_empty()
        );

        // Missing fileCount / headPipeline marks details incomplete so REST fallback runs.
        let s2 = stats[2].as_ref().unwrap();
        assert!(!s2.has_details());
        assert_eq!((s2.additions, s2.deletions), (7, 2));

        // Flat legacy format (`data.m0.mergeRequest`) also parses cleanly.
        let flat = json!({
            "data": {
                "m0": {
                    "mergeRequest": {
                        "approved": false,
                        "approvedBy": { "nodes": [] },
                        "diffStatsSummary": { "additions": 3, "deletions": 1, "fileCount": 2 },
                        "headPipeline": { "status": "SUCCESS", "path": "/sub/acme/web/-/pipelines/99" }
                    }
                }
            }
        });
        let flat_stats = gitlab_stats(&flat, 1);
        let item_flat = map_gitlab(&mrs[2], Section::Authored, flat_stats[0].as_ref());
        let pr_flat = item_flat.pr.unwrap();
        assert_eq!(pr_flat.changed_files, 2);
        assert_eq!(
            pr_flat.checks[0].url.as_deref(),
            Some("https://gitlab.example.com/sub/acme/web/-/pipelines/99")
        );
    }

    #[test]
    fn graphql_gone_query_and_complexity_detection() {
        let query = gitlab_gone_query(&[("acme/a", 1), ("acme/a", 2), ("acme/b", 3)]);
        assert!(query.contains("p0: project(fullPath: \"acme/a\")"));
        assert!(query.contains("p1: project(fullPath: \"acme/b\")"));
        let states = gitlab_gone_states(
            &json!({
                "data": {
                    "p0": { "m0": { "state": "merged" }, "m1": { "state": "closed" } },
                    "p1": { "m2": { "state": "opened" } }
                }
            }),
            3,
        );
        assert_eq!(
            states,
            vec![
                Some("merged".into()),
                Some("closed".into()),
                Some("opened".into()),
            ]
        );
        assert!(gitlab_is_complexity_error(&json!({
            "errors": [{ "message": "Query has complexity of 400, which exceeds max complexity of 250" }]
        })));
        assert!(!gitlab_is_complexity_error(&json!({
            "errors": [{ "message": "Field 'fileCount' doesn't exist" }]
        })));
    }
}
