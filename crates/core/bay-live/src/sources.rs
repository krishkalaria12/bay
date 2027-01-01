//! The live sources (activity/sources.ts): each built-in service's fetch, and what became of the items that left.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::stream::{self, StreamExt};
use serde_json::{Value, json};

use crate::documents::{
    CONFLUENCE_CQL, DRIVE_QUERY, map_bitbucket, map_confluence, map_drive, map_notion,
    notion_search_body,
};
use crate::github::{
    GITHUB_QUERY, GITHUB_STATE_QUERY, body, detail_ids, detail_nodes, details_query, github_answer,
    map_github, variables, with_details,
};
use crate::gitlab::{
    gitlab_base, gitlab_gone, gitlab_gone_query, gitlab_gone_states, gitlab_ids,
    gitlab_is_complexity_error, gitlab_item_project, gitlab_stats, gitlab_stats_query, map_gitlab,
    merge_gitlab_lists,
};
use crate::net::{Endpoints, Http, Request, basic, encode_component, notion_headers, request};
use crate::types::{
    CompletionState, FolderKind, LiveAccount, LiveConfig, LiveError, LiveErrorKind, LiveFolder,
    LiveItem, Section,
};

/// How many PRs one details query asks for (DETAILS_PAGE).
pub const DETAILS_PAGE: usize = 10;

/// Maximum concurrent in-flight HTTP requests issued by a single source fan-out.
/// Matches standard per-origin HTTP/1.1 connection pools and prevents rate-limit bursts.
pub const MAX_CONCURRENT_REQUESTS: usize = 6;

/// Maximum merge requests batched into one GitLab GraphQL query.
pub const GITLAB_GRAPHQL_PAGE: usize = 50;

/// Minimum batch size when adaptively splitting a GitLab GraphQL query after a complexity error.
const GITLAB_GRAPHQL_MIN_PAGE: usize = 10;

fn is_transient_error(err: &LiveError) -> bool {
    err.kind == LiveErrorKind::Network
        || (err.kind == LiveErrorKind::Other && err.message.starts_with('5'))
}

/// A source's name, the kind of folder it fills, and the site its icon comes from (LiveSource).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceInfo {
    pub id: Cow<'static, str>,
    pub name: Cow<'static, str>,
    pub kind: FolderKind,
    pub site: Cow<'static, str>,
}

pub static SOURCES: [SourceInfo; 6] = [
    SourceInfo {
        id: Cow::Borrowed("github"),
        name: Cow::Borrowed("GitHub"),
        kind: FolderKind::PullRequests,
        site: Cow::Borrowed("https://github.com"),
    },
    SourceInfo {
        id: Cow::Borrowed("gitlab"),
        name: Cow::Borrowed("GitLab"),
        kind: FolderKind::PullRequests,
        site: Cow::Borrowed("https://gitlab.com"),
    },
    SourceInfo {
        id: Cow::Borrowed("bitbucket"),
        name: Cow::Borrowed("Bitbucket"),
        kind: FolderKind::PullRequests,
        site: Cow::Borrowed("https://bitbucket.org"),
    },
    SourceInfo {
        id: Cow::Borrowed("notion"),
        name: Cow::Borrowed("Notion"),
        kind: FolderKind::Documents,
        site: Cow::Borrowed("https://www.notion.so"),
    },
    SourceInfo {
        id: Cow::Borrowed("confluence"),
        name: Cow::Borrowed("Confluence"),
        kind: FolderKind::Documents,
        site: Cow::Borrowed("https://www.atlassian.com"),
    },
    SourceInfo {
        id: Cow::Borrowed("gdrive"),
        name: Cow::Borrowed("Google Drive"),
        kind: FolderKind::Documents,
        site: Cow::Borrowed("https://drive.google.com"),
    },
];

/// The sources a kind of folder can have (SOURCE_GROUPS).
pub fn sources_for(kind: FolderKind) -> &'static [&'static str] {
    match kind {
        FolderKind::PullRequests => &["github", "gitlab", "bitbucket"],
        FolderKind::Documents => &["notion", "confluence", "gdrive"],
        FolderKind::Feed => &["feed"],
    }
}

/// What knows the plugins' live sources: a source by its id, None for one no plugin has.
type PluginSources = fn(&str) -> Option<SourceInfo>;
static PLUGIN_SOURCES: OnceLock<PluginSources> = OnceLock::new();

/// Names the plugins' live sources (the app's plugin service, once at its start).
pub fn set_plugin_sources(find: PluginSources) {
    let _ = PLUGIN_SOURCES.set(find);
}

/// A source by id: one of Bay's own, or a plugin's (`plugin:…`), "A plugin" when it's gone (liveSource).
pub fn source_info(id: &str) -> SourceInfo {
    if id == "feed" {
        return SourceInfo {
            id: Cow::Borrowed("feed"),
            name: Cow::Borrowed("RSS or Atom feed"),
            kind: FolderKind::Feed,
            site: Cow::Borrowed(""),
        };
    }
    SOURCES
        .iter()
        .find(|s| s.id == id)
        .cloned()
        .or_else(|| PLUGIN_SOURCES.get().and_then(|find| find(id)))
        .unwrap_or(SourceInfo {
            id: Cow::Borrowed("plugin"),
            name: Cow::Borrowed("A plugin"),
            kind: FolderKind::Documents,
            site: Cow::Borrowed(""),
        })
}

/// Public feeds never use credentials, even when an account exists for another source.
pub fn requires_account(source: &str) -> bool {
    source != "feed"
}

/// What a fetch reaches: the network, the account and its secret.
pub struct SourceEnv<'a> {
    pub http: &'a dyn Http,
    pub endpoints: &'a Endpoints,
    /// The account's secret (Google Drive's: its access token, refreshed), None when it has none.
    pub secret: Result<Option<String>, LiveError>,
    pub accounts: &'a BTreeMap<String, LiveAccount>,
    pub config: &'a LiveConfig,
}

impl SourceEnv<'_> {
    fn secret(&self, source: &str) -> Result<String, LiveError> {
        self.secret.clone()?.ok_or_else(|| {
            let kind = if self.accounts.contains_key(source) {
                LiveErrorKind::SignedOut
            } else {
                LiveErrorKind::NotConfigured
            };
            LiveError::new(kind, "Not signed in")
        })
    }

    fn me(&self, source: &str) -> Result<&LiveAccount, LiveError> {
        self.accounts
            .get(source)
            .ok_or_else(|| LiveError::new(LiveErrorKind::SignedOut, "Not signed in"))
    }
}

/// One of Bay's own sources' items for the folder; a plugin's come from its plugin.
pub async fn fetch(
    source: &str,
    folder: &LiveFolder,
    env: &SourceEnv<'_>,
) -> Result<Vec<LiveItem>, LiveError> {
    match source {
        "github" => github(folder, env).await,
        "gitlab" => gitlab(folder, env).await,
        "bitbucket" => bitbucket(folder, env).await,
        "notion" => notion(env).await,
        "confluence" => confluence(env).await,
        "gdrive" => gdrive(env).await,
        _ => Err(LiveError::new(
            LiveErrorKind::NotConfigured,
            "The plugin is off",
        )),
    }
}

/// What became of a source's items that left the folder: merged, closed or reviewed. A source that can't say has none.
pub async fn resolve_gone(
    source: &str,
    items: &[LiveItem],
    env: &SourceEnv<'_>,
) -> Result<BTreeMap<String, CompletionState>, LiveError> {
    match source {
        "github" => github_gone(items, env).await,
        "gitlab" => gitlab_gone_all(items, env).await,
        _ => Ok(BTreeMap::new()),
    }
}

// MARK: GitHub

async fn github_graphql(
    env: &SourceEnv<'_>,
    token: &str,
    query: &str,
    vars: Value,
) -> Result<Value, LiveError> {
    let req = Request::post(env.endpoints.github_graphql(), body(query, vars))
        .header("Authorization", format!("Bearer {token}"))
        .header("Content-Type", "application/json");
    github_answer(request(env.http, req).await?)
}

async fn github(folder: &LiveFolder, env: &SourceEnv<'_>) -> Result<Vec<LiveItem>, LiveError> {
    let token = env.secret("github")?;
    let json = github_graphql(env, &token, GITHUB_QUERY, variables()).await?;
    let ids = detail_ids(&json, folder.filters);
    let query = details_query();
    let page = |ids: Vec<String>| {
        let (token, query) = (token.clone(), query.clone());
        async move {
            let res = github_graphql(env, &token, &query, json!({ "ids": ids })).await;
            res.and_then(|r| detail_nodes(&ids, &r))
        }
    };
    // Every page or none (a partial result would read as PRs gone); a page is small, so a failure is retried once.
    let pages = ids.chunks(DETAILS_PAGE).map(|ids| {
        let ids = ids.to_vec();
        async move {
            match page(ids.clone()).await {
                Err(e) if matches!(e.kind, LiveErrorKind::Other | LiveErrorKind::Network) => {
                    page(ids).await
                }
                other => other,
            }
        }
    });
    let mut details = Vec::new();
    let answers: Vec<_> = stream::iter(pages)
        .buffered(MAX_CONCURRENT_REQUESTS)
        .collect()
        .await;
    for answer in answers {
        details.extend(answer?);
    }
    Ok(map_github(&with_details(&json, &details), folder.filters))
}

async fn github_gone(
    items: &[LiveItem],
    env: &SourceEnv<'_>,
) -> Result<BTreeMap<String, CompletionState>, LiveError> {
    let prs: Vec<&LiveItem> = items.iter().filter(|it| it.source == "github").collect();
    let mut out = BTreeMap::new();
    if prs.is_empty() {
        return Ok(out);
    }
    let token = env.secret("github")?;
    let ids: Vec<&str> = prs
        .iter()
        .map(|it| it.id.trim_start_matches("github:"))
        .collect();
    let json = github_graphql(env, &token, GITHUB_STATE_QUERY, json!({ "ids": ids })).await?;
    let nodes = json
        .get("data")
        .and_then(|d| d.get("nodes"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for n in nodes.iter().filter(|n| n.is_object()) {
        let id = format!(
            "github:{}",
            n.get("id").and_then(Value::as_str).unwrap_or_default()
        );
        let Some(item) = prs.iter().find(|it| it.id == id) else {
            continue;
        };
        let state = match n.get("state").and_then(Value::as_str) {
            Some("MERGED") => CompletionState::Merged,
            Some("CLOSED") => CompletionState::Closed,
            // Still open but no longer awaiting you: you finished your review.
            _ if matches!(item.section, Some(Section::Review | Section::Team)) => {
                CompletionState::Reviewed
            }
            _ => continue,
        };
        out.insert(id, state);
    }
    Ok(out)
}

// MARK: Bitbucket Cloud

async fn bitbucket(folder: &LiveFolder, env: &SourceEnv<'_>) -> Result<Vec<LiveItem>, LiveError> {
    if !folder.filters.authored {
        return Ok(Vec::new());
    }
    let auth = basic(&env.config.bitbucket_user, &env.secret("bitbucket")?);
    let me = env.me("bitbucket")?;
    let base = env.endpoints.bitbucket();
    let list = request(
        env.http,
        Request::get(format!(
            "{base}/pullrequests/{}?state=OPEN&pagelen=50",
            encode_component(&me.login)
        ))
        .header("Authorization", auth.clone()),
    )
    .await?;
    let prs = list
        .get("values")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let rate_limited = AtomicBool::new(false);
    let items = prs.iter().map(|pr| {
        let (auth, base) = (auth.clone(), base.clone());
        let rate_limited = &rate_limited;
        async move {
            let repo = pr
                .get("destination")
                .and_then(|d| d.get("repository"))
                .and_then(|r| r.get("full_name"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let id = pr.get("id").map(Value::to_string).unwrap_or_default();
            let statuses =
                if repo.is_empty() || id.is_empty() || rate_limited.load(Ordering::Relaxed) {
                    None
                } else {
                    match request(
                        env.http,
                        Request::get(format!(
                            "{base}/repositories/{repo}/pullrequests/{id}/statuses?pagelen=50"
                        ))
                        .header("Authorization", auth),
                    )
                    .await
                    {
                        Ok(val) => Some(val),
                        Err(e) => {
                            if e.kind == LiveErrorKind::RateLimited {
                                rate_limited.store(true, Ordering::Relaxed);
                            }
                            None
                        }
                    }
                };
            map_bitbucket(pr, statuses.as_ref())
        }
    });
    Ok(stream::iter(items)
        .buffered(MAX_CONCURRENT_REQUESTS)
        .collect()
        .await)
}

// MARK: GitLab

struct GitlabAccess {
    api: String,
    graphql: String,
    token: String,
}

fn gitlab_access(env: &SourceEnv<'_>) -> Result<GitlabAccess, LiveError> {
    let base = gitlab_base(&env.config.gitlab_site)
        .ok_or_else(|| LiveError::new(LiveErrorKind::NotConfigured, "No GitLab site"))?;
    Ok(GitlabAccess {
        api: env.endpoints.gitlab(&base),
        graphql: env.endpoints.gitlab_graphql(&base),
        token: env.secret("gitlab")?,
    })
}

/// Retries for transient network/5xx errors on a single batched GitLab GraphQL POST
/// (far cheaper than exploding into N REST fallback requests on a lossy connection).
const GITLAB_GRAPHQL_TRANSIENT_RETRIES: usize = 2;

async fn gitlab_graphql_post(
    env: &SourceEnv<'_>,
    access: &GitlabAccess,
    query: String,
) -> Result<Value, LiveError> {
    let body = json!({ "query": query }).to_string();
    let mut attempt = 0;
    loop {
        let res = request(
            env.http,
            Request::post(access.graphql.clone(), body.clone())
                .header("Authorization", format!("Bearer {}", access.token))
                .header("Content-Type", "application/json"),
        )
        .await;
        match res {
            Err(e) if attempt < GITLAB_GRAPHQL_TRANSIENT_RETRIES && is_transient_error(&e) => {
                attempt += 1;
            }
            other => return other,
        }
    }
}

/// Runs a batched GitLab GraphQL query for one chunk, adaptively splitting on complexity errors
/// and short-circuiting on HTTP 429 rate limits.
async fn gitlab_graphql_chunk<T, R>(
    env: &SourceEnv<'_>,
    access: &GitlabAccess,
    chunk: &[T],
    rate_limited: &AtomicBool,
    build_query: &impl Fn(&[T]) -> String,
    parse: &impl Fn(&Value, usize) -> Vec<Option<R>>,
) -> Vec<Option<R>> {
    let mut out: Vec<Option<R>> = (0..chunk.len()).map(|_| None).collect();
    let mut pending: Vec<(usize, usize)> = vec![(0, chunk.len())];
    while let Some((start, end)) = pending.pop() {
        if rate_limited.load(Ordering::Relaxed) || start >= end {
            continue;
        }
        let slice = &chunk[start..end];
        let query = build_query(slice);
        match gitlab_graphql_post(env, access, query).await {
            Ok(answer) => {
                let parsed = parse(&answer, slice.len());
                let any_some = parsed.iter().any(Option::is_some);
                if !any_some
                    && slice.len() > GITLAB_GRAPHQL_MIN_PAGE
                    && gitlab_is_complexity_error(&answer)
                {
                    let mid = start + slice.len() / 2;
                    pending.push((mid, end));
                    pending.push((start, mid));
                    continue;
                }
                for (offset, val) in parsed.into_iter().enumerate() {
                    out[start + offset] = val;
                }
            }
            Err(e) => {
                if e.kind == LiveErrorKind::RateLimited {
                    rate_limited.store(true, Ordering::Relaxed);
                }
            }
        }
    }
    out
}

async fn gitlab(folder: &LiveFolder, env: &SourceEnv<'_>) -> Result<Vec<LiveItem>, LiveError> {
    let access = gitlab_access(env)?;
    let me = env.me("gitlab")?;
    let list = |query: String| {
        let req = Request::get(format!(
            "{}/merge_requests?state=opened&per_page=50&{query}",
            access.api
        ))
        .header("PRIVATE-TOKEN", access.token.clone());
        async move {
            let answer = request(env.http, req).await?;
            Ok::<_, LiveError>(answer.as_array().cloned().unwrap_or_default())
        }
    };
    let authored = async {
        if folder.filters.authored {
            list("scope=created_by_me".into()).await
        } else {
            Ok(Vec::new())
        }
    };
    let review = async {
        if folder.filters.review_requests {
            list(format!(
                "scope=all&reviewer_username={}",
                encode_component(&me.login)
            ))
            .await
        } else {
            Ok(Vec::new())
        }
    };
    let (authored, review) = futures::join!(authored, review);
    let lists = merge_gitlab_lists(&authored?, &review?);
    if lists.is_empty() {
        return Ok(Vec::new());
    }

    // Batched GraphQL fetches line counts, changed files, approvals and head pipelines in 1-2 requests
    // instead of N individual REST detail calls.
    let mrs: Vec<Value> = lists.iter().map(|(mr, _)| mr.clone()).collect();
    let rate_limited = AtomicBool::new(false);
    let stats_chunks: Vec<Vec<Option<_>>> =
        stream::iter(mrs.chunks(GITLAB_GRAPHQL_PAGE).map(|chunk| {
            gitlab_graphql_chunk(
                env,
                &access,
                chunk,
                &rate_limited,
                &gitlab_stats_query,
                &gitlab_stats,
            )
        }))
        .buffered(MAX_CONCURRENT_REQUESTS)
        .collect()
        .await;
    let stats: Vec<Option<_>> = stats_chunks.into_iter().flatten().collect();

    // Graceful, concurrency-bounded REST fallback only for MRs where GraphQL failed or omitted
    // detail fields (e.g. older self-managed GitLab), and never when already rate-limited.
    let mut full: Vec<Option<Value>> = vec![None; lists.len()];
    if !rate_limited.load(Ordering::Relaxed) {
        let missing: Vec<usize> = (0..lists.len())
            .filter(|&i| {
                stats
                    .get(i)
                    .and_then(Option::as_ref)
                    .is_none_or(|s| !s.has_details())
            })
            .collect();
        if !missing.is_empty() {
            let fallback: Vec<(usize, Option<Value>)> =
                stream::iter(missing.into_iter().map(|i| {
                    let mr = &lists[i].0;
                    let project_id = mr
                        .get("project_id")
                        .map(Value::to_string)
                        .unwrap_or_default();
                    let iid = mr.get("iid").map(Value::to_string).unwrap_or_default();
                    let rate_limited = &rate_limited;
                    let access = &access;
                    async move {
                        if rate_limited.load(Ordering::Relaxed) {
                            return (i, None);
                        }
                        let req = Request::get(format!(
                            "{}/projects/{project_id}/merge_requests/{iid}",
                            access.api
                        ))
                        .header("PRIVATE-TOKEN", access.token.clone());
                        match request(env.http, req).await {
                            Ok(val) => (i, Some(val)),
                            Err(e) => {
                                if e.kind == LiveErrorKind::RateLimited {
                                    rate_limited.store(true, Ordering::Relaxed);
                                }
                                (i, None)
                            }
                        }
                    }
                }))
                .buffered(MAX_CONCURRENT_REQUESTS)
                .collect()
                .await;
            for (i, mr) in fallback {
                full[i] = mr;
            }
        }
    }

    Ok(lists
        .iter()
        .enumerate()
        .map(|(i, (mr, section))| {
            let mr = full[i].as_ref().unwrap_or(mr);
            map_gitlab(mr, *section, stats.get(i).and_then(Option::as_ref))
        })
        .collect())
}

async fn gitlab_gone_all(
    items: &[LiveItem],
    env: &SourceEnv<'_>,
) -> Result<BTreeMap<String, CompletionState>, LiveError> {
    let gone: Vec<(&LiveItem, (u64, u64))> = items
        .iter()
        .filter(|it| it.source == "gitlab")
        .filter_map(|it| gitlab_ids(&it.id).map(|ids| (it, ids)))
        .collect();
    if gone.is_empty() {
        return Ok(BTreeMap::new());
    }
    let access = gitlab_access(env)?;
    let rate_limited = AtomicBool::new(false);
    let mut out = BTreeMap::new();

    // Partition into items with a known project fullPath (batched via GraphQL) and any without (REST fallback).
    let mut gql_entries: Vec<(&LiveItem, (u64, u64), String)> = Vec::new();
    let mut rest_fallback: Vec<(&LiveItem, (u64, u64))> = Vec::new();
    for (item, ids) in gone {
        if let Some(project) = gitlab_item_project(item) {
            gql_entries.push((item, ids, project));
        } else {
            rest_fallback.push((item, ids));
        }
    }

    if !gql_entries.is_empty() {
        let state_chunks: Vec<Vec<Option<String>>> =
            stream::iter(gql_entries.chunks(GITLAB_GRAPHQL_PAGE).map(|chunk| {
                gitlab_graphql_chunk(
                    env,
                    &access,
                    chunk,
                    &rate_limited,
                    &|slice: &[(&LiveItem, (u64, u64), String)]| {
                        let pairs: Vec<(&str, u64)> = slice
                            .iter()
                            .map(|(_, (_, iid), proj)| (proj.as_str(), *iid))
                            .collect();
                        gitlab_gone_query(&pairs)
                    },
                    &gitlab_gone_states,
                )
            }))
            .buffered(MAX_CONCURRENT_REQUESTS)
            .collect()
            .await;

        for ((item, ids, _), state) in gql_entries
            .into_iter()
            .zip(state_chunks.into_iter().flatten())
        {
            if let Some(state) = state {
                if let Some(completed) = gitlab_gone(&state, item.section) {
                    out.insert(item.id.clone(), completed);
                }
            } else {
                rest_fallback.push((item, ids));
            }
        }
    }

    if !rest_fallback.is_empty() && !rate_limited.load(Ordering::Relaxed) {
        let answers: Vec<Option<(String, CompletionState)>> =
            stream::iter(rest_fallback.into_iter().map(|(item, (project, iid))| {
                let rate_limited = &rate_limited;
                let access = &access;
                async move {
                    if rate_limited.load(Ordering::Relaxed) {
                        return None;
                    }
                    let req = Request::get(format!(
                        "{}/projects/{project}/merge_requests/{iid}",
                        access.api
                    ))
                    .header("PRIVATE-TOKEN", access.token.clone());
                    let mr = match request(env.http, req).await {
                        Ok(val) => val,
                        Err(e) => {
                            if e.kind == LiveErrorKind::RateLimited {
                                rate_limited.store(true, Ordering::Relaxed);
                            }
                            return None;
                        }
                    };
                    let state = mr.get("state").and_then(Value::as_str)?;
                    gitlab_gone(state, item.section).map(|s| (item.id.clone(), s))
                }
            }))
            .buffered(MAX_CONCURRENT_REQUESTS)
            .collect()
            .await;
        out.extend(answers.into_iter().flatten());
    }

    Ok(out)
}

// MARK: Notion, Confluence, Google Drive

async fn notion(env: &SourceEnv<'_>) -> Result<Vec<LiveItem>, LiveError> {
    let token = env.secret("notion")?;
    let base = env.endpoints.notion();
    let pages = request(
        env.http,
        notion_headers(
            Request::post(format!("{base}/search"), notion_search_body().to_string()),
            &token,
        ),
    );
    let users = request(
        env.http,
        notion_headers(Request::get(format!("{base}/users?page_size=100")), &token),
    );
    let (pages, users) = futures::join!(pages, users);
    let workspace = env.accounts.get("notion").and_then(|a| a.name.clone());
    Ok(map_notion(
        &pages?,
        users.ok().as_ref(),
        workspace.as_deref(),
    ))
}

async fn confluence(env: &SourceEnv<'_>) -> Result<Vec<LiveItem>, LiveError> {
    let site = &env.config.confluence_site;
    if site.is_empty() {
        return Err(LiveError::new(
            LiveErrorKind::NotConfigured,
            "No Confluence site",
        ));
    }
    let auth = basic(&env.config.confluence_email, &env.secret("confluence")?);
    let url = format!(
        "{}/wiki/rest/api/content/search?limit=30&expand=space,history.lastUpdated&cql={}",
        env.endpoints.confluence(site),
        encode_component(CONFLUENCE_CQL)
    );
    let json = request(env.http, Request::get(url).header("Authorization", auth)).await?;
    Ok(map_confluence(&json, site))
}

async fn gdrive(env: &SourceEnv<'_>) -> Result<Vec<LiveItem>, LiveError> {
    let token = env.secret("gdrive")?;
    let query = DRIVE_QUERY
        .iter()
        .map(|(k, v)| format!("{k}={}", encode_component(v)))
        .collect::<Vec<_>>()
        .join("&");
    let json = request(
        env.http,
        Request::get(format!("{}/files?{query}", env.endpoints.drive()))
            .header("Authorization", format!("Bearer {token}")),
    )
    .await?;
    Ok(map_drive(&json))
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::RefCell;

    use futures::FutureExt;
    use futures::executor::block_on;
    use futures::future::LocalBoxFuture;

    use super::*;
    use crate::net::Response;
    use crate::types::Filters;

    /// The mock server's answers (activity/fixtures/mock-server.mjs), with the requests kept.
    pub struct Mock {
        pub asked: RefCell<Vec<Request>>,
        /// A details page that fails once, for the retry.
        pub fail_details_once: RefCell<bool>,
        /// The PRs GitHub says merged.
        pub merged: Vec<String>,
    }

    impl Mock {
        pub fn new() -> Self {
            Self {
                asked: RefCell::new(Vec::new()),
                fail_details_once: RefCell::new(false),
                merged: Vec::new(),
            }
        }

        fn answer(&self, req: &Request) -> Response {
            let gh = crate::github::tests::fixture();
            let path = req.url.split_once("://").map_or("", |(_, r)| r);
            let path = &path[path.find('/').unwrap_or(0)..];
            let path = path.split('?').next().unwrap_or_default();
            let auth = req.header_value("Authorization").unwrap_or_default();
            let ok = |v: Value| Response::json(200, &v);
            match path {
                "/github/graphql" => {
                    if auth != "Bearer mock-token" {
                        return Response::json(401, &json!({ "message": "Bad credentials" }));
                    }
                    let body: Value =
                        serde_json::from_str(req.body.as_deref().unwrap_or("{}")).unwrap();
                    let query = body["query"].as_str().unwrap_or_default();
                    let ids: Vec<String> = body["variables"]["ids"]
                        .as_array()
                        .map(|a| a.iter().map(|v| v.as_str().unwrap().to_owned()).collect())
                        .unwrap_or_default();
                    let all: Vec<Value> = ["authored", "review"]
                        .iter()
                        .flat_map(|k| gh["data"][*k]["nodes"].as_array().unwrap().clone())
                        .collect();
                    if query.contains("LiveFolderDetails") {
                        if self.fail_details_once.replace(false) {
                            return Response::json(502, &json!({ "message": "Server Error" }));
                        }
                        let nodes: Vec<Value> = ids
                            .iter()
                            .map(|id| {
                                all.iter().find(|n| n["id"] == id.as_str()).map_or(
                                    Value::Null,
                                    |n| {
                                        let mut n = n.clone();
                                        n["state"] = json!(if self.merged.contains(id) {
                                            "MERGED"
                                        } else {
                                            "OPEN"
                                        });
                                        n
                                    },
                                )
                            })
                            .collect();
                        return ok(json!({ "data": { "nodes": nodes } }));
                    }
                    if query.contains("LiveFolderGone") {
                        let nodes: Vec<Value> = ids.iter().map(|id| json!({ "id": id, "state": if self.merged.contains(id) { "MERGED" } else { "OPEN" } })).collect();
                        return ok(json!({ "data": { "nodes": nodes } }));
                    }
                    if !query.contains("search(") {
                        return ok(json!({ "data": { "viewer": gh["data"]["viewer"] } }));
                    }
                    let mut search = gh.clone();
                    for key in ["authored", "review", "direct"] {
                        let kept: Vec<Value> = search["data"][key]["nodes"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .filter(|n| !self.merged.iter().any(|m| n["id"] == m.as_str()))
                            .cloned()
                            .collect();
                        search["data"][key]["nodes"] = json!(kept);
                    }
                    ok(search)
                }
                p if p.starts_with("/notion/") => {
                    if auth != "Bearer mock-notion" {
                        return Response::json(401, &json!({}));
                    }
                    let name = match p {
                        "/notion/v1/users/me" => "notion-me",
                        "/notion/v1/users" => "notion-users",
                        _ => "notion-search",
                    };
                    ok(crate::documents::tests::fixture(name))
                }
                "/confluence/wiki/rest/api/user/current" => {
                    ok(json!({ "accountId": "acc-1", "displayName": "Octo Dev" }))
                }
                "/confluence/wiki/rest/api/content/search" => {
                    ok(crate::documents::tests::fixture("confluence-search"))
                }
                "/google/drive/v3/files" => ok(crate::documents::tests::fixture("drive")),
                "/gitlab/api/v4/user" => {
                    ok(json!({ "id": 9, "username": "octo", "name": "Octo Dev" }))
                }
                p if p.starts_with("/gitlab/") => {
                    if req.header_value("PRIVATE-TOKEN") != Some("glpat-mock") {
                        return Response::json(401, &json!({}));
                    }
                    let mr = json!({ "id": 501, "iid": 12, "project_id": 42, "title": "GitLab: cache the runner images", "state": "opened", "draft": false, "updated_at": "2026-09-25T07:00:00Z", "web_url": "https://gitlab.com/acme/runners/-/merge_requests/12", "source_branch": "cache", "target_branch": "main", "user_notes_count": 3, "has_conflicts": false, "detailed_merge_status": "not_approved", "author": { "name": "Octo Dev" }, "references": { "full": "acme/runners!12" } });
                    match p {
                        "/gitlab/api/v4/merge_requests" => {
                            ok(if req.url.contains("scope=created_by_me") {
                                json!([mr])
                            } else {
                                json!([])
                            })
                        }
                        "/gitlab/api/v4/projects/42/merge_requests/12" => {
                            let mut full = mr.clone();
                            full["head_pipeline"] = json!({ "status": "running", "web_url": "https://gitlab.com/acme/runners/-/pipelines/77" });
                            full["changes_count"] = json!("4");
                            ok(full)
                        }
                        _ => Response::json(404, &json!({})),
                    }
                }
                _ => Response::json(404, &json!({ "message": format!("No fixture for {path}") })),
            }
        }
    }

    impl Http for Mock {
        fn send(&self, request: Request) -> LocalBoxFuture<'_, Result<Response, ()>> {
            let answer = self.answer(&request);
            self.asked.borrow_mut().push(request);
            async move { Ok(answer) }.boxed_local()
        }
    }

    pub fn folder(kind: FolderKind, sources: &[&str]) -> LiveFolder {
        LiveFolder {
            id: "lf-1".into(),
            space_id: "s1".into(),
            kind,
            name: "Folder".into(),
            icon: None,
            collapsed: false,
            sources: sources.iter().map(|s| (*s).to_owned()).collect(),
            filters: Filters::ALL,
            created_at: 0,
            extra: Default::default(),
        }
    }

    fn account(login: &str) -> LiveAccount {
        LiveAccount {
            login: login.into(),
            name: Some("Acme".into()),
            avatar: None,
            connected_at: 0,
        }
    }

    fn run(source: &str, secret: &str, mock: &Mock) -> Result<Vec<LiveItem>, LiveError> {
        let endpoints = Endpoints::with_mock(Some("http://127.0.0.1:9411"));
        let accounts: BTreeMap<String, LiveAccount> = [(source.to_owned(), account("octo"))].into();
        let config = LiveConfig {
            gitlab_site: "https://gitlab.com".into(),
            confluence_site: "https://acme.atlassian.net".into(),
            confluence_email: "me@acme.com".into(),
            ..Default::default()
        };
        let env = SourceEnv {
            http: mock,
            endpoints: &endpoints,
            secret: Ok(Some(secret.into())),
            accounts: &accounts,
            config: &config,
        };
        let kind = source_info(source).kind;
        block_on(fetch(source, &folder(kind, &[source]), &env))
    }

    #[test]
    fn github_asks_the_search_then_the_details_in_pages() {
        let mock = Mock::new();
        let items = run("github", "mock-token", &mock).unwrap();
        let expected = map_github(&crate::github::tests::fixture(), Filters::ALL);
        assert_eq!(
            items.iter().map(|i| &i.id).collect::<Vec<_>>(),
            expected.iter().map(|i| &i.id).collect::<Vec<_>>()
        );
        let ids = detail_ids(&crate::github::tests::fixture(), Filters::ALL).len();
        assert_eq!(mock.asked.borrow().len(), 1 + ids.div_ceil(DETAILS_PAGE));
    }

    #[test]
    fn a_failed_details_page_is_asked_once_more() {
        let mock = Mock::new();
        *mock.fail_details_once.borrow_mut() = true;
        assert!(run("github", "mock-token", &mock).is_ok());
    }

    #[test]
    fn a_refused_token_reads_as_signed_out() {
        let err = run("github", "wrong", &Mock::new()).unwrap_err();
        assert_eq!(err.kind, LiveErrorKind::SignedOut);
    }

    #[test]
    fn documents_and_merge_requests_from_their_services() {
        let mock = Mock::new();
        assert_eq!(run("notion", "mock-notion", &mock).unwrap().len(), 3);
        assert_eq!(
            run("confluence", "token", &mock).unwrap()[0].title,
            "Onboarding checklist"
        );
        assert_eq!(
            run("gdrive", "mock-google-access", &mock).unwrap()[1].title,
            "Metrics"
        );
        let mrs = run("gitlab", "glpat-mock", &mock).unwrap();
        assert_eq!(mrs.len(), 1);
        let pr = mrs[0].pr.as_ref().unwrap();
        assert_eq!(
            (pr.changed_files, pr.checks[0].state),
            (4, crate::types::CheckState::Pending)
        );
    }

    #[test]
    fn drive_renewal_failure_keeps_the_network_error() {
        let mock = Mock::new();
        let env = SourceEnv {
            http: &mock,
            endpoints: &Endpoints::default(),
            secret: Err(LiveError::new(LiveErrorKind::Network, "Offline")),
            accounts: &[("gdrive".into(), account("ada"))].into(),
            config: &LiveConfig::default(),
        };
        let err = block_on(fetch(
            "gdrive",
            &folder(FolderKind::Documents, &["gdrive"]),
            &env,
        ))
        .unwrap_err();
        assert_eq!(err.kind, LiveErrorKind::Network);
        assert!(mock.asked.borrow().is_empty());
    }

    #[test]
    fn a_source_without_a_secret_says_how_to_connect() {
        let endpoints = Endpoints::default();
        let accounts = BTreeMap::new();
        let config = LiveConfig::default();
        let mock = Mock::new();
        let env = SourceEnv {
            http: &mock,
            endpoints: &endpoints,
            secret: Ok(None),
            accounts: &accounts,
            config: &config,
        };
        let err = block_on(fetch(
            "notion",
            &folder(FolderKind::Documents, &["notion"]),
            &env,
        ))
        .unwrap_err();
        assert_eq!(err.kind, LiveErrorKind::NotConfigured);
        assert!(mock.asked.borrow().is_empty());
    }

    #[test]
    fn a_pr_that_left_reads_as_merged_or_reviewed() {
        let mut mock = Mock::new();
        mock.merged = vec!["PR_101".into()];
        let endpoints = Endpoints::with_mock(Some("http://127.0.0.1:9411"));
        let accounts = BTreeMap::new();
        let config = LiveConfig::default();
        let env = SourceEnv {
            http: &mock,
            endpoints: &endpoints,
            secret: Ok(Some("mock-token".into())),
            accounts: &accounts,
            config: &config,
        };
        let all = map_github(&crate::github::tests::fixture(), Filters::ALL);
        let review = all
            .iter()
            .find(|i| i.section == Some(Section::Review))
            .unwrap()
            .clone();
        let merged = all
            .iter()
            .find(|i| i.id == "github:PR_101")
            .unwrap()
            .clone();
        let gone = block_on(resolve_gone("github", &[merged, review.clone()], &env)).unwrap();
        assert_eq!(gone.get("github:PR_101"), Some(&CompletionState::Merged));
        assert_eq!(gone.get(&review.id), Some(&CompletionState::Reviewed));
    }
}
