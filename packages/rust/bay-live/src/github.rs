//! GitHub's pull requests (activity/github.ts): the queries, what their answers mean, stacks, and the checks' summary.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use crate::net::{array, number, opt_text, parse_time, text};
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

/// What GitHub answered: the data, or the failure it answered with (githubAnswer). An error beside data is the
/// answer's own to deal with.
pub fn github_answer(json: Value) -> Result<Value, LiveError> {
    let error = json.get("errors").and_then(|e| e.get(0));
    let has_data = json.get("data").is_some_and(|d| !d.is_null());
    if let Some(error) = error
        && !has_data
    {
        let kind = if error.get("type").and_then(Value::as_str) == Some("RATE_LIMITED") {
            LiveErrorKind::RateLimited
        } else {
            LiveErrorKind::Other
        };
        return Err(LiveError::new(kind, text(error, "message")));
    }
    Ok(json)
}

pub fn check_state(c: &Value) -> CheckState {
    if text(c, "__typename") == "StatusContext" {
        return match text(c, "state").as_str() {
            "SUCCESS" => CheckState::Success,
            "FAILURE" | "ERROR" => CheckState::Failure,
            _ => CheckState::Pending,
        };
    }
    let status = text(c, "status");
    if status != "COMPLETED" {
        return if status == "IN_PROGRESS" {
            CheckState::Pending
        } else {
            CheckState::Queued
        };
    }
    match c.get("conclusion").and_then(Value::as_str) {
        Some("SUCCESS") => CheckState::Success,
        Some("NEUTRAL" | "SKIPPED" | "STALE") => CheckState::Neutral,
        _ => CheckState::Failure,
    }
}

fn map_pr(raw: &Value, section: Section) -> LiveItem {
    let rollup = raw
        .get("commits")
        .and_then(|c| c.get("nodes"))
        .and_then(|n| n.get(0))
        .and_then(|n| n.get("commit"))
        .and_then(|c| c.get("statusCheckRollup"))
        .filter(|r| !r.is_null());
    let contexts = rollup
        .and_then(|r| r.get("contexts"))
        .map_or(&[][..], |c| array(c, "nodes"));
    let checks = contexts
        .iter()
        .map(|c| {
            let run = text(c, "__typename") == "CheckRun";
            PullRequestCheck {
                name: text(c, if run { "name" } else { "context" }),
                state: check_state(c),
                url: opt_text(c, if run { "detailsUrl" } else { "targetUrl" }),
            }
        })
        .collect();
    let repo = raw
        .get("repository")
        .map(|r| text(r, "nameWithOwner"))
        .unwrap_or_default();
    let author = raw.get("author").filter(|a| !a.is_null());
    let num = number(raw, "number");
    let pr = PullRequestInfo {
        number: num,
        repo: repo.clone(),
        author: author.map_or_else(|| "ghost".to_owned(), |a| text(a, "login")),
        author_avatar: author.and_then(|a| opt_text(a, "avatarUrl")),
        draft: raw.get("isDraft").and_then(Value::as_bool).unwrap_or(false),
        head_ref: text(raw, "headRefName"),
        base_ref: text(raw, "baseRefName"),
        review: match raw.get("reviewDecision").and_then(Value::as_str) {
            Some("APPROVED") => Some(Review::Approved),
            Some("CHANGES_REQUESTED") => Some(Review::ChangesRequested),
            Some("REVIEW_REQUIRED") => Some(Review::Required),
            _ => None,
        },
        mergeable: match text(raw, "mergeable").as_str() {
            "CONFLICTING" => Mergeable::Conflicting,
            "MERGEABLE" => Mergeable::Mergeable,
            _ => Mergeable::Unknown,
        },
        checks,
        comments: raw.get("comments").map_or(0, |c| number(c, "totalCount")),
        unresolved_threads: raw.get("reviewThreads").map_or(0, |t| {
            array(t, "nodes")
                .iter()
                .filter(|n| n.get("isResolved").and_then(Value::as_bool) != Some(true))
                .count() as u64
        }),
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

fn is_pr(n: &Value) -> bool {
    n.get("number").is_some()
}

fn nodes<'a>(data: &'a Value, key: &str) -> &'a [Value] {
    data.get(key).map_or(&[][..], |s| array(s, "nodes"))
}

/// The ids whose details the folder shows (GITHUB_DETAILS_QUERY), each once (detailIds).
pub fn detail_ids(json: &Value, filters: Filters) -> Vec<String> {
    let Some(data) = json.get("data").filter(|d| !d.is_null()) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let sections = [
        (filters.authored, "authored"),
        (filters.review_requests, "review"),
    ];
    for (on, key) in sections {
        if !on {
            continue;
        }
        for n in nodes(data, key) {
            let id = text(n, "id");
            if !id.is_empty() && seen.insert(id.clone()) {
                out.push(id);
            }
        }
    }
    out
}

/// One details page's PRs (detailNodes). A PR missing from a successful fetch counts as merged or reviewed, so a page
/// that may have lost PRs to a passing failure fails the refresh instead; a field error leaves the PR with that field
/// empty, and a PR GitHub can't find or won't show drops out.
pub fn detail_nodes(ids: &[String], res: &Value) -> Result<Vec<Value>, LiveError> {
    let errors = array(res, "errors");
    if let Some(limited) = errors
        .iter()
        .find(|e| e.get("type").and_then(Value::as_str) == Some("RATE_LIMITED"))
    {
        return Err(LiveError::new(
            LiveErrorKind::RateLimited,
            text(limited, "message"),
        ));
    }
    let fail = |error: Option<&Value>| {
        LiveError::other(
            error
                .or(errors.first())
                .and_then(|e| e.get("message").and_then(Value::as_str))
                .unwrap_or("Missing pull request details"),
        )
    };
    let nodes = res
        .get("data")
        .and_then(|d| d.get("nodes"))
        .and_then(Value::as_array);
    let Some(nodes) = nodes.filter(|n| n.len() == ids.len()) else {
        return Err(fail(None));
    };
    let mut out = Vec::new();
    for (i, node) in nodes.iter().enumerate() {
        if !node.is_null() {
            out.push(node.clone());
            continue;
        }
        let error = errors.iter().find(|e| {
            let path = array(e, "path");
            path.first().and_then(Value::as_str) == Some("nodes")
                && path.get(1).and_then(Value::as_u64) == Some(i as u64)
        });
        let kind = error.and_then(|e| e.get("type").and_then(Value::as_str));
        if matches!(kind, Some("NOT_FOUND" | "FORBIDDEN")) {
            continue;
        }
        return Err(fail(error));
    }
    Ok(out)
}

/// The search answer with each id replaced by its details (withDetails); an id without open details (closed, merged
/// or deleted between the two queries) drops out.
pub fn with_details(json: &Value, details: &[Value]) -> Value {
    let Some(data) = json.get("data").filter(|d| !d.is_null()) else {
        return json.clone();
    };
    let by_id: HashMap<String, &Value> = details
        .iter()
        .filter(|d| is_pr(d) && text(d, "state") == "OPEN")
        .map(|d| (text(d, "id"), d))
        .collect();
    let fill = |key: &str| -> Value {
        let filled: Vec<Value> = nodes(data, key)
            .iter()
            .filter_map(|n| by_id.get(&text(n, "id")).map(|d| (*d).clone()))
            .collect();
        json!({ "nodes": filled })
    };
    let mut data = data.clone();
    data["authored"] = fill("authored");
    data["review"] = fill("review");
    let mut out = json.clone();
    out["data"] = data;
    out
}

/// The answer's PRs as items, in their sections (mapGithub).
pub fn map_github(json: &Value, filters: Filters) -> Vec<LiveItem> {
    let Some(data) = json.get("data").filter(|d| !d.is_null()) else {
        return Vec::new();
    };
    let direct: HashSet<String> = nodes(data, "direct")
        .iter()
        .map(|n| text(n, "id"))
        .collect();
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    if filters.authored {
        for n in nodes(data, "authored") {
            if is_pr(n) && seen.insert(text(n, "id")) {
                out.push(map_pr(n, Section::Authored));
            }
        }
    }
    if filters.review_requests {
        for n in nodes(data, "review") {
            let id = text(n, "id");
            if is_pr(n) && seen.insert(id.clone()) {
                let section = if direct.contains(&id) {
                    Section::Review
                } else {
                    Section::Team
                };
                out.push(map_pr(n, section));
            }
        }
    }
    with_stacks(out)
}

/// PRs whose bases are each other's heads, as stacks: their order bottom up (withStacks).
pub fn with_stacks(items: Vec<LiveItem>) -> Vec<LiveItem> {
    let by_head: HashMap<String, usize> = items
        .iter()
        .enumerate()
        .filter_map(|(i, it)| {
            it.pr
                .as_ref()
                .map(|pr| (format!("{}:{}", pr.repo, pr.head_ref), i))
        })
        .collect();
    let parent = |i: usize| -> Option<usize> {
        let pr = items[i].pr.as_ref()?;
        by_head
            .get(&format!("{}:{}", pr.repo, pr.base_ref))
            .copied()
    };
    let bottom_of = |i: usize| {
        let mut cur = i;
        let mut visited = HashSet::new();
        let mut p = parent(cur);
        while let Some(at) = p {
            if visited.contains(&items[at].id) {
                break;
            }
            visited.insert(items[cur].id.clone());
            cur = at;
            p = parent(cur);
        }
        cur
    };
    let mut stacks: Vec<(usize, Vec<usize>)> = Vec::new();
    for (i, it) in items.iter().enumerate() {
        if it.pr.is_none() {
            continue;
        }
        let bottom = bottom_of(i);
        match stacks.iter_mut().find(|(b, _)| *b == bottom) {
            Some((_, members)) => members.push(i),
            None => stacks.push((bottom, vec![i])),
        }
    }
    let mut info: HashMap<usize, Stack> = HashMap::new();
    for (bottom, members) in &stacks {
        if members.len() < 2 {
            continue;
        }
        let depth = |i: usize| {
            let mut d = 1;
            let mut p = parent(i);
            while let Some(at) = p {
                if d > members.len() {
                    break;
                }
                d += 1;
                p = parent(at);
            }
            d
        };
        let mut ordered = members.clone();
        ordered.sort_by(|a, b| {
            depth(*a).cmp(&depth(*b)).then_with(|| {
                let n = |i: usize| items[i].pr.as_ref().map_or(0, |p| p.number);
                n(*a).cmp(&n(*b))
            })
        });
        for (pos, i) in ordered.iter().enumerate() {
            info.insert(
                *i,
                Stack {
                    id: format!("stack:{}", items[*bottom].id),
                    position: pos + 1,
                    size: ordered.len(),
                },
            );
        }
    }
    items
        .into_iter()
        .enumerate()
        .map(|(i, mut it)| {
            if let (Some(stack), Some(pr)) = (info.remove(&i), it.pr.as_mut()) {
                pr.stack = Some(stack);
            }
            it
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Success,
    Failure,
    Pending,
    Neutral,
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
    let count = |f: &dyn Fn(CheckState) -> bool| checks.iter().filter(|c| f(c.state)).count();
    let failure = count(&|s| s == CheckState::Failure);
    let pending = count(&|s| matches!(s, CheckState::Pending | CheckState::Queued));
    let queued = count(&|s| s == CheckState::Queued);
    let any_success = count(&|s| s == CheckState::Success) > 0;
    let success = checks.len() - failure - pending;
    let summary = |text: String, tone| CheckSummary {
        text,
        tone,
        success,
        failure,
        pending,
    };
    Some(if failure > 0 {
        summary(
            if failure == 1 {
                "1 check is failing".into()
            } else {
                format!("{failure} checks are failing")
            },
            Tone::Failure,
        )
    } else if queued > 0 && queued == pending && !any_success {
        summary("Checks are queued".into(), Tone::Pending)
    } else if pending > 0 {
        summary("Some checks haven't completed yet".into(), Tone::Pending)
    } else {
        summary("All checks have passed".into(), Tone::Success)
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
    if pr.mergeable == Mergeable::Conflicting {
        return Some(Badge::Conflict);
    }
    let tone = summarize_checks(&pr.checks).map(|s| s.tone);
    if tone == Some(Tone::Failure) {
        return Some(Badge::Failing);
    }
    if pr.review == Some(Review::ChangesRequested) {
        return Some(Badge::ChangesRequested);
    }
    if tone == Some(Tone::Pending) {
        return Some(Badge::Pending);
    }
    if pr.review == Some(Review::Approved) {
        return Some(Badge::Approved);
    }
    (tone == Some(Tone::Success)).then_some(Badge::Passed)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn fixture() -> Value {
        serde_json::from_str(include_str!(
            "../../../../apps/browser/src/activity/fixtures/github.json"
        ))
        .unwrap()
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

    #[test]
    fn maps_sections_checks_and_badges() {
        let items = map_github(&fixture(), Filters::ALL);
        let first = &items[0];
        assert_eq!(first.id, "github:PR_101");
        assert_eq!(first.subtitle, "acme/browser #101");
        assert_eq!(first.section, Some(Section::Authored));
        assert!(items.iter().any(|it| it.section == Some(Section::Review)));
        let only_mine = map_github(
            &fixture(),
            Filters {
                authored: true,
                review_requests: false,
            },
        );
        assert!(
            only_mine
                .iter()
                .all(|it| it.section == Some(Section::Authored))
        );
        let check = |state| PullRequestCheck {
            name: "x".into(),
            state,
            url: None,
        };
        assert_eq!(
            summarize_checks(&[check(CheckState::Success), check(CheckState::Failure)])
                .unwrap()
                .text,
            "1 check is failing"
        );
        assert_eq!(
            summarize_checks(&[check(CheckState::Queued)]).unwrap().text,
            "Checks are queued"
        );
        assert_eq!(
            summarize_checks(&[check(CheckState::Success), check(CheckState::Pending)])
                .unwrap()
                .tone,
            Tone::Pending
        );
        assert_eq!(
            summarize_checks(&[check(CheckState::Neutral)])
                .unwrap()
                .text,
            "All checks have passed"
        );
        let mut info = first.pr.clone().unwrap();
        info.checks = vec![check(CheckState::Success)];
        info.review = Some(Review::Approved);
        assert_eq!(pr_badge(&info), Some(Badge::Approved));
        info.mergeable = Mergeable::Conflicting;
        assert_eq!(pr_badge(&info), Some(Badge::Conflict));
    }

    #[test]
    fn stacks_order_bottom_up() {
        let pr = |id: &str, n: u64, head: &str, base: &str| LiveItem {
            id: id.into(),
            source: "github".into(),
            url: String::new(),
            title: id.into(),
            subtitle: String::new(),
            icon: None,
            updated_at: 0,
            section: Some(Section::Authored),
            pr: Some(PullRequestInfo {
                number: n,
                repo: "a/b".into(),
                author: "me".into(),
                author_avatar: None,
                draft: false,
                head_ref: head.into(),
                base_ref: base.into(),
                review: None,
                mergeable: Mergeable::Unknown,
                checks: vec![],
                comments: 0,
                unresolved_threads: 0,
                additions: 0,
                deletions: 0,
                changed_files: 0,
                approved_by: None,
                stack: None,
            }),
            doc: None,
        };
        let items = with_stacks(vec![
            pr("top", 3, "c", "b"),
            pr("lone", 9, "z", "main"),
            pr("bottom", 1, "a", "main"),
            pr("middle", 2, "b", "a"),
        ]);
        let pos = |id: &str| {
            items
                .iter()
                .find(|i| i.id == id)
                .unwrap()
                .pr
                .as_ref()
                .unwrap()
                .stack
                .clone()
        };
        assert_eq!(pos("bottom").map(|s| (s.position, s.size)), Some((1, 3)));
        assert_eq!(pos("middle").map(|s| s.position), Some(2));
        assert_eq!(pos("top").map(|s| s.id), Some("stack:bottom".into()));
        assert_eq!(pos("lone"), None);
    }
}
