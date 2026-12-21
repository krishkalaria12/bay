//! GitHub's pull requests (activity/github.ts): the queries, what their answers mean, stacks, and the checks' summary.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use crate::net::{array, number, opt_text, parse_time, ptr_str, text};
use crate::types::{
    CheckState, Filters, LiveError, LiveErrorKind, LiveItem, Mergeable, PullRequestCheck,
    PullRequestInfo, Review, Section, Stack,
};

const PR_FIELDS: &str = r"
  ... on PullRequest {
    id number title url isDraft updatedAt createdAt
    headRefName baseRefName mergeable reviewDecision
    additions deletions changedFiles
    repository { nameWithOwner }
    author { login avatarUrl(size: 64) }
    comments { totalCount }
    reviewThreads(first: 50) { nodes { isResolved } }
    commits(last: 1) {
      nodes { commit { statusCheckRollup { state contexts(first: 60) { nodes {
        __typename
        ... on CheckRun { name status conclusion detailsUrl }
        ... on StatusContext { context state targetUrl }
      } } } } }
    }
  }";

// The searches ask only for ids, and the details come in pages of DETAILS_PAGE fetched in parallel: one query for every
// PR's details timed out on GitHub's side for an account with ~60 authored PRs and ~130 review requests.
pub const GITHUB_QUERY: &str = r"query LiveFolder($authored: String!, $review: String!, $direct: String!) {
  viewer { login name avatarUrl(size: 64) }
  authored: search(query: $authored, type: ISSUE, first: 50) { nodes { ... on PullRequest { id } } }
  review: search(query: $review, type: ISSUE, first: 50) { nodes { ... on PullRequest { id } } }
  direct: search(query: $direct, type: ISSUE, first: 50) { nodes { ... on PullRequest { id } } }
}";

/// The details of a page of PRs; `state`, since a PR can close or merge between the searches and this query.
pub fn details_query() -> String {
    format!(
        "query LiveFolderDetails($ids: [ID!]!) {{ nodes(ids: $ids) {{ {PR_FIELDS} ... on PullRequest {{ state }} }} }}"
    )
}

pub const GITHUB_STATE_QUERY: &str = r"query LiveFolderGone($ids: [ID!]!) {
  nodes(ids: $ids) { ... on PullRequest { id state } }
}";

pub const VIEWER_QUERY: &str = "query { viewer { login name avatarUrl(size: 64) } }";

pub fn variables() -> Value {
    json!({
        "authored": "is:pr is:open author:@me archived:false sort:updated-desc",
        "review": "is:pr is:open review-requested:@me archived:false sort:updated-desc",
        "direct": "is:pr is:open user-review-requested:@me archived:false",
    })
}

/// A GitHub request's body (githubBody).
pub fn body(query: &str, variables: Value) -> String {
    json!({ "query": query, "variables": variables }).to_string()
}

/// What GitHub answered: the data, or the failure it answered with (githubAnswer).
pub fn github_answer(json: Value) -> Result<Value, LiveError> {
    if json.get("data").is_none_or(Value::is_null)
        && let Some(err) = array(&json, "errors").first()
    {
        let kind = if err["type"] == "RATE_LIMITED" {
            LiveErrorKind::RateLimited
        } else {
            LiveErrorKind::Other
        };
        return Err(LiveError::new(kind, text(err, "message")));
    }
    Ok(json)
}

pub fn check_state(c: &Value) -> CheckState {
    if c["__typename"] == "StatusContext" {
        return match c["state"].as_str() {
            Some("SUCCESS") => CheckState::Success,
            Some("FAILURE" | "ERROR") => CheckState::Failure,
            _ => CheckState::Pending,
        };
    }
    match c["status"].as_str() {
        Some("COMPLETED") => match c["conclusion"].as_str() {
            Some("SUCCESS") => CheckState::Success,
            Some("NEUTRAL" | "SKIPPED" | "STALE") => CheckState::Neutral,
            _ => CheckState::Failure,
        },
        Some("IN_PROGRESS") => CheckState::Pending,
        _ => CheckState::Queued,
    }
}

fn map_pr(raw: &Value, section: Section) -> LiveItem {
    let contexts = raw
        .pointer("/commits/nodes/0/commit/statusCheckRollup/contexts/nodes")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let checks = contexts
        .iter()
        .map(|c| {
            let run = c["__typename"] == "CheckRun";
            PullRequestCheck {
                name: text(c, if run { "name" } else { "context" }),
                state: check_state(c),
                url: opt_text(c, if run { "detailsUrl" } else { "targetUrl" }),
            }
        })
        .collect();
    let repo = ptr_str(raw, "/repository/nameWithOwner")
        .unwrap_or_default()
        .to_owned();
    let num = number(raw, "number");
    let unresolved = raw
        .pointer("/reviewThreads/nodes")
        .and_then(Value::as_array)
        .map_or(0, |n| {
            n.iter().filter(|t| t["isResolved"] != true).count() as u64
        });
    let pr = PullRequestInfo {
        number: num,
        repo: repo.clone(),
        author: ptr_str(raw, "/author/login").unwrap_or("ghost").to_owned(),
        author_avatar: ptr_str(raw, "/author/avatarUrl").map(str::to_owned),
        draft: raw["isDraft"].as_bool().unwrap_or(false),
        head_ref: text(raw, "headRefName"),
        base_ref: text(raw, "baseRefName"),
        review: match raw["reviewDecision"].as_str() {
            Some("APPROVED") => Some(Review::Approved),
            Some("CHANGES_REQUESTED") => Some(Review::ChangesRequested),
            Some("REVIEW_REQUIRED") => Some(Review::Required),
            _ => None,
        },
        mergeable: match raw["mergeable"].as_str() {
            Some("CONFLICTING") => Mergeable::Conflicting,
            Some("MERGEABLE") => Mergeable::Mergeable,
            _ => Mergeable::Unknown,
        },
        checks,
        comments: raw
            .pointer("/comments/totalCount")
            .and_then(Value::as_f64)
            .unwrap_or(0.)
            .max(0.) as u64,
        unresolved_threads: unresolved,
        additions: number(raw, "additions"),
        deletions: number(raw, "deletions"),
        changed_files: number(raw, "changedFiles"),
        approved_by: None,
        stack: None,
    };
    LiveItem {
        id: format!("github:{}", text(raw, "id")),
        source: "github".into(),
        url: text(raw, "url"),
        title: text(raw, "title"),
        subtitle: format!("{repo} #{num}"),
        icon: None,
        updated_at: parse_time(&text(raw, "updatedAt")),
        section: Some(section),
        pr: Some(pr),
        doc: None,
    }
}

fn nodes<'a>(data: &'a Value, key: &str) -> &'a [Value] {
    data.get(key).map_or(&[][..], |s| array(s, "nodes"))
}

/// The ids whose details the folder shows (GITHUB_DETAILS_QUERY), each once (detailIds).
pub fn detail_ids(json: &Value, filters: Filters) -> Vec<String> {
    let Some(data) = json.get("data").filter(|d| !d.is_null()) else {
        return Vec::new();
    };
    let (mut seen, mut out) = (HashSet::new(), Vec::new());
    for (on, key) in [
        (filters.authored, "authored"),
        (filters.review_requests, "review"),
    ] {
        if on {
            for n in nodes(data, key) {
                let id = text(n, "id");
                if !id.is_empty() && seen.insert(id.clone()) {
                    out.push(id);
                }
            }
        }
    }
    out
}

/// One details page's PRs (detailNodes).
pub fn detail_nodes(ids: &[String], res: &Value) -> Result<Vec<Value>, LiveError> {
    let errors = array(res, "errors");
    if let Some(lim) = errors.iter().find(|e| e["type"] == "RATE_LIMITED") {
        return Err(LiveError::new(
            LiveErrorKind::RateLimited,
            text(lim, "message"),
        ));
    }
    let fail = |err: Option<&Value>| {
        LiveError::other(
            err.or(errors.first())
                .and_then(|e| e["message"].as_str())
                .unwrap_or("Missing pull request details"),
        )
    };
    let Some(nodes) = res
        .pointer("/data/nodes")
        .and_then(Value::as_array)
        .filter(|n| n.len() == ids.len())
    else {
        return Err(fail(None));
    };
    let mut out = Vec::new();
    for (i, node) in nodes.iter().enumerate() {
        if !node.is_null() {
            out.push(node.clone());
            continue;
        }
        let err = errors.iter().find(|e| {
            let p = array(e, "path");
            p.first().and_then(Value::as_str) == Some("nodes")
                && p.get(1).and_then(Value::as_u64) == Some(i as u64)
        });
        if matches!(
            err.and_then(|e| e["type"].as_str()),
            Some("NOT_FOUND" | "FORBIDDEN")
        ) {
            continue;
        }
        return Err(fail(err));
    }
    Ok(out)
}

/// The search answer with each id replaced by its details (withDetails); closed/merged/deleted PRs drop out.
pub fn with_details(json: &Value, details: &[Value]) -> Value {
    let Some(data) = json.get("data").filter(|d| !d.is_null()) else {
        return json.clone();
    };
    let by_id: HashMap<&str, &Value> = details
        .iter()
        .filter(|d| d.get("number").is_some() && d["state"] == "OPEN")
        .filter_map(|d| Some((d["id"].as_str()?, d)))
        .collect();
    let mut out = json.clone();
    for key in ["authored", "review"] {
        let filled: Vec<Value> = nodes(data, key)
            .iter()
            .filter_map(|n| by_id.get(n["id"].as_str()?).map(|d| (*d).clone()))
            .collect();
        out["data"][key] = json!({ "nodes": filled });
    }
    out
}

/// The answer's PRs as items, in their sections (mapGithub).
pub fn map_github(json: &Value, filters: Filters) -> Vec<LiveItem> {
    let Some(data) = json.get("data").filter(|d| !d.is_null()) else {
        return Vec::new();
    };
    let direct: HashSet<&str> = nodes(data, "direct")
        .iter()
        .filter_map(|n| n["id"].as_str())
        .collect();
    let (mut out, mut seen) = (Vec::new(), HashSet::new());
    for (on, key, authored) in [
        (filters.authored, "authored", true),
        (filters.review_requests, "review", false),
    ] {
        if !on {
            continue;
        }
        for n in nodes(data, key) {
            let id = text(n, "id");
            if n.get("number").is_some() && seen.insert(id.clone()) {
                let sec = if authored {
                    Section::Authored
                } else if direct.contains(id.as_str()) {
                    Section::Review
                } else {
                    Section::Team
                };
                out.push(map_pr(n, sec));
            }
        }
    }
    with_stacks(out)
}

/// PRs whose bases are each other's heads, as stacks: their order bottom up (withStacks).
pub fn with_stacks(mut items: Vec<LiveItem>) -> Vec<LiveItem> {
    let by_head: HashMap<(&str, &str), usize> = items
        .iter()
        .enumerate()
        .filter_map(|(i, it)| {
            it.pr
                .as_ref()
                .map(|p| ((p.repo.as_str(), p.head_ref.as_str()), i))
        })
        .collect();
    let parent = |i: usize| -> Option<usize> {
        let p = items[i].pr.as_ref()?;
        by_head
            .get(&(p.repo.as_str(), p.base_ref.as_str()))
            .copied()
    };
    let mut stacks: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, it) in items.iter().enumerate() {
        if it.pr.is_none() {
            continue;
        }
        let (mut cur, mut visited) = (i, HashSet::new());
        while let Some(at) = parent(cur) {
            if !visited.insert(cur) || visited.contains(&at) {
                break;
            }
            cur = at;
        }
        stacks.entry(cur).or_default().push(i);
    }
    let mut info: HashMap<usize, Stack> = HashMap::new();
    for (bottom, mut members) in stacks {
        if members.len() < 2 {
            continue;
        }
        let limit = members.len();
        let depth = |mut i: usize| {
            let mut d = 1;
            while let Some(at) = parent(i) {
                if d > limit {
                    break;
                }
                d += 1;
                i = at;
            }
            d
        };
        members.sort_by_key(|&i| (depth(i), items[i].pr.as_ref().map_or(0, |p| p.number)));
        let stack_id = format!("stack:{}", items[bottom].id);
        for (pos, i) in members.iter().enumerate() {
            info.insert(
                *i,
                Stack {
                    id: stack_id.clone(),
                    position: pos + 1,
                    size: members.len(),
                },
            );
        }
    }
    for (i, it) in items.iter_mut().enumerate() {
        if let (Some(stack), Some(pr)) = (info.remove(&i), it.pr.as_mut()) {
            pr.stack = Some(stack);
        }
    }
    items
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Success,
    Failure,
    Pending,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckSummary {
    pub text: String,
    pub tone: Tone,
    pub success: usize,
    pub failure: usize,
    pub pending: usize,
}

/// What the checks say together (summarizeChecks).
pub fn summarize_checks(checks: &[PullRequestCheck]) -> Option<CheckSummary> {
    if checks.is_empty() {
        return None;
    }
    let count = |f: fn(CheckState) -> bool| checks.iter().filter(|c| f(c.state)).count();
    let failure = count(|s| s == CheckState::Failure);
    let pending = count(|s| matches!(s, CheckState::Pending | CheckState::Queued));
    let queued = count(|s| s == CheckState::Queued);
    let any_success = checks.iter().any(|c| c.state == CheckState::Success);
    let (text, tone) = if failure > 0 {
        let msg = if failure == 1 {
            "1 check is failing".into()
        } else {
            format!("{failure} checks are failing")
        };
        (msg, Tone::Failure)
    } else if queued > 0 && queued == pending && !any_success {
        ("Checks are queued".into(), Tone::Pending)
    } else if pending > 0 {
        ("Some checks haven't completed yet".into(), Tone::Pending)
    } else {
        ("All checks have passed".into(), Tone::Success)
    };
    Some(CheckSummary {
        text,
        tone,
        success: checks.len() - failure - pending,
        failure,
        pending,
    })
}

/// The one mark a PR's row shows (prBadge).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Badge {
    Conflict,
    Failing,
    ChangesRequested,
    Pending,
    Approved,
    Passed,
}

impl Badge {
    /// Its symbol (None: a dot), its colour's name in the live colours, and its tooltip (BADGES).
    pub fn spec(self) -> (Option<&'static str>, &'static str, &'static str) {
        match self {
            Badge::Conflict => (
                Some("exclamationmark.triangle.fill"),
                "conflict",
                "Merge conflicts",
            ),
            Badge::Failing => (Some("xmark.circle.fill"), "failure", "Checks are failing"),
            Badge::ChangesRequested => (
                Some("arrow.uturn.backward.circle.fill"),
                "failure",
                "Changes Requested",
            ),
            Badge::Pending => (None, "pending", "Some checks haven't completed yet"),
            Badge::Approved => (Some("checkmark.circle.fill"), "success", "Approved"),
            Badge::Passed => (Some("checkmark"), "success", "All checks have passed"),
        }
    }
}

pub fn pr_badge(pr: &PullRequestInfo) -> Option<Badge> {
    let tone = summarize_checks(&pr.checks).map(|s| s.tone);
    if pr.mergeable == Mergeable::Conflicting {
        Some(Badge::Conflict)
    } else if tone == Some(Tone::Failure) {
        Some(Badge::Failing)
    } else if pr.review == Some(Review::ChangesRequested) {
        Some(Badge::ChangesRequested)
    } else if tone == Some(Tone::Pending) {
        Some(Badge::Pending)
    } else if pr.review == Some(Review::Approved) {
        Some(Badge::Approved)
    } else {
        (tone == Some(Tone::Success)).then_some(Badge::Passed)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn fixture() -> Value {
        serde_json::from_str(include_str!("../fixtures/github.json")).unwrap()
    }

    fn all() -> Vec<Value> {
        let f = fixture();
        let mut all = f["data"]["authored"]["nodes"].as_array().unwrap().clone();
        all.extend(f["data"]["review"]["nodes"].as_array().unwrap().clone());
        all
    }

    fn pr(id: &str) -> Value {
        let mut n = all().into_iter().find(|n| n["id"] == id).unwrap();
        n["state"] = json!("OPEN");
        n
    }

    fn ids(n: usize) -> Vec<String> {
        all().iter().take(n).map(|n| text(n, "id")).collect()
    }

    fn kind(r: Result<Vec<Value>, LiveError>) -> &'static str {
        match r {
            Ok(_) => "ok",
            Err(e) if e.kind == LiveErrorKind::RateLimited => "rateLimited",
            Err(_) => "other",
        }
    }

    #[test]
    fn a_page_without_errors_returns_every_pr() {
        let ids = ids(3);
        let nodes: Vec<Value> = ids.iter().map(|i| pr(i)).collect();
        let kept = detail_nodes(&ids, &json!({ "data": { "nodes": nodes } })).unwrap();
        assert_eq!(kept.iter().map(|n| text(n, "id")).collect::<Vec<_>>(), ids);
    }

    #[test]
    fn a_field_error_keeps_the_pr_with_that_field_empty() {
        let ids = ids(2);
        let mut nodes: Vec<Value> = ids.iter().map(|i| pr(i)).collect();
        nodes[1]["commits"] = json!({ "nodes": [{ "commit": { "statusCheckRollup": null } }] });
        let errors = json!([{ "type": "FORBIDDEN", "message": "no checks", "path": ["nodes", 1, "commits", "nodes", 0, "commit", "statusCheckRollup"] }]);
        let kept = detail_nodes(
            &ids,
            &json!({ "data": { "nodes": nodes }, "errors": errors }),
        )
        .unwrap();
        assert_eq!(kept.len(), 2);
        let mut search = fixture();
        search["data"]["authored"] =
            json!({ "nodes": ids.iter().map(|id| json!({ "id": id })).collect::<Vec<_>>() });
        search["data"]["review"] = json!({ "nodes": [] });
        let items = map_github(&with_details(&search, &kept), Filters::ALL);
        let second = items
            .iter()
            .find(|it| it.id == format!("github:{}", ids[1]))
            .unwrap();
        assert!(second.pr.as_ref().unwrap().checks.is_empty());
    }

    #[test]
    fn a_pr_github_cant_find_or_wont_show_drops_out() {
        let ids = ids(3);
        for ty in ["NOT_FOUND", "FORBIDDEN"] {
            let mut nodes: Vec<Value> = ids.iter().map(|i| pr(i)).collect();
            nodes[1] = Value::Null;
            let res = json!({ "data": { "nodes": nodes }, "errors": [{ "type": ty, "message": ty, "path": ["nodes", 1] }] });
            let kept: Vec<String> = detail_nodes(&ids, &res)
                .unwrap()
                .iter()
                .map(|n| text(n, "id"))
                .collect();
            assert_eq!(kept, [ids[0].clone(), ids[2].clone()]);
        }
    }

    #[test]
    fn a_pr_lost_to_anything_else_fails_the_page() {
        let ids = ids(2);
        let lost = json!([pr(&ids[0]), null]);
        assert_eq!(
            kind(detail_nodes(
                &ids,
                &json!({ "data": { "nodes": lost }, "errors": [{ "type": "SERVICE_UNAVAILABLE", "message": "timeout", "path": ["nodes", 1] }] })
            )),
            "other"
        );
        assert_eq!(
            kind(detail_nodes(
                &ids,
                &json!({ "data": { "nodes": lost }, "errors": [{ "message": "Something went wrong" }] })
            )),
            "other"
        );
        assert_eq!(
            kind(detail_nodes(&ids, &json!({ "data": { "nodes": lost } }))),
            "other"
        );
        assert_eq!(
            kind(detail_nodes(
                &ids,
                &json!({ "data": { "nodes": [pr(&ids[0])] } })
            )),
            "other"
        );
        assert_eq!(kind(detail_nodes(&ids, &json!({ "data": null }))), "other");
        let all_there: Vec<Value> = ids.iter().map(|i| pr(i)).collect();
        assert_eq!(
            kind(detail_nodes(
                &ids,
                &json!({ "data": { "nodes": all_there }, "errors": [{ "type": "RATE_LIMITED", "message": "slow down" }] })
            )),
            "rateLimited"
        );
    }

    #[test]
    fn details_keep_the_searchs_order_and_drop_prs_that_closed() {
        let f = fixture();
        let ids = detail_ids(&f, Filters::ALL);
        assert_eq!(ids.iter().collect::<HashSet<_>>().len(), ids.len());
        let mut details: Vec<Value> = ids.iter().map(|i| pr(i)).rev().collect();
        details[0]["state"] = json!("MERGED");
        let closed = text(&details[0], "id");
        let mut search = f.clone();
        for key in ["authored", "review"] {
            let only_ids: Vec<Value> = f["data"][key]["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|n| json!({ "id": n["id"] }))
                .collect();
            search["data"][key] = json!({ "nodes": only_ids });
        }
        let items = map_github(&with_details(&search, &details), Filters::ALL);
        let before: Vec<(String, Option<Section>)> = map_github(&f, Filters::ALL)
            .into_iter()
            .filter(|it| it.id != format!("github:{closed}"))
            .map(|it| (it.id, it.section))
            .collect();
        let after: Vec<(String, Option<Section>)> =
            items.into_iter().map(|it| (it.id, it.section)).collect();
        assert_eq!(after, before);
    }
}
