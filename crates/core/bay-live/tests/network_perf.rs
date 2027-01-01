//! Network efficiency, concurrency bounds, fallback and flaky-network tests & benchmarks for `bay-live`.

use std::collections::{BTreeMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::task::{Context, Poll};
use std::thread;
use std::time::{Duration, Instant};

use futures::FutureExt;
use futures::channel::oneshot;
use futures::executor::block_on;
use futures::future::LocalBoxFuture;
use serde_json::{Map, Value, json};

use bay_live::net::{Endpoints, Http, Request, Response};
use bay_live::sources::{
    GITLAB_GRAPHQL_PAGE, MAX_CONCURRENT_REQUESTS, SourceEnv, fetch, resolve_gone,
};
use bay_live::{
    CheckState, CompletionState, Filters, FolderKind, LiveAccount, LiveConfig, LiveFolder,
    LiveItem, PullRequestInfo, Review, Section,
};

struct YieldOnce(bool);

impl Future for YieldOnce {
    type Output = ();
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if self.0 {
            Poll::Ready(())
        } else {
            self.0 = true;
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum GraphqlMode {
    /// Full modern GitLab GraphQL schema (`diffStatsSummary.fileCount`, `headPipeline`, `state`).
    Full,
    /// Older self-managed GitLab: returns `diffStatsSummary { additions deletions }` only, omits `fileCount` & `headPipeline`.
    LegacyNoDetails,
    /// Older/disabled GraphQL endpoint returning HTTP 404.
    Disabled404,
    /// GraphQL returns HTTP 200 with a schema error (no `data`).
    SchemaError,
    /// Enforces a max number of MRs per GraphQL query, returning a complexity error above it.
    ComplexityLimit(usize),
}

struct SimConfig {
    authored_count: usize,
    review_count: usize,
    bitbucket_pr_count: usize,
    graphql_mode: GraphqlMode,
    /// Optional 6-connection (or N-connection) pool with real RTT delay.
    pool_connections: usize,
    rtt: Duration,
    /// If > 0, requests whose instantaneous in-flight count exceeds this threshold receive HTTP 429.
    burst_429_threshold: Option<usize>,
    /// Deterministic failure percentage (0..=100) for non-list detail/status requests (returns Err(()) or 503).
    detail_drop_pct: u32,
    /// Deterministic seed for drops.
    drop_seed: u64,
    /// If set, fail the N-th GraphQL request (1-based) with a transient network drop.
    drop_graphql_attempt: Option<usize>,
    /// If true, Bitbucket `/statuses` returns HTTP 429 on every call.
    bitbucket_rate_limit: bool,
    /// Optional MR IIDs whose `headPipeline` is explicitly `null` in GraphQL (no CI configured).
    no_pipeline_iids: Vec<u64>,
}

impl Default for SimConfig {
    fn default() -> Self {
        Self {
            authored_count: 50,
            review_count: 50,
            bitbucket_pr_count: 50,
            graphql_mode: GraphqlMode::Full,
            pool_connections: 0,
            rtt: Duration::ZERO,
            burst_429_threshold: None,
            detail_drop_pct: 0,
            drop_seed: 0x5EED_CAFE,
            drop_graphql_attempt: None,
            bitbucket_rate_limit: false,
            no_pipeline_iids: Vec::new(),
        }
    }
}

struct SimStats {
    total_requests: AtomicUsize,
    rest_detail_requests: AtomicUsize,
    graphql_requests: AtomicUsize,
    bitbucket_status_requests: AtomicUsize,
    in_flight: AtomicUsize,
    peak_in_flight: AtomicUsize,
    rate_limited: AtomicUsize,
    dropped: AtomicUsize,
    rng_state: AtomicU64,
}

impl SimStats {
    fn new(seed: u64) -> Self {
        Self {
            total_requests: AtomicUsize::new(0),
            rest_detail_requests: AtomicUsize::new(0),
            graphql_requests: AtomicUsize::new(0),
            bitbucket_status_requests: AtomicUsize::new(0),
            in_flight: AtomicUsize::new(0),
            peak_in_flight: AtomicUsize::new(0),
            rate_limited: AtomicUsize::new(0),
            dropped: AtomicUsize::new(0),
            rng_state: AtomicU64::new(seed.max(1)),
        }
    }

    fn enter_in_flight(&self) -> usize {
        let cur = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        let mut peak = self.peak_in_flight.load(Ordering::SeqCst);
        while cur > peak {
            match self.peak_in_flight.compare_exchange_weak(
                peak,
                cur,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => break,
                Err(actual) => peak = actual,
            }
        }
        cur
    }

    fn leave_in_flight(&self) {
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
    }

    fn next_pct(&self) -> u32 {
        // xorshift64 deterministic PRNG
        let mut s = self.rng_state.load(Ordering::SeqCst);
        loop {
            let mut x = s;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            match self
                .rng_state
                .compare_exchange_weak(s, x, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => return (x % 100) as u32,
                Err(actual) => s = actual,
            }
        }
    }
}

type PoolJob = (Request, usize, oneshot::Sender<Result<Response, ()>>);

struct WorkerPool {
    queue: Arc<(Mutex<Option<VecDeque<PoolJob>>>, Condvar)>,
    handles: Vec<thread::JoinHandle<()>>,
}

impl Drop for WorkerPool {
    fn drop(&mut self) {
        {
            let mut guard = self.queue.0.lock().unwrap();
            *guard = None;
        }
        self.queue.1.notify_all();
        for handle in self.handles.drain(..) {
            let _ = handle.join();
        }
    }
}

struct SimHttp {
    cfg: Arc<SimConfig>,
    stats: Arc<SimStats>,
    pool: Option<WorkerPool>,
}

impl SimHttp {
    fn new(cfg: SimConfig) -> Self {
        let stats = Arc::new(SimStats::new(cfg.drop_seed));
        let cfg = Arc::new(cfg);
        let pool = if cfg.pool_connections > 0 && !cfg.rtt.is_zero() {
            let queue: Arc<(Mutex<Option<VecDeque<PoolJob>>>, Condvar)> =
                Arc::new((Mutex::new(Some(VecDeque::new())), Condvar::new()));
            let mut handles = Vec::with_capacity(cfg.pool_connections);
            for _ in 0..cfg.pool_connections {
                let q = Arc::clone(&queue);
                let c = Arc::clone(&cfg);
                let s = Arc::clone(&stats);
                handles.push(thread::spawn(move || {
                    loop {
                        let job = {
                            let mut guard = q.0.lock().unwrap();
                            loop {
                                match guard.as_mut() {
                                    None => return,
                                    Some(deque) if !deque.is_empty() => break deque.pop_front(),
                                    Some(_) => guard = q.1.wait(guard).unwrap(),
                                }
                            }
                        };
                        if let Some((req, cur_in_flight, tx)) = job {
                            thread::sleep(c.rtt);
                            let res = handle_request(&c, &s, &req, cur_in_flight);
                            s.leave_in_flight();
                            let _ = tx.send(res);
                        }
                    }
                }));
            }
            Some(WorkerPool { queue, handles })
        } else {
            None
        };
        Self { cfg, stats, pool }
    }
}

impl Http for SimHttp {
    fn send(&self, req: Request) -> LocalBoxFuture<'_, Result<Response, ()>> {
        let cur = self.stats.enter_in_flight();
        if let Some(pool) = &self.pool {
            let (tx, rx) = oneshot::channel();
            {
                let mut guard = pool.queue.0.lock().unwrap();
                if let Some(deque) = guard.as_mut() {
                    deque.push_back((req, cur, tx));
                }
            }
            pool.queue.1.notify_one();
            async move { rx.await.unwrap_or(Err(())) }.boxed_local()
        } else {
            let cfg = Arc::clone(&self.cfg);
            let stats = Arc::clone(&self.stats);
            async move {
                YieldOnce(false).await;
                let res = handle_request(&cfg, &stats, &req, cur);
                stats.leave_in_flight();
                res
            }
            .boxed_local()
        }
    }
}

fn gitlab_mr_json(idx: usize, project_id: u64, repo: &str, iid: u64) -> Value {
    json!({
        "id": 1000 + idx as u64,
        "iid": iid,
        "project_id": project_id,
        "title": format!("MR #{iid} in {repo}"),
        "state": "opened",
        "draft": false,
        "updated_at": "2026-09-25T07:00:00Z",
        "web_url": format!("https://gitlab.com/{repo}/-/merge_requests/{iid}"),
        "source_branch": format!("feat-{iid}"),
        "target_branch": "main",
        "user_notes_count": 2,
        "has_conflicts": false,
        "detailed_merge_status": "mergeable",
        "author": { "name": "Octo Dev" },
        "references": { "full": format!("{repo}!{iid}") }
    })
}

fn pipeline_status_for(iid: u64) -> (&'static str, &'static str) {
    match iid % 3 {
        0 => ("success", "SUCCESS"),
        1 => ("running", "RUNNING"),
        _ => ("failed", "FAILED"),
    }
}

fn gone_state_for(iid: u64) -> &'static str {
    match iid % 3 {
        0 => "merged",
        1 => "closed",
        _ => "opened",
    }
}

fn extract_quoted_after<'a>(s: &'a str, marker: &str) -> Option<(&'a str, &'a str)> {
    let idx = s.find(marker)?;
    let rest = &s[idx + marker.len()..];
    let end = rest.find('"')?;
    Some((&rest[..end], &rest[end + 1..]))
}

/// Parses both flat (`m0: project(fullPath: "...") { mergeRequest(iid: "...") { ... } }`)
/// and grouped (`p0: project(fullPath: "...") { m0: mergeRequest(iid: "...") { ... } }`) queries.
fn answer_gitlab_graphql(cfg: &SimConfig, query: &str) -> Response {
    match cfg.graphql_mode {
        GraphqlMode::Disabled404 => return Response::json(404, &json!({ "error": "Not Found" })),
        GraphqlMode::SchemaError => {
            return Response::json(
                200,
                &json!({
                    "errors": [{ "message": "Field 'fileCount' doesn't exist on type 'DiffStatsSummary'" }]
                }),
            );
        }
        _ => {}
    }

    let wants_state_only = query.contains("{ state }") && !query.contains("diffStatsSummary");
    let wants_file_count = query.contains("fileCount");
    let wants_head_pipeline = query.contains("headPipeline");

    let build_mr_obj = |full_path: &str, iid: u64| -> Value {
        if wants_state_only {
            return json!({ "state": gone_state_for(iid) });
        }
        let mut obj = Map::new();
        obj.insert("approved".into(), json!(iid.is_multiple_of(2)));
        obj.insert(
            "approvedBy".into(),
            if iid.is_multiple_of(2) {
                json!({ "nodes": [{ "name": "Reviewer" }] })
            } else {
                json!({ "nodes": [] })
            },
        );
        let mut diff = Map::new();
        diff.insert("additions".into(), json!(iid * 10));
        diff.insert("deletions".into(), json!(iid * 3));
        if wants_file_count && !matches!(cfg.graphql_mode, GraphqlMode::LegacyNoDetails) {
            diff.insert("fileCount".into(), json!((iid % 9) + 1));
        }
        obj.insert("diffStatsSummary".into(), Value::Object(diff));
        if wants_head_pipeline && !matches!(cfg.graphql_mode, GraphqlMode::LegacyNoDetails) {
            if cfg.no_pipeline_iids.contains(&iid) {
                obj.insert("headPipeline".into(), Value::Null);
            } else {
                let (_, gql_status) = pipeline_status_for(iid);
                obj.insert(
                    "headPipeline".into(),
                    json!({
                        "status": gql_status,
                        "path": format!("/{full_path}/-/pipelines/{}", 700 + iid),
                    }),
                );
            }
        }
        Value::Object(obj)
    };

    let mut data = Map::new();
    let mut mr_count = 0usize;

    // Detect grouped format: `p0: project(fullPath: "...") { m0: mergeRequest(iid: "...") ... }`
    if query.contains("p0: project(fullPath: \"") {
        let mut cursor = query;
        while let Some(p_pos) = cursor.find("project(fullPath: \"") {
            let prefix = &cursor[..p_pos];
            let p_alias = prefix
                .split_whitespace()
                .last()
                .unwrap_or("p0:")
                .trim_end_matches(':')
                .to_owned();
            let (full_path, after_path) =
                extract_quoted_after(&cursor[p_pos..], "project(fullPath: \"").unwrap();
            // Slice up to the closing `}` before the next `project(fullPath: "`, keeping the next `pN:` alias in `cursor`.
            let next_proj = after_path.find("project(fullPath: \"");
            let (block, next_cursor) = match next_proj {
                Some(n) => {
                    let end = after_path[..n].rfind('}').map_or(n, |i| i + 1);
                    (&after_path[..end], &after_path[end..])
                }
                None => (after_path, ""),
            };
            let mut proj_map = Map::new();
            let mut bcur = block;
            while let Some(m_pos) = bcur.find("mergeRequest(iid: \"") {
                let m_prefix = &bcur[..m_pos];
                let m_alias = m_prefix
                    .split_whitespace()
                    .last()
                    .unwrap_or("m0:")
                    .trim_end_matches(':')
                    .to_owned();
                let (iid_str, rest) =
                    extract_quoted_after(&bcur[m_pos..], "mergeRequest(iid: \"").unwrap();
                let iid: u64 = iid_str.parse().unwrap_or(0);
                proj_map.insert(m_alias, build_mr_obj(full_path, iid));
                mr_count += 1;
                bcur = rest;
            }
            data.insert(p_alias, Value::Object(proj_map));
            cursor = next_cursor;
        }
    } else {
        // Flat format: `m0: project(fullPath: "...") { mergeRequest(iid: "...") { ... } }`
        let mut cursor = query;
        while let Some(p_pos) = cursor.find("project(fullPath: \"") {
            let prefix = &cursor[..p_pos];
            let m_alias = prefix
                .split_whitespace()
                .last()
                .unwrap_or("m0:")
                .trim_end_matches(':')
                .to_owned();
            let (full_path, after_path) =
                extract_quoted_after(&cursor[p_pos..], "project(fullPath: \"").unwrap();
            let (iid_str, rest) = extract_quoted_after(after_path, "mergeRequest(iid: \"").unwrap();
            let iid: u64 = iid_str.parse().unwrap_or(0);
            data.insert(
                m_alias,
                json!({ "mergeRequest": build_mr_obj(full_path, iid) }),
            );
            mr_count += 1;
            cursor = rest;
        }
    }

    if let GraphqlMode::ComplexityLimit(max_mrs) = cfg.graphql_mode
        && mr_count > max_mrs
    {
        return Response::json(
            200,
            &json!({
                "errors": [{
                    "message": format!("Query has complexity of {}, which exceeds max complexity of 250", mr_count * 12)
                }]
            }),
        );
    }

    Response::json(200, &json!({ "data": Value::Object(data) }))
}

fn handle_request(
    cfg: &SimConfig,
    stats: &SimStats,
    req: &Request,
    cur_in_flight: usize,
) -> Result<Response, ()> {
    stats.total_requests.fetch_add(1, Ordering::SeqCst);
    let path = req.url.split_once("://").map_or("", |(_, r)| r);
    let path = &path[path.find('/').unwrap_or(0)..];
    let path_only = path.split('?').next().unwrap_or_default();

    let is_list = path_only == "/gitlab/api/v4/merge_requests"
        || path_only.starts_with("/bitbucket/2.0/pullrequests/");

    if !is_list
        && let Some(limit) = cfg.burst_429_threshold
        && cur_in_flight > limit
    {
        stats.rate_limited.fetch_add(1, Ordering::SeqCst);
        return Ok(Response::json(
            429,
            &json!({ "message": "Too Many Requests" }),
        ));
    }

    if path_only == "/gitlab/api/graphql" {
        let attempt = stats.graphql_requests.fetch_add(1, Ordering::SeqCst) + 1;
        if cfg.drop_graphql_attempt == Some(attempt) {
            stats.dropped.fetch_add(1, Ordering::SeqCst);
            return Err(());
        }
        if cfg.detail_drop_pct > 0 && stats.next_pct() < cfg.detail_drop_pct {
            stats.dropped.fetch_add(1, Ordering::SeqCst);
            return Err(());
        }
        let body: Value = serde_json::from_str(req.body.as_deref().unwrap_or("{}")).unwrap();
        let query = body["query"].as_str().unwrap_or_default();
        return Ok(answer_gitlab_graphql(cfg, query));
    }

    if path_only == "/gitlab/api/v4/merge_requests" {
        if req.url.contains("scope=created_by_me") {
            let list: Vec<Value> = (0..cfg.authored_count)
                .map(|i| {
                    let proj = (i % 5) as u64 + 1;
                    let repo = format!("acme/service-{proj}");
                    gitlab_mr_json(i, 100 + proj, &repo, (i + 1) as u64)
                })
                .collect();
            return Ok(Response::json(200, &Value::Array(list)));
        }
        let list: Vec<Value> = (0..cfg.review_count)
            .map(|i| {
                let idx = cfg.authored_count + i;
                let proj = (i % 5) as u64 + 1;
                let repo = format!("acme/service-{proj}");
                gitlab_mr_json(idx, 100 + proj, &repo, (100 + i + 1) as u64)
            })
            .collect();
        return Ok(Response::json(200, &Value::Array(list)));
    }

    if let Some(rest) = path_only.strip_prefix("/gitlab/api/v4/projects/") {
        stats.rest_detail_requests.fetch_add(1, Ordering::SeqCst);
        if cfg.detail_drop_pct > 0 && stats.next_pct() < cfg.detail_drop_pct {
            stats.dropped.fetch_add(1, Ordering::SeqCst);
            return Err(());
        }
        let mut parts = rest.split('/');
        let project_id: u64 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(101);
        let _mr_seg = parts.next();
        let iid: u64 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(1);
        let proj_num = project_id.saturating_sub(100).max(1);
        let repo = format!("acme/service-{proj_num}");
        let mut full = gitlab_mr_json(iid as usize, project_id, &repo, iid);
        if iid >= 1000 {
            full["state"] = json!(gone_state_for(iid));
        } else {
            if !cfg.no_pipeline_iids.contains(&iid) {
                let (rest_status, _) = pipeline_status_for(iid);
                full["head_pipeline"] = json!({
                    "status": rest_status,
                    "web_url": format!("https://gitlab.com/{repo}/-/pipelines/{}", 700 + iid),
                });
            }
            full["changes_count"] = json!(((iid % 9) + 1).to_string());
        }
        return Ok(Response::json(200, &full));
    }

    if path_only.starts_with("/bitbucket/2.0/pullrequests/") {
        let prs: Vec<Value> = (0..cfg.bitbucket_pr_count)
            .map(|i| {
                let id = (i + 1) as u64;
                json!({
                    "id": id,
                    "title": format!("Bitbucket PR #{id}"),
                    "updated_on": "2026-09-25T06:00:00Z",
                    "comment_count": 1,
                    "author": { "display_name": "Octo" },
                    "source": { "branch": { "name": format!("branch-{id}") } },
                    "destination": {
                        "branch": { "name": "main" },
                        "repository": { "full_name": "acme/pipelines" }
                    },
                    "links": { "html": { "href": format!("https://bitbucket.org/acme/pipelines/pull-requests/{id}") } },
                    "participants": [{ "role": "REVIEWER", "state": "approved" }]
                })
            })
            .collect();
        return Ok(Response::json(200, &json!({ "values": prs })));
    }

    if path_only.starts_with("/bitbucket/2.0/repositories/") && path_only.ends_with("/statuses") {
        stats
            .bitbucket_status_requests
            .fetch_add(1, Ordering::SeqCst);
        if cfg.bitbucket_rate_limit {
            stats.rate_limited.fetch_add(1, Ordering::SeqCst);
            return Ok(Response::json(
                429,
                &json!({ "message": "Rate limit exceeded" }),
            ));
        }
        if cfg.detail_drop_pct > 0 && stats.next_pct() < cfg.detail_drop_pct {
            stats.dropped.fetch_add(1, Ordering::SeqCst);
            return Err(());
        }
        return Ok(Response::json(
            200,
            &json!({ "values": [{ "state": "SUCCESSFUL", "name": "CI", "url": "https://ci/1" }] }),
        ));
    }

    Ok(Response::json(404, &json!({})))
}

fn test_folder(source: &str) -> LiveFolder {
    LiveFolder {
        id: "lf-1".into(),
        space_id: "s1".into(),
        kind: FolderKind::PullRequests,
        name: "PRs".into(),
        icon: None,
        collapsed: false,
        sources: vec![source.into()],
        filters: Filters::ALL,
        created_at: 0,
        extra: Default::default(),
    }
}

fn test_accounts(source: &str) -> BTreeMap<String, LiveAccount> {
    [(
        source.to_owned(),
        LiveAccount {
            login: "octo".into(),
            name: Some("Octo Dev".into()),
            avatar: None,
            connected_at: 0,
        },
    )]
    .into()
}

fn test_config() -> LiveConfig {
    LiveConfig {
        gitlab_site: "https://gitlab.com".into(),
        bitbucket_user: "octo".into(),
        ..Default::default()
    }
}

fn gone_gitlab_items(count: usize) -> Vec<LiveItem> {
    (0..count)
        .map(|i| {
            let proj = (i % 5) as u64 + 1;
            let project_id = 100 + proj;
            let iid = 1000 + i as u64;
            let repo = format!("acme/service-{proj}");
            LiveItem {
                id: format!("gitlab:{project_id}!{iid}"),
                source: "gitlab".into(),
                url: format!("https://gitlab.com/{repo}/-/merge_requests/{iid}"),
                title: format!("Gone MR #{iid}"),
                subtitle: format!("{repo} !{iid}"),
                icon: None,
                updated_at: 0,
                section: Some(if i % 2 == 0 {
                    Section::Authored
                } else {
                    Section::Review
                }),
                pr: Some(PullRequestInfo {
                    number: iid,
                    repo,
                    author: "Octo".into(),
                    author_avatar: None,
                    draft: false,
                    head_ref: "b".into(),
                    base_ref: "main".into(),
                    review: None,
                    mergeable: bay_live::Mergeable::Unknown,
                    checks: Vec::new(),
                    comments: 0,
                    unresolved_threads: 0,
                    additions: 0,
                    deletions: 0,
                    changed_files: 0,
                    approved_by: None,
                    stack: None,
                }),
                doc: None,
            }
        })
        .collect()
}

fn run_gitlab(http: &SimHttp) -> Vec<LiveItem> {
    let endpoints = Endpoints::with_mock(Some("http://127.0.0.1:9411"));
    let accounts = test_accounts("gitlab");
    let config = test_config();
    let env = SourceEnv {
        http,
        endpoints: &endpoints,
        secret: Ok(Some("glpat-mock".into())),
        accounts: &accounts,
        config: &config,
    };
    block_on(fetch("gitlab", &test_folder("gitlab"), &env)).unwrap()
}

fn run_gitlab_gone(http: &SimHttp, items: &[LiveItem]) -> BTreeMap<String, CompletionState> {
    let endpoints = Endpoints::with_mock(Some("http://127.0.0.1:9411"));
    let accounts = test_accounts("gitlab");
    let config = test_config();
    let env = SourceEnv {
        http,
        endpoints: &endpoints,
        secret: Ok(Some("glpat-mock".into())),
        accounts: &accounts,
        config: &config,
    };
    block_on(resolve_gone("gitlab", items, &env)).unwrap()
}

fn run_bitbucket(http: &SimHttp) -> Vec<LiveItem> {
    let endpoints = Endpoints::with_mock(Some("http://127.0.0.1:9411"));
    let accounts = test_accounts("bitbucket");
    let config = test_config();
    let env = SourceEnv {
        http,
        endpoints: &endpoints,
        secret: Ok(Some("bb-mock".into())),
        accounts: &accounts,
        config: &config,
    };
    block_on(fetch("bitbucket", &test_folder("bitbucket"), &env)).unwrap()
}

/// Repeatable benchmark harness measuring request counts, simulated slow-network wall time
/// (6-connection HTTP pool, 100 ms RTT), burst-429 rate-limit survival, and 10% drop-rate reliability.
/// Run with: `cargo test --locked -p bay-live --test network_perf benchmark_report -- --ignored --nocapture`
#[test]
#[ignore]
fn benchmark_report() {
    // 1. GitLab 100 MRs (50 authored + 50 review) on 6-conn pool, 100ms RTT
    let http = SimHttp::new(SimConfig {
        authored_count: 50,
        review_count: 50,
        pool_connections: 6,
        rtt: Duration::from_millis(100),
        ..Default::default()
    });
    let t0 = Instant::now();
    let items = run_gitlab(&http);
    let elapsed_100 = t0.elapsed();
    let complete_100 = items
        .iter()
        .filter(|it| {
            let pr = it.pr.as_ref().unwrap();
            pr.changed_files > 0 && !pr.checks.is_empty() && pr.additions > 0
        })
        .count();
    println!(
        "[GitLab 100 MRs | 6-conn 100ms RTT] requests={} (rest_detail={}, graphql={}) peak_in_flight={} wall={:.1}ms complete={}/{}",
        http.stats.total_requests.load(Ordering::SeqCst),
        http.stats.rest_detail_requests.load(Ordering::SeqCst),
        http.stats.graphql_requests.load(Ordering::SeqCst),
        http.stats.peak_in_flight.load(Ordering::SeqCst),
        elapsed_100.as_secs_f64() * 1000.0,
        complete_100,
        items.len()
    );

    // 2. GitLab 20 gone MRs on 6-conn pool, 100ms RTT
    let gone_items = gone_gitlab_items(20);
    let http_gone = SimHttp::new(SimConfig {
        pool_connections: 6,
        rtt: Duration::from_millis(100),
        ..Default::default()
    });
    let t0 = Instant::now();
    let resolved = run_gitlab_gone(&http_gone, &gone_items);
    let elapsed_gone = t0.elapsed();
    println!(
        "[GitLab 20 gone MRs | 6-conn 100ms RTT] requests={} (rest_detail={}, graphql={}) peak_in_flight={} wall={:.1}ms resolved={}",
        http_gone.stats.total_requests.load(Ordering::SeqCst),
        http_gone.stats.rest_detail_requests.load(Ordering::SeqCst),
        http_gone.stats.graphql_requests.load(Ordering::SeqCst),
        http_gone.stats.peak_in_flight.load(Ordering::SeqCst),
        elapsed_gone.as_secs_f64() * 1000.0,
        resolved.len()
    );

    // 3. GitLab 100 MRs under 10% per-request drop rate (25 trials)
    let trials = 25usize;
    let mut full_complete_trials = 0usize;
    let mut total_missing_mrs = 0usize;
    let mut total_reqs_flaky = 0usize;
    for trial in 0..trials {
        let http_flaky = SimHttp::new(SimConfig {
            authored_count: 50,
            review_count: 50,
            detail_drop_pct: 10,
            drop_seed: 1000 + trial as u64 * 7919,
            ..Default::default()
        });
        let items = run_gitlab(&http_flaky);
        let complete = items
            .iter()
            .filter(|it| {
                let pr = it.pr.as_ref().unwrap();
                pr.changed_files > 0 && !pr.checks.is_empty() && pr.additions > 0
            })
            .count();
        if complete == items.len() {
            full_complete_trials += 1;
        }
        total_missing_mrs += items.len() - complete;
        total_reqs_flaky += http_flaky.stats.total_requests.load(Ordering::SeqCst);
    }
    println!(
        "[GitLab 100 MRs | 10% drop rate x {trials} trials] avg_requests={:.1} 100%_complete_trials={}/{} avg_degraded_mrs={:.2}",
        total_reqs_flaky as f64 / trials as f64,
        full_complete_trials,
        trials,
        total_missing_mrs as f64 / trials as f64
    );

    // 4. GitLab 100 MRs under server burst 429 threshold (>10 concurrent requests -> 429)
    let http_429 = SimHttp::new(SimConfig {
        authored_count: 50,
        review_count: 50,
        burst_429_threshold: Some(10),
        ..Default::default()
    });
    let items_429 = run_gitlab(&http_429);
    let complete_429 = items_429
        .iter()
        .filter(|it| {
            let pr = it.pr.as_ref().unwrap();
            pr.changed_files > 0 && !pr.checks.is_empty()
        })
        .count();
    println!(
        "[GitLab 100 MRs | burst 429 >10 concurrent] requests={} peak_in_flight={} hit_429={} complete={}/{}",
        http_429.stats.total_requests.load(Ordering::SeqCst),
        http_429.stats.peak_in_flight.load(Ordering::SeqCst),
        http_429.stats.rate_limited.load(Ordering::SeqCst),
        complete_429,
        items_429.len()
    );

    // 5. Bitbucket 50 PRs: peak concurrency + burst 429 (>10 concurrent) + rate-limit short-circuit
    let http_bb = SimHttp::new(SimConfig {
        bitbucket_pr_count: 50,
        burst_429_threshold: Some(10),
        ..Default::default()
    });
    let bb_items = run_bitbucket(&http_bb);
    let bb_with_checks = bb_items
        .iter()
        .filter(|it| !it.pr.as_ref().unwrap().checks.is_empty())
        .count();
    println!(
        "[Bitbucket 50 PRs | burst 429 >10 concurrent] requests={} peak_in_flight={} hit_429={} checks_populated={}/{}",
        http_bb.stats.total_requests.load(Ordering::SeqCst),
        http_bb.stats.peak_in_flight.load(Ordering::SeqCst),
        http_bb.stats.rate_limited.load(Ordering::SeqCst),
        bb_with_checks,
        bb_items.len()
    );

    let http_bb_rl = SimHttp::new(SimConfig {
        bitbucket_pr_count: 50,
        bitbucket_rate_limit: true,
        ..Default::default()
    });
    let bb_rl_items = run_bitbucket(&http_bb_rl);
    println!(
        "[Bitbucket 50 PRs | sustained 429] requests={} status_requests={} hit_429={} prs_returned={}",
        http_bb_rl.stats.total_requests.load(Ordering::SeqCst),
        http_bb_rl
            .stats
            .bitbucket_status_requests
            .load(Ordering::SeqCst),
        http_bb_rl.stats.rate_limited.load(Ordering::SeqCst),
        bb_rl_items.len()
    );

    assert_eq!(bb_rl_items.len(), 50);
}

#[test]
fn gitlab_100_mrs_fetched_in_4_requests_with_zero_rest_details() {
    let http = SimHttp::new(SimConfig {
        authored_count: 50,
        review_count: 50,
        ..Default::default()
    });
    let items = run_gitlab(&http);
    assert_eq!(items.len(), 100);
    // 2 list GETs (authored + review) + 2 batched GraphQL POSTs (50 MRs each) = 4 requests (was 103).
    assert_eq!(
        http.stats.total_requests.load(Ordering::SeqCst),
        2 + 100usize.div_ceil(GITLAB_GRAPHQL_PAGE)
    );
    assert_eq!(http.stats.rest_detail_requests.load(Ordering::SeqCst), 0);
    assert_eq!(http.stats.graphql_requests.load(Ordering::SeqCst), 2);
    assert!(http.stats.peak_in_flight.load(Ordering::SeqCst) <= MAX_CONCURRENT_REQUESTS);

    for item in &items {
        let pr = item.pr.as_ref().unwrap();
        let iid = pr.number;
        assert_eq!(pr.changed_files, (iid % 9) + 1);
        assert_eq!(pr.additions, iid * 10);
        assert_eq!(pr.deletions, iid * 3);
        assert_eq!(pr.checks.len(), 1);
        let expected_state = match iid % 3 {
            0 => CheckState::Success,
            1 => CheckState::Pending,
            _ => CheckState::Failure,
        };
        assert_eq!(pr.checks[0].state, expected_state);
        assert_eq!(
            pr.checks[0].url.as_deref(),
            Some(format!("https://gitlab.com/{}/-/pipelines/{}", pr.repo, 700 + iid).as_str())
        );
        if iid.is_multiple_of(2) {
            assert_eq!(pr.review, Some(Review::Approved));
            assert_eq!(
                pr.approved_by.as_deref(),
                Some(&["Reviewer".to_owned()][..])
            );
        }
    }
}

#[test]
fn gitlab_50_mrs_and_null_pipelines_use_3_requests_and_no_rest_fallback() {
    let http = SimHttp::new(SimConfig {
        authored_count: 30,
        review_count: 20,
        no_pipeline_iids: vec![1, 5, 101],
        ..Default::default()
    });
    let items = run_gitlab(&http);
    assert_eq!(items.len(), 50);
    // 2 list GETs + 1 batched GraphQL POST = 3 requests.
    assert_eq!(http.stats.total_requests.load(Ordering::SeqCst), 3);
    assert_eq!(http.stats.rest_detail_requests.load(Ordering::SeqCst), 0);
    for item in &items {
        let pr = item.pr.as_ref().unwrap();
        if [1, 5, 101].contains(&pr.number) {
            assert!(pr.checks.is_empty());
        } else {
            assert_eq!(pr.checks.len(), 1);
        }
    }
}

#[test]
fn gitlab_gone_25_mrs_batched_into_1_graphql_request() {
    let gone_items = gone_gitlab_items(25);
    let http = SimHttp::new(SimConfig::default());
    let resolved = run_gitlab_gone(&http, &gone_items);
    assert_eq!(http.stats.total_requests.load(Ordering::SeqCst), 1);
    assert_eq!(http.stats.graphql_requests.load(Ordering::SeqCst), 1);
    assert_eq!(http.stats.rest_detail_requests.load(Ordering::SeqCst), 0);
    for item in &gone_items {
        let iid = item.pr.as_ref().unwrap().number;
        let expected = match (iid % 3, item.section) {
            (0, _) => Some(CompletionState::Merged),
            (1, _) => Some(CompletionState::Closed),
            (_, Some(Section::Review)) => Some(CompletionState::Reviewed),
            _ => None,
        };
        assert_eq!(resolved.get(&item.id).copied(), expected);
    }
}

#[test]
fn gitlab_older_self_managed_fallbacks_preserve_data_and_bound_concurrency() {
    for mode in [
        GraphqlMode::Disabled404,
        GraphqlMode::SchemaError,
        GraphqlMode::LegacyNoDetails,
    ] {
        let http = SimHttp::new(SimConfig {
            authored_count: 12,
            review_count: 12,
            graphql_mode: mode,
            ..Default::default()
        });
        let items = run_gitlab(&http);
        assert_eq!(items.len(), 24, "mode={mode:?}");
        assert!(
            http.stats.peak_in_flight.load(Ordering::SeqCst) <= MAX_CONCURRENT_REQUESTS,
            "mode={mode:?} exceeded concurrency cap: {}",
            http.stats.peak_in_flight.load(Ordering::SeqCst)
        );
        assert_eq!(
            http.stats.rest_detail_requests.load(Ordering::SeqCst),
            24,
            "mode={mode:?}"
        );
        for item in &items {
            let pr = item.pr.as_ref().unwrap();
            assert_eq!(pr.changed_files, (pr.number % 9) + 1);
            assert_eq!(pr.checks.len(), 1);
            if matches!(mode, GraphqlMode::LegacyNoDetails) {
                // Keeps GraphQL additions/deletions even when REST supplied changed_files & pipeline!
                assert_eq!(pr.additions, pr.number * 10);
                assert_eq!(pr.deletions, pr.number * 3);
            }
        }
    }
}

#[test]
fn gitlab_gone_falls_back_to_bounded_rest_when_graphql_unavailable_or_path_missing() {
    // 1. GraphQL 404 fallback
    let gone_items = gone_gitlab_items(18);
    let http = SimHttp::new(SimConfig {
        graphql_mode: GraphqlMode::Disabled404,
        ..Default::default()
    });
    let resolved = run_gitlab_gone(&http, &gone_items);
    assert!(http.stats.peak_in_flight.load(Ordering::SeqCst) <= MAX_CONCURRENT_REQUESTS);
    assert_eq!(http.stats.rest_detail_requests.load(Ordering::SeqCst), 18);
    assert!(!resolved.is_empty());

    // 2. Items lacking repo path / URL fall back directly to REST without GraphQL
    let mut bare_items = gone_gitlab_items(10);
    for it in &mut bare_items {
        it.pr = None;
        it.url.clear();
        it.subtitle.clear();
    }
    let http_bare = SimHttp::new(SimConfig::default());
    let resolved_bare = run_gitlab_gone(&http_bare, &bare_items);
    assert_eq!(http_bare.stats.graphql_requests.load(Ordering::SeqCst), 0);
    assert_eq!(
        http_bare.stats.rest_detail_requests.load(Ordering::SeqCst),
        10
    );
    assert!(http_bare.stats.peak_in_flight.load(Ordering::SeqCst) <= MAX_CONCURRENT_REQUESTS);
    assert!(!resolved_bare.is_empty());
}

#[test]
fn gitlab_graphql_complexity_limit_splits_adaptively_without_rest_storm() {
    let http = SimHttp::new(SimConfig {
        authored_count: 25,
        review_count: 25,
        graphql_mode: GraphqlMode::ComplexityLimit(15),
        ..Default::default()
    });
    let items = run_gitlab(&http);
    assert_eq!(items.len(), 50);
    assert_eq!(http.stats.rest_detail_requests.load(Ordering::SeqCst), 0);
    for item in &items {
        let pr = item.pr.as_ref().unwrap();
        assert_eq!(pr.changed_files, (pr.number % 9) + 1);
        assert_eq!(pr.checks.len(), 1);
    }
}

#[test]
fn gitlab_transient_graphql_drop_retries_once_without_rest_fallback() {
    let http = SimHttp::new(SimConfig {
        authored_count: 50,
        review_count: 50,
        drop_graphql_attempt: Some(1),
        ..Default::default()
    });
    let items = run_gitlab(&http);
    assert_eq!(items.len(), 100);
    assert_eq!(http.stats.rest_detail_requests.load(Ordering::SeqCst), 0);
    // 2 list GETs + 2 GraphQL chunks + 1 retry = 5 requests.
    assert_eq!(http.stats.total_requests.load(Ordering::SeqCst), 5);
    assert!(items.iter().all(|it| {
        let pr = it.pr.as_ref().unwrap();
        pr.changed_files > 0 && !pr.checks.is_empty() && pr.additions > 0
    }));
}

#[test]
fn gitlab_and_bitbucket_avoid_burst_429_and_degrade_gracefully_on_flaky_network() {
    // Burst 429 threshold of 10: neither GitLab nor Bitbucket should ever trigger 429!
    let http_gl = SimHttp::new(SimConfig {
        authored_count: 50,
        review_count: 50,
        burst_429_threshold: Some(10),
        ..Default::default()
    });
    let gl_items = run_gitlab(&http_gl);
    assert_eq!(gl_items.len(), 100);
    assert_eq!(http_gl.stats.rate_limited.load(Ordering::SeqCst), 0);
    assert!(
        gl_items
            .iter()
            .all(|it| !it.pr.as_ref().unwrap().checks.is_empty())
    );

    let http_bb = SimHttp::new(SimConfig {
        bitbucket_pr_count: 50,
        burst_429_threshold: Some(10),
        ..Default::default()
    });
    let bb_items = run_bitbucket(&http_bb);
    assert_eq!(bb_items.len(), 50);
    assert!(http_bb.stats.peak_in_flight.load(Ordering::SeqCst) <= MAX_CONCURRENT_REQUESTS);
    assert_eq!(http_bb.stats.rate_limited.load(Ordering::SeqCst), 0);
    assert!(
        bb_items
            .iter()
            .all(|it| !it.pr.as_ref().unwrap().checks.is_empty())
    );

    // Sustained Bitbucket 429 short-circuits instead of issuing all 50 status GETs.
    let http_bb_rl = SimHttp::new(SimConfig {
        bitbucket_pr_count: 50,
        bitbucket_rate_limit: true,
        ..Default::default()
    });
    let bb_rl_items = run_bitbucket(&http_bb_rl);
    assert_eq!(bb_rl_items.len(), 50);
    assert!(
        http_bb_rl
            .stats
            .bitbucket_status_requests
            .load(Ordering::SeqCst)
            <= MAX_CONCURRENT_REQUESTS,
        "expected rate-limit short-circuit <= {}, got {}",
        MAX_CONCURRENT_REQUESTS,
        http_bb_rl
            .stats
            .bitbucket_status_requests
            .load(Ordering::SeqCst)
    );

    // Flaky network with 15% random drops still returns all 100 GitLab MRs without failing.
    let http_flaky = SimHttp::new(SimConfig {
        authored_count: 50,
        review_count: 50,
        detail_drop_pct: 15,
        ..Default::default()
    });
    let flaky_items = run_gitlab(&http_flaky);
    assert_eq!(flaky_items.len(), 100);
    assert!(http_flaky.stats.peak_in_flight.load(Ordering::SeqCst) <= MAX_CONCURRENT_REQUESTS);
}
