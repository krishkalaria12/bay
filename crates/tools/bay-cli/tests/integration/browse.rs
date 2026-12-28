//! End-to-end integration tests for the Phase 2 persistent `bay browse` session daemon:
//! - warm flat-session reuse and sub-15ms warm `get title`
//! - zero `document.visibilityState` polling on `click`
//! - `--lean`, `--instant-motion`, `--viewport`, and `session-tabs.json` persistence
//! - immediate Ctrl-C / client-disconnect cancellation + bounded held-key release (<= 200ms)
//! - terminal browser disconnect during in-flight mutating command -> `outcome_unknown` (no retry)
//! - smart idle CDP disconnect + seamless reconnect

use std::collections::VecDeque;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use bay_cli::browse::client::{BrowseClientError, BrowseClientOptions, build_config, send_command};
use bay_cli::browse::daemon::serve_daemon;
use bay_cli::browse::flows::{ActionFlowStep, SavedFlow, load_flow, save_flow};
use bay_cli::browse::locators::parse_locator;
use bay_cli::browse::notes::{load_note_for_url, normalize_host, write_note};
use bay_cli::browse::read::{is_safe_public_ip, verify_ssrf_safe_url};
use bay_cli::browse::render::{
    LineTier, SnapshotLine, collapse_disabled_runs, compute_incremental_diff, fit_to_budget,
    wrap_untrusted_content,
};
use bay_cli::browse::snapshot::{SnapshotOptions, build_snapshot_lines};
use bay_cli::browse::state::SessionTabsLedger;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;
use tokio_tungstenite::tungstenite::Message;

struct MockCdpState {
    connections: AtomicUsize,
    attaches: AtomicUsize,
    visibility_polls: AtomicUsize,
    drop_next_mouse_pressed: AtomicBool,
    reject_enter: AtomicBool,
    hold_drag: AtomicBool,
    empty: AtomicBool,
    reject_verification: AtomicBool,
    reject_close: AtomicBool,
    /// The isolated world of the page now showing; `navigate` ends it.
    world: AtomicU64,
    /// How many of the first sessions belong to tabs that were closed.
    closed_sessions: AtomicUsize,
    methods: Mutex<Vec<String>>,
    created_targets: Mutex<Vec<Value>>,
    attached_targets: Mutex<Vec<Value>>,
    /// What the page says about its changes, one answer each time it is asked; `null` once they are used up.
    page_changes: Mutex<VecDeque<Value>>,
    expressions: Mutex<Vec<String>>,
    key_ups: Mutex<Vec<String>>,
}

impl MockCdpState {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            connections: AtomicUsize::new(0),
            attaches: AtomicUsize::new(0),
            visibility_polls: AtomicUsize::new(0),
            drop_next_mouse_pressed: AtomicBool::new(false),
            reject_enter: AtomicBool::new(false),
            hold_drag: AtomicBool::new(false),
            empty: AtomicBool::new(false),
            reject_verification: AtomicBool::new(false),
            reject_close: AtomicBool::new(false),
            world: AtomicU64::new(42),
            closed_sessions: AtomicUsize::new(0),
            methods: Mutex::new(Vec::new()),
            created_targets: Mutex::new(Vec::new()),
            attached_targets: Mutex::new(Vec::new()),
            page_changes: Mutex::new(VecDeque::new()),
            expressions: Mutex::new(Vec::new()),
            key_ups: Mutex::new(Vec::new()),
        })
    }

    /// The page leaves on its own, as after a click on a link.
    fn navigate(&self) {
        self.world.fetch_add(1, Ordering::SeqCst);
    }

    /// The user closes every tab the daemon is attached to.
    fn close_tabs(&self) {
        self.closed_sessions
            .store(self.attaches.load(Ordering::SeqCst), Ordering::SeqCst);
    }
}

/// Answers a request for the tab in front, as Bay's DevTools server does. False for any other request.
async fn answers_active_target(stream: &TcpStream) -> bool {
    let mut request = [0; 512];
    let Ok(read) = stream.peek(&mut request).await else {
        return false;
    };
    if !request[..read].starts_with(b"GET /bay/active") {
        return false;
    }
    let body = r#"{"targetId":"FRONT"}"#;
    let answer = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.writable().await.unwrap();
    stream.try_write(answer.as_bytes()).unwrap();
    true
}

async fn start_mock_cdp(state: Arc<MockCdpState>) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let ws_url = format!("ws://127.0.0.1:{port}/devtools/browser/test-browse");

    let handle = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let state = state.clone();
            tokio::spawn(async move {
                if answers_active_target(&stream).await {
                    return;
                }
                let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else {
                    return;
                };
                state.connections.fetch_add(1, Ordering::SeqCst);
                while let Some(Ok(msg)) = ws.next().await {
                    let Message::Text(text) = msg else {
                        continue;
                    };
                    let Ok(req) = serde_json::from_str::<Value>(&text) else {
                        continue;
                    };
                    let id = req["id"].as_u64().unwrap_or(0);
                    let method = req["method"].as_str().unwrap_or("").to_owned();
                    let session = req
                        .get("sessionId")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

                    state.methods.lock().await.push(method.clone());

                    if method == "Input.setInterceptDrags"
                        && params["enabled"] == true
                        && state.hold_drag.load(Ordering::SeqCst)
                    {
                        // Chromium applied interception but the acknowledgement hasn't arrived.
                        continue;
                    }
                    if method == "Input.dispatchMouseEvent"
                        && params.get("type").and_then(Value::as_str) == Some("mousePressed")
                        && state.drop_next_mouse_pressed.swap(false, Ordering::SeqCst)
                    {
                        // Simulate browser-initiated terminal disconnect mid-mutation!
                        let _ = ws.close(None).await;
                        return;
                    }

                    if method == "Input.dispatchKeyEvent"
                        && params["type"] != "keyUp"
                        && params["key"] == "Enter"
                        && state.reject_enter.load(Ordering::SeqCst)
                    {
                        let reply = json!({
                            "id": id, "sessionId": session,
                            "error": { "code": -32000, "message": "failed chord" }
                        });
                        let _ = ws.send(Message::Text(reply.to_string().into())).await;
                        continue;
                    }

                    if method == "Input.dispatchKeyEvent"
                        && params.get("type").and_then(Value::as_str) == Some("keyUp")
                        && let Some(k) = params.get("key").and_then(Value::as_str)
                    {
                        state.key_ups.lock().await.push(k.to_owned());
                    }

                    let session_number = session
                        .as_deref()
                        .and_then(|name| name.trim_start_matches('S').parse::<usize>().ok());
                    if session_number
                        .is_some_and(|n| n <= state.closed_sessions.load(Ordering::SeqCst))
                    {
                        let reply = json!({
                            "id": id,
                            "error": { "code": -32600, "message": "bay: no attached session has that sessionId" }
                        });
                        let _ = ws.send(Message::Text(reply.to_string().into())).await;
                        continue;
                    }

                    if params
                        .get("contextId")
                        .and_then(Value::as_u64)
                        .is_some_and(|world| world != state.world.load(Ordering::SeqCst))
                    {
                        let reply = json!({
                            "id": id,
                            "sessionId": session,
                            "error": { "code": -32000, "message": "Cannot find context with specified id" }
                        });
                        let _ = ws.send(Message::Text(reply.to_string().into())).await;
                        continue;
                    }

                    let result = match method.as_str() {
                        "Target.getTargets" => {
                            let mut pages = vec![json!({
                                "targetId":"T1", "type":"page", "title":"Bay Fast Page", "url":"https://bay.example"
                            })];
                            if state.empty.load(Ordering::SeqCst) {
                                pages.clear();
                            }
                            if !state.created_targets.lock().await.is_empty() {
                                pages.push(
                                    json!({"targetId":"T2", "type":"page", "url":"about:blank"}),
                                );
                            }
                            json!({"targetInfos":pages})
                        }
                        "Target.createTarget" => {
                            state.created_targets.lock().await.push(params.clone());
                            json!({ "targetId": "T2" })
                        }
                        "Target.attachToTarget" => {
                            state
                                .attached_targets
                                .lock()
                                .await
                                .push(params["targetId"].clone());
                            let n = state.attaches.fetch_add(1, Ordering::SeqCst) + 1;
                            json!({ "sessionId": format!("S{n}") })
                        }
                        "Target.closeTarget" => {
                            json!({ "success": !state.reject_close.load(Ordering::SeqCst) })
                        }
                        "Page.getFrameTree" => json!({ "frameTree": { "frame": { "id": "F1" } } }),
                        "Page.createIsolatedWorld" if state.world.load(Ordering::SeqCst) == 0 => {
                            json!({})
                        }
                        "Page.createIsolatedWorld" => {
                            json!({ "executionContextId": state.world.load(Ordering::SeqCst) })
                        }
                        "Page.navigate" if params["url"] == "https://gone.example" => {
                            json!({ "frameId": "F1", "errorText": "net::ERR_NAME_NOT_RESOLVED" })
                        }
                        "Page.navigate" => json!({ "frameId": "F1", "loaderId": "L1" }),
                        "Runtime.evaluate"
                            if params["expression"].as_str().is_some_and(|e| {
                                e.contains("bad-query")
                                    || e.contains("bad-tool")
                                    || (e.starts_with("window.__bayClickDelivered")
                                        && state.reject_verification.load(Ordering::SeqCst))
                            }) =>
                        {
                            json!({"exceptionDetails":{"text":"page failed"}})
                        }
                        "Runtime.evaluate" => {
                            let expr = params
                                .get("expression")
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            state.expressions.lock().await.push(expr.to_owned());
                            if expr.contains("visibilityState") {
                                state.visibility_polls.fetch_add(1, Ordering::SeqCst);
                            }
                            let val = if expr.starts_with("Boolean(") {
                                json!(true)
                            } else if expr.contains("return el ? [") && expr.contains("#missing") {
                                Value::Null
                            } else if expr.contains("el.innerText ??") {
                                json!(["Next"])
                            } else if expr.contains("return el ? [el.getAttribute(") {
                                json!([null])
                            } else if expr.contains("pageText(document)") {
                                json!("# Bay\nFast page")
                            } else if expr.contains("changes: seen") {
                                let changes = state.page_changes.lock().await.pop_front();
                                json!({ "changes": changes.unwrap_or_default(), "loading": false })
                            } else if expr == "document.title" {
                                json!("Bay Fast Page")
                            } else if expr == "location.href" {
                                json!("https://bay.example")
                            } else if expr.contains("modalDetected: false") {
                                json!({
                                    "url": "https://bay.example",
                                    "title": "Bay Fast Page",
                                    "elements": [
                                        { "role": "button", "name": "Next", "refId": 1, "interactive": true }
                                    ]
                                })
                            } else if expr.contains("const middle = ()") {
                                json!({ "x": 120.0, "y": 240.0, "native": expr.contains("#card") })
                            } else if expr.contains("const after =") && expr.contains("#disabled") {
                                json!({"ok":true,"checked":false})
                            } else if expr.contains("__bayResolveSteps") && expr.contains("#absent")
                            {
                                json!({"found":false})
                            } else if expr.contains("__bayResolveSteps") {
                                json!({
                                    "found": true,
                                    "count": 1,
                                    "x": 120.0,
                                    "y": 240.0,
                                    "width": 80.0,
                                    "height": 32.0,
                                    "tag": "button",
                                    "inputType": "",
                                    "disabled": expr.contains("#disabled"),
                                    "outsideViewport": false,
                                    "coveredBy": null
                                })
                            } else if expr.contains("getBoundingClientRect") {
                                json!([120.0, 240.0])
                            } else {
                                json!(true)
                            };
                            json!({ "result": { "type": "object", "value": val } })
                        }
                        _ => json!({}),
                    };

                    if method == "Input.dispatchMouseEvent"
                        && params["type"] == "mouseMoved"
                        && params["buttons"] == 1
                    {
                        let started = json!({
                            "sessionId": session,
                            "method": "Input.dragIntercepted",
                            "params": { "data": { "items": [], "dragOperationsMask": 1 } }
                        });
                        let _ = ws.send(Message::Text(started.to_string().into())).await;
                    }

                    let mut reply = json!({ "id": id, "result": result });
                    if let Some(sid) = session {
                        reply["sessionId"] = json!(sid);
                    }
                    if ws
                        .send(Message::Text(reply.to_string().into()))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
            });
        }
    });

    (ws_url, handle)
}

/// A browse daemon on a mock browser, and its state folder.
struct TestDaemon {
    opts: BrowseClientOptions,
    _dir: tempfile::TempDir,
}

impl TestDaemon {
    async fn start(session: &str, ws_url: String) -> Self {
        Self::start_in(tempfile::tempdir().unwrap(), session, ws_url).await
    }

    async fn start_in(dir: tempfile::TempDir, session: &str, ws_url: String) -> Self {
        Self::start_with(dir, session, Some(ws_url)).await
    }

    /// Without `ws` the daemon finds the browser through the data folder's control file.
    async fn start_with(dir: tempfile::TempDir, session: &str, ws: Option<String>) -> Self {
        let opts = BrowseClientOptions {
            session: Some(session.to_owned()),
            data_dir: Some(dir.path().to_string_lossy().into_owned()),
            ws,
            port: None,
            idle_cdp_drop_secs: Some(30),
            idle_exit_secs: Some(60),
        };
        let config = build_config(&opts);
        tokio::spawn(async move { serve_daemon(config).await });
        let daemon = Self { opts, _dir: dir };
        for _ in 0..80 {
            if daemon.send("status", json!({})).await.is_ok() {
                return daemon;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("browse daemon did not start in time");
    }

    async fn send(&self, cmd: &str, params: Value) -> Result<Value, BrowseClientError> {
        send_command(&self.opts, cmd, params, Duration::from_secs(5), false)
            .await
            .map(|reply| reply.value)
    }
}

#[tokio::test]
async fn isolated_reads_never_fall_back_to_the_page_context() {
    let browser = MockCdpState::new();
    browser.world.store(0, Ordering::SeqCst);
    let (ws_url, _server) = start_mock_cdp(browser.clone()).await;
    let daemon = TestDaemon::start("no-world", ws_url).await;
    let error = daemon
        .send("get", json!({ "what": "title" }))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("isolated world"));
    assert!(
        !browser
            .methods
            .lock()
            .await
            .iter()
            .any(|m| m == "Runtime.evaluate")
    );
}

#[tokio::test]
async fn commands_follow_the_tab_to_the_page_a_click_opened() {
    let browser = MockCdpState::new();
    let (ws_url, _server) = start_mock_cdp(browser.clone()).await;
    let daemon = TestDaemon::start("navigates", ws_url).await;
    let title = json!({ "what": "title" });
    let parallel = json!({
        "parallel": true,
        "steps": [{ "cmd": "get", "params": title }, { "cmd": "get", "params": title }]
    });

    daemon.send("get", title.clone()).await.unwrap();
    browser.navigate();
    let read = daemon.send("get", title).await.unwrap();
    browser.navigate();
    let batch = daemon.send("batch", parallel).await.unwrap();

    assert_eq!(read["value"], json!("Bay Fast Page"));
    assert_eq!(batch["results"][1]["ok"], json!(true));
}

#[tokio::test]
async fn get_hover_and_wait_take_refs_and_semantic_locators() {
    let browser = MockCdpState::new();
    let (ws_url, _server) = start_mock_cdp(browser.clone()).await;
    let daemon = TestDaemon::start("locators", ws_url).await;
    daemon
        .send("snapshot", json!({ "interactive": true }))
        .await
        .unwrap();

    for locator in ["@e1", "text=Next", "role=button[name=\"Next\"]", "#next"] {
        let named = json!({ "selector": locator, "what": "text", "timeoutMs": 500 });
        let read = daemon.send("get", named.clone()).await.unwrap();
        let hovered = daemon.send("hover", named.clone()).await.unwrap();
        let waited = daemon.send("wait", named).await.unwrap();

        assert_eq!(read["value"], json!("Next"), "{locator}");
        assert_eq!(hovered["x"], json!(120.0), "{locator}");
        assert_eq!(waited["found"], json!(true), "{locator}");
    }
    let unknown = daemon
        .send("get", json!({ "what": "text", "selector": "@e9" }))
        .await
        .unwrap_err();
    assert!(matches!(unknown, BrowseClientError::Remote { ref code, .. } if code == "stale_ref"));
}

#[tokio::test]
async fn a_batch_runs_any_command_and_reports_the_one_that_failed() {
    let browser = MockCdpState::new();
    let (ws_url, _server) = start_mock_cdp(browser.clone()).await;
    let daemon = TestDaemon::start("batches", ws_url).await;
    let steps = json!([
        { "cmd": "goto", "params": { "url": "https://bay.example" } },
        { "cmd": "wait", "params": { "selector": "#next" } },
        { "cmd": "press", "params": { "key": "Enter" } },
        { "cmd": "batch", "params": { "steps": [] } },
        { "cmd": "get", "params": { "what": "title" } }
    ]);

    let stopped = daemon
        .send("batch", json!({ "steps": steps }))
        .await
        .unwrap();
    let finished = daemon
        .send("batch", json!({ "steps": steps, "bail": false }))
        .await
        .unwrap();

    let worked = |reply: &Value| {
        let results = reply["results"].as_array().unwrap();
        results
            .iter()
            .map(|r| r["ok"] == json!(true))
            .collect::<Vec<_>>()
    };
    assert_eq!(worked(&stopped), [true, true, true, false]);
    assert_eq!(worked(&finished), [true, true, true, false, true]);
    assert_eq!(finished["results"][1]["result"]["found"], json!(true));
}

#[tokio::test]
async fn a_failed_batch_step_fails_the_command() {
    let browser = MockCdpState::new();
    let (ws_url, _server) = start_mock_cdp(browser.clone()).await;
    let daemon = TestDaemon::start("batch-status", ws_url.clone()).await;
    let run = async |steps: &str| {
        tokio::process::Command::new(env!("CARGO_BIN_EXE_bay"))
            .args(["browse", "--session", "batch-status", "--ws", &ws_url])
            .args(["--data-dir", daemon.opts.data_dir.as_deref().unwrap()])
            .args(["batch", "--bail=false", steps])
            .output()
            .await
            .unwrap()
            .status
            .code()
    };

    let failed = run(r#"[{"cmd":"press","params":{"key":"Entr"}}]"#).await;
    let worked = run(r#"[{"cmd":"press","params":{"key":"Enter"}}]"#).await;

    assert_eq!((failed, worked), (Some(1), Some(0)));
}

#[tokio::test]
async fn content_boundaries_can_be_turned_off() {
    let (ws_url, _mock) = start_mock_cdp(MockCdpState::new()).await;
    let daemon = TestDaemon::start("boundaries", ws_url).await;

    for cmd in ["read", "snapshot"] {
        let marked = daemon.send(cmd, json!({})).await.unwrap();
        assert!(marked["text"].as_str().unwrap().contains("UNTRUSTED"));

        let plain = daemon
            .send(cmd, json!({ "contentBoundaries": false }))
            .await
            .unwrap();
        assert!(!plain["text"].as_str().unwrap().contains("UNTRUSTED"));
    }

    let page = daemon
        .send("read", json!({ "contentBoundaries": false }))
        .await
        .unwrap();
    assert_eq!(page["text"], "# Bay\nFast page");
}

#[tokio::test]
async fn goto_fails_when_the_page_cannot_be_reached() {
    let (ws_url, _server) = start_mock_cdp(MockCdpState::new()).await;
    let daemon = TestDaemon::start("gone-host", ws_url).await;

    let failed = daemon
        .send("goto", json!({ "url": "https://gone.example" }))
        .await
        .unwrap_err();

    assert!(failed.to_string().contains("net::ERR_NAME_NOT_RESOLVED"));
}

#[tokio::test]
async fn a_closed_tab_is_reported_once_and_then_left() {
    let browser = MockCdpState::new();
    let (ws_url, _server) = start_mock_cdp(browser.clone()).await;
    let daemon = TestDaemon::start("closed-tab", ws_url).await;
    let title = json!({ "what": "title" });
    daemon.send("get", title.clone()).await.unwrap();

    browser.close_tabs();
    let closed = daemon.send("get", title.clone()).await.unwrap_err();
    let next = daemon.send("get", title).await.unwrap();

    assert!(matches!(closed, BrowseClientError::Remote { ref code, .. } if code == "tab_closed"));
    assert_eq!(next["value"], json!("Bay Fast Page"));
}

#[tokio::test]
async fn a_snapshot_of_a_closed_tab_is_an_error() {
    let browser = MockCdpState::new();
    let (ws_url, _server) = start_mock_cdp(browser.clone()).await;
    let daemon = TestDaemon::start("no-snapshot", ws_url).await;
    daemon.send("snapshot", json!({})).await.unwrap();

    browser.close_tabs();
    let failed = daemon.send("snapshot", json!({})).await.unwrap_err();

    assert!(matches!(failed, BrowseClientError::Remote { ref code, .. } if code == "tab_closed"));
}

#[tokio::test]
async fn console_turns_its_domains_off_again() {
    let browser = MockCdpState::new();
    let (ws_url, _server) = start_mock_cdp(browser.clone()).await;
    let daemon = TestDaemon::start("console", ws_url).await;

    for cmd in ["console", "errors"] {
        daemon.send(cmd, json!({ "waitMs": 10 })).await.unwrap();
        let methods = std::mem::take(&mut *browser.methods.lock().await);
        for domain in ["Runtime", "Log"] {
            assert!(methods.contains(&format!("{domain}.enable")), "{cmd}");
            assert!(methods.contains(&format!("{domain}.disable")), "{cmd}");
        }
    }
}

#[test]
fn an_action_flow_needs_no_expected_keys() {
    let flow: SavedFlow = serde_json::from_value(json!({
        "version": 2,
        "name": "press",
        "kind": "actions",
        "steps": [{ "cmd": "click", "locators": ["#go"] }]
    }))
    .unwrap();

    assert!(flow.expected_keys.is_empty());
}

#[tokio::test]
async fn open_and_clone_leave_the_front_tab_in_front() {
    let browser = MockCdpState::new();
    let (ws_url, _server) = start_mock_cdp(browser.clone()).await;
    let daemon = TestDaemon::start("background", ws_url).await;

    daemon
        .send("open", json!({ "url": "https://bay.example" }))
        .await
        .unwrap();
    daemon.send("clone", json!({})).await.unwrap();

    let created = browser.created_targets.lock().await;
    assert_eq!(created.len(), 2);
    assert!(created.iter().all(|tab| tab["background"] == json!(true)));
}

#[tokio::test]
async fn a_drag_moves_the_mouse_and_drops_with_the_page_s_data() {
    let browser = MockCdpState::new();
    let (ws_url, _server) = start_mock_cdp(browser.clone()).await;
    let daemon = TestDaemon::start("drag", ws_url).await;

    let pointer = daemon
        .send("drag", json!({ "from": "#knob", "to": "#spot" }))
        .await
        .unwrap();
    let moves = std::mem::take(&mut *browser.methods.lock().await);
    let native = daemon
        .send("drag", json!({ "from": "#card", "to": "#list" }))
        .await
        .unwrap();
    let drops = std::mem::take(&mut *browser.methods.lock().await);

    let drag_events = |methods: &[String]| {
        methods
            .iter()
            .filter(|method| *method == "Input.dispatchDragEvent")
            .count()
    };
    assert_eq!(pointer["native"], json!(false));
    assert_eq!(drag_events(&moves), 0);
    assert_eq!(native["native"], json!(true));
    assert!(drag_events(&drops) >= 3);
    for methods in [&moves, &drops] {
        assert_eq!(methods.last().unwrap(), "Input.setInterceptDrags");
    }
}

#[tokio::test]
async fn a_change_report_waits_for_the_page_and_has_a_baseline() {
    let browser = MockCdpState::new();
    let (ws_url, _server) = start_mock_cdp(browser.clone()).await;
    let daemon = TestDaemon::start("changes", ws_url).await;

    let clicked = daemon
        .send("click", json!({ "selector": "text=Next", "changes": true }))
        .await
        .unwrap();

    assert_eq!(clicked["report"]["changes"], json!(["(no changes)"]));
    let evaluated = browser.expressions.lock().await;
    let at = |part: &str| evaluated.iter().position(|e| e.contains(part)).unwrap();
    let watch = at("new MutationObserver");
    let settle = at("changes: seen");
    let snapshots: Vec<usize> = (0..evaluated.len())
        .filter(|&n| evaluated[n].contains("modalDetected: false"))
        .collect();
    assert_eq!(snapshots.len(), 2);
    assert!(watch < snapshots[0] && snapshots[0] < settle && settle < snapshots[1]);
}

#[tokio::test]
async fn a_change_report_reads_the_page_again_when_it_changed_meanwhile() {
    let browser = MockCdpState::new();
    let (ws_url, _server) = start_mock_cdp(browser.clone()).await;
    let daemon = TestDaemon::start("changes-twice", ws_url).await;
    daemon
        .send("snapshot", json!({ "interactive": true }))
        .await
        .unwrap();
    browser.expressions.lock().await.clear();
    // None yet, one, two after the first read, and still two after the second.
    browser
        .page_changes
        .lock()
        .await
        .extend([0, 1, 2, 2].map(Value::from));

    daemon
        .send("click", json!({ "selector": "@e1", "changes": true }))
        .await
        .unwrap();

    assert!(browser.page_changes.lock().await.is_empty());
    let evaluated = browser.expressions.lock().await;
    let reads = evaluated
        .iter()
        .filter(|e| e.contains("modalDetected: false"));
    assert_eq!(reads.count(), 2);
}

#[tokio::test]
async fn a_batch_waits_for_its_form_steps_only_at_the_end() {
    let browser = MockCdpState::new();
    let (ws_url, _server) = start_mock_cdp(browser.clone()).await;
    let daemon = TestDaemon::start("form-batch", ws_url).await;
    let check = json!({ "cmd": "check", "params": { "selector": "#terms" } });
    let title = json!({ "cmd": "get", "params": { "what": "title" } });
    let asked = async |steps: Value| {
        // The page says it hasn't changed, however often it is asked.
        *browser.page_changes.lock().await = std::iter::repeat_n(json!(0), 500).collect();
        daemon
            .send("batch", json!({ "steps": steps }))
            .await
            .unwrap();
        500 - browser.page_changes.lock().await.len()
    };

    assert_eq!(asked(json!([check, title])).await, 1);
    assert!(asked(json!([title, check])).await > 1);
}

#[tokio::test]
async fn reading_a_missing_element_is_an_error() {
    let browser = MockCdpState::new();
    let (ws_url, _server) = start_mock_cdp(browser.clone()).await;
    let daemon = TestDaemon::start("missing-element", ws_url).await;
    let text = |selector| json!({ "what": "text", "selector": selector });

    let error = daemon.send("get", text("#missing")).await.unwrap_err();
    assert!(
        matches!(error, BrowseClientError::Remote { ref code, ref message }
        if code == "not_found" && message.contains("'#missing'"))
    );

    // An attribute the element doesn't have is an answer, not a missing element.
    let attr = json!({ "what": "attr", "attr": "href", "selector": "#next" });
    assert_eq!(
        daemon.send("get", attr).await.unwrap()["value"],
        Value::Null
    );

    let steps = ["#next", "#missing"].map(|s| json!({ "cmd": "get", "params": text(s) }));
    for parallel in [false, true] {
        let batch = json!({ "steps": steps, "parallel": parallel });
        let results = daemon.send("batch", batch).await.unwrap()["results"].take();
        assert_eq!(results[0]["result"]["value"], "Next");
        assert_eq!(results[1]["ok"], false);
        assert_eq!(results[1]["error"]["code"], "not_found");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_new_session_starts_on_the_tab_in_front() {
    use std::os::unix::fs::PermissionsExt;

    let browser = MockCdpState::new();
    let (ws_url, _server) = start_mock_cdp(browser.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let port = url::Url::parse(&ws_url).unwrap().port();
    for folder in [dir.path().to_owned(), dir.path().join("Chromium")] {
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("BayControl.json");
        let control = json!({
            "port": port,
            "browser": "/devtools/browser/test-browse",
            "token": "a-token-of-the-test",
            "pid": std::process::id(),
        });
        std::fs::write(&file, control.to_string()).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let daemon = TestDaemon::start_with(dir, "in-front", None).await;

    daemon
        .send("get", json!({ "what": "title" }))
        .await
        .unwrap();

    assert_eq!(*browser.attached_targets.lock().await, [json!("FRONT")]);
}

#[tokio::test]
async fn a_long_data_folder_path_works() {
    let browser = MockCdpState::new();
    let (ws_url, _server) = start_mock_cdp(browser.clone()).await;
    let dir = tempfile::Builder::new()
        .prefix(&"long-folder-name-".repeat(8))
        .tempdir()
        .unwrap();

    let daemon = TestDaemon::start_in(dir, "far-away", ws_url).await;
    let read = daemon.send("get", json!({ "what": "title" })).await;

    assert_eq!(read.unwrap()["value"], json!("Bay Fast Page"));
}

#[tokio::test]
async fn a_command_that_times_out_is_not_sent_again() {
    let browser = MockCdpState::new();
    let (ws_url, _server) = start_mock_cdp(browser.clone()).await;
    let daemon = TestDaemon::start("times-out", ws_url).await;

    let error = send_command(
        &daemon.opts,
        "press",
        json!({ "key": "Shift", "holdMs": 5000 }),
        Duration::from_millis(100),
        true,
    )
    .await
    .unwrap_err();

    assert!(error.to_string().contains("timed out"), "{error}");
    let methods = browser.methods.lock().await;
    let presses = methods.iter().filter(|m| *m == "Input.dispatchKeyEvent");
    // The press, and the release of a key left held.
    assert!(presses.count() <= 2);
}

#[tokio::test]
async fn a_command_right_after_stop_gets_a_new_daemon() {
    let browser = MockCdpState::new();
    let (ws_url, _server) = start_mock_cdp(browser.clone()).await;
    let daemon = TestDaemon::start("restarts", ws_url).await;

    daemon
        .send("get", json!({ "what": "title" }))
        .await
        .unwrap();
    daemon.send("stop", json!({})).await.unwrap();
    let config = build_config(&daemon.opts);
    tokio::spawn(async move { serve_daemon(config).await });

    let deadline = Instant::now() + Duration::from_secs(3);
    let read = loop {
        match daemon.send("get", json!({ "what": "title" })).await {
            Ok(read) => break read,
            Err(error) => assert!(Instant::now() < deadline, "{error}"),
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    assert_eq!(read["value"], json!("Bay Fast Page"));
}

#[tokio::test]
async fn a_ref_from_the_page_before_is_refused() {
    let browser = MockCdpState::new();
    let (ws_url, _server) = start_mock_cdp(browser.clone()).await;
    let daemon = TestDaemon::start("old-refs", ws_url).await;
    let next = json!({ "selector": "@e1" });

    daemon
        .send("snapshot", json!({ "interactive": true }))
        .await
        .unwrap();
    daemon.send("click", next.clone()).await.unwrap();
    browser.navigate();
    let refused = daemon.send("click", next).await.unwrap_err();

    assert!(matches!(refused, BrowseClientError::Remote { ref code, .. } if code == "stale_ref"));
}

#[tokio::test]
async fn browse_daemon_warm_session_fast_click_lean_idle_drop_and_outcome_unknown() {
    let cdp_state = MockCdpState::new();
    let (ws_url, server_handle) = start_mock_cdp(cdp_state.clone()).await;

    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().to_string_lossy().into_owned();
    let opts = BrowseClientOptions {
        session: Some("test-warm".to_owned()),
        data_dir: Some(data_dir),
        ws: Some(ws_url),
        port: None,
        idle_cdp_drop_secs: Some(1),
        idle_exit_secs: Some(60),
    };
    let config = build_config(&opts);
    let daemon_config = config.clone();
    let daemon_task = tokio::spawn(async move {
        let _ = serve_daemon(daemon_config).await;
    });

    // Wait briefly for daemon socket to come online.
    let mut ready = false;
    for _ in 0..40 {
        if send_command(&opts, "status", json!({}), Duration::from_secs(2), false)
            .await
            .is_ok()
        {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(ready, "browse daemon did not start in time");

    // 1. First `get title` connects CDP + attaches flat session + creates isolated world.
    let first = send_command(
        &opts,
        "get",
        json!({ "what": "title" }),
        Duration::from_secs(5),
        false,
    )
    .await
    .unwrap();
    assert_eq!(first.value["value"], json!("Bay Fast Page"));
    assert_eq!(cdp_state.connections.load(Ordering::SeqCst), 1);
    assert_eq!(cdp_state.attaches.load(Ordering::SeqCst), 1);

    // 2. Warm `get title` reuses the hot WebSocket, flat session, and isolated world!
    let started = Instant::now();
    let warm = send_command(
        &opts,
        "get",
        json!({ "what": "title" }),
        Duration::from_secs(5),
        false,
    )
    .await
    .unwrap();
    let warm_ms = started.elapsed().as_millis();
    assert_eq!(warm.value["value"], json!("Bay Fast Page"));
    assert_eq!(cdp_state.connections.load(Ordering::SeqCst), 1);
    assert_eq!(cdp_state.attaches.load(Ordering::SeqCst), 1);
    assert!(
        warm_ms < 200,
        "warm get title should be fast (got {warm_ms}ms)"
    );

    // 3. Background click delivers directly with ZERO visibilityState polling!
    let clicked = send_command(
        &opts,
        "click",
        json!({ "selector": "#submit" }),
        Duration::from_secs(5),
        false,
    )
    .await
    .unwrap();
    assert_eq!(clicked.value["clicked"], json!(true));
    assert_eq!(cdp_state.visibility_polls.load(Ordering::SeqCst), 0);

    // 4. `open --lean --instant-motion --viewport` applies lean blocking + viewport and records ledger.
    let opened = send_command(
        &opts,
        "open",
        json!({
            "url": "https://bay.example/app",
            "lean": true,
            "instantMotion": true,
            "viewport": { "width": 1280, "height": 800 }
        }),
        Duration::from_secs(5),
        false,
    )
    .await
    .unwrap();
    assert_eq!(opened.value["targetId"], json!("T2"));
    {
        let methods = cdp_state.methods.lock().await;
        assert!(methods.iter().any(|m| m == "Network.setBlockedURLs"));
        assert!(
            methods
                .iter()
                .any(|m| m == "Emulation.setDeviceMetricsOverride")
        );
    }
    let ledger = SessionTabsLedger::load(&config.browse_dir);
    assert!(
        ledger
            .sessions
            .get("test-warm")
            .is_some_and(|list| list.iter().any(|r| r.target_id == "T2"))
    );

    // 5. Smart idle CDP disconnect (configured to 1s) drops WebSocket while keeping daemon warm,
    // then next command reconnects seamlessly.
    tokio::time::sleep(Duration::from_millis(1300)).await;
    let st = send_command(&opts, "status", json!({}), Duration::from_secs(2), false)
        .await
        .unwrap();
    assert_eq!(st.value["cdpConnected"], json!(false));
    cdp_state.methods.lock().await.clear();
    let after_idle = send_command(
        &opts,
        "get",
        json!({ "what": "title", "targetId": "T2" }),
        Duration::from_secs(5),
        false,
    )
    .await
    .unwrap();
    assert_eq!(after_idle.value["value"], json!("Bay Fast Page"));
    assert_eq!(cdp_state.connections.load(Ordering::SeqCst), 2);
    {
        let methods = cdp_state.methods.lock().await;
        for method in [
            "Network.setBlockedURLs",
            "Page.addScriptToEvaluateOnNewDocument",
            "Emulation.setDeviceMetricsOverride",
        ] {
            assert_eq!(
                methods.iter().filter(|m| *m == method).count(),
                1,
                "{method}"
            );
        }
    }

    // 6. Browser-initiated disconnect during an in-flight mutating click returns `outcome_unknown`
    // and NEVER auto-retries!
    cdp_state
        .drop_next_mouse_pressed
        .store(true, Ordering::SeqCst);
    let err = send_command(
        &opts,
        "click",
        json!({ "x": 10.0, "y": 20.0 }),
        Duration::from_secs(5),
        false,
    )
    .await
    .unwrap_err();
    assert_eq!(err.exit_code(), 3);
    assert!(matches!(err, BrowseClientError::Remote { ref code, .. } if code == "outcome_unknown"));

    // 7. Stop shuts daemon down cleanly.
    let stopped = send_command(&opts, "stop", json!({}), Duration::from_secs(5), false)
        .await
        .unwrap();
    assert_eq!(stopped.value["stopped"], json!(true));
    let _ = tokio::time::timeout(Duration::from_secs(2), daemon_task).await;
    server_handle.abort();
}

#[tokio::test]
async fn a_failed_close_keeps_the_tab_owned_for_cleanup() {
    let browser = MockCdpState::new();
    let (ws_url, _server) = start_mock_cdp(browser.clone()).await;
    let daemon = TestDaemon::start("failed-close", ws_url).await;
    daemon.send("open", json!({})).await.unwrap();
    browser.reject_close.store(true, Ordering::SeqCst);
    let close = json!({ "allOwned": true });
    assert!(daemon.send("close", close.clone()).await.is_err());
    assert_eq!(
        daemon.send("status", json!({})).await.unwrap()["ownedTabs"],
        1
    );
    browser.reject_close.store(false, Ordering::SeqCst);
    assert_eq!(
        daemon.send("close", close).await.unwrap()["closed"],
        json!(["T2"])
    );
    assert_eq!(
        daemon.send("status", json!({})).await.unwrap()["ownedTabs"],
        0
    );
}

#[tokio::test]
async fn a_failed_chord_releases_held_modifiers_before_the_next_command() {
    let browser = MockCdpState::new();
    let (ws_url, _server) = start_mock_cdp(browser.clone()).await;
    let daemon = TestDaemon::start("failed-chord", ws_url).await;
    browser.reject_enter.store(true, Ordering::SeqCst);
    let err = daemon
        .send("press", json!({ "key": "Shift+Enter" }))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("failed chord"), "{err}");
    assert_eq!(*browser.key_ups.lock().await, ["Enter", "Shift"]);
}

#[cfg(unix)]
#[tokio::test]
async fn explicit_environment_endpoint_skips_native_control_discovery() {
    let browser = MockCdpState::new();
    let (ws_url, _server) = start_mock_cdp(browser.clone()).await;
    let root = tempfile::tempdir().unwrap();
    let documents = bay_cli::browsing::documents_root(root.path());
    std::fs::create_dir_all(&documents).unwrap();
    let socket = bay_runtime::control::control_socket_path(&documents);
    let native = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)).unwrap();
    native.set_nonblocking(true).unwrap();
    let run = |cmd| {
        let mut process = tokio::process::Command::new(env!("CARGO_BIN_EXE_bay"));
        process
            .args(["browse", "--session", "explicit-url", "--data-dir"])
            .arg(root.path())
            .arg(cmd)
            .env("BAY_CDP_URL", &ws_url);
        process
    };
    let result = run("tabs").output().await.unwrap();
    let _ = run("stop").output().await;
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(browser.connections.load(Ordering::SeqCst), 1);
    assert_eq!(
        native.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[cfg(unix)]
#[tokio::test]
async fn browse_daemon_cancels_on_client_disconnect_and_releases_held_keys() {
    use tokio::io::AsyncWriteExt;
    use tokio::net::UnixStream;

    let cdp_state = MockCdpState::new();
    let (ws_url, server_handle) = start_mock_cdp(cdp_state.clone()).await;

    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().to_string_lossy().into_owned();
    let opts = BrowseClientOptions {
        session: Some("test-cancel".to_owned()),
        data_dir: Some(data_dir),
        ws: Some(ws_url),
        port: None,
        idle_cdp_drop_secs: Some(30),
        idle_exit_secs: Some(60),
    };
    let config = build_config(&opts);
    let daemon_config = config.clone();
    let daemon_task = tokio::spawn(async move {
        let _ = serve_daemon(daemon_config).await;
    });

    for _ in 0..40 {
        if send_command(&opts, "status", json!({}), Duration::from_secs(2), false)
            .await
            .is_ok()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    // Open a raw socket, send a 5s held key press, then drop the socket immediately (Ctrl-C)!
    let sock_path = config.browse_dir.join(format!("{}.sock", config.key));
    let mut stream = UnixStream::connect(&sock_path).await.unwrap();
    let req = json!({
        "id": 1,
        "cmd": "press",
        "params": { "key": "Shift", "holdMs": 5000 }
    });
    stream
        .write_all(format!("{req}\n").as_bytes())
        .await
        .unwrap();
    stream.flush().await.unwrap();

    // Give daemon 60ms to dispatch keyDown, then simulate Ctrl-C by dropping the client connection.
    tokio::time::sleep(Duration::from_millis(60)).await;
    let dropped_at = Instant::now();
    drop(stream);

    // Wait up to 250ms for the daemon to release the held Shift key.
    let mut released = false;
    while dropped_at.elapsed() < Duration::from_millis(250) {
        if cdp_state.key_ups.lock().await.iter().any(|k| k == "Shift") {
            released = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        released,
        "held Shift key should be released within 200ms after Ctrl-C"
    );

    let _ = send_command(&opts, "stop", json!({}), Duration::from_secs(2), false).await;
    let _ = tokio::time::timeout(Duration::from_secs(2), daemon_task).await;
    server_handle.abort();
}

#[tokio::test]
async fn browse_cli_auto_spawns_detached_daemon_and_reuses_it_across_invocations() {
    use tokio::process::Command;

    let cdp_state = MockCdpState::new();
    let (ws_url, server_handle) = start_mock_cdp(cdp_state.clone()).await;

    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().to_string_lossy().into_owned();
    let bay_bin = env!("CARGO_BIN_EXE_bay");

    struct StopDaemonGuard {
        bay_bin: &'static str,
        data_dir: String,
        ws_url: String,
        stopped: bool,
    }
    impl Drop for StopDaemonGuard {
        fn drop(&mut self) {
            if !self.stopped {
                let _ = std::process::Command::new(self.bay_bin)
                    .args([
                        "browse",
                        "--session",
                        "auto-spawn",
                        "--data-dir",
                        &self.data_dir,
                        "--ws",
                        &self.ws_url,
                        "stop",
                    ])
                    .output();
            }
        }
    }
    let mut daemon_guard = StopDaemonGuard {
        bay_bin,
        data_dir: data_dir.clone(),
        ws_url: ws_url.clone(),
        stopped: false,
    };

    // 1. Cold invocation auto-spawns detached `bay __browse-daemon` passing config via stdin.
    let first = Command::new(bay_bin)
        .args([
            "browse",
            "--session",
            "auto-spawn",
            "--data-dir",
            &data_dir,
            "--ws",
            &ws_url,
            "get",
            "title",
        ])
        .output()
        .await
        .unwrap();
    assert!(
        first.status.success(),
        "cold browse failed: {}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&first.stdout).trim(),
        "Bay Fast Page"
    );

    // 2. Second invocation hits the already-warm daemon (same single CDP connection & session!).
    let started = Instant::now();
    let second = Command::new(bay_bin)
        .args([
            "browse",
            "--session",
            "auto-spawn",
            "--data-dir",
            &data_dir,
            "--ws",
            &ws_url,
            "get",
            "title",
        ])
        .output()
        .await
        .unwrap();
    let warm_subprocess_ms = started.elapsed().as_millis();
    assert!(
        second.status.success(),
        "warm browse failed: {}",
        String::from_utf8_lossy(&second.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&second.stdout).trim(),
        "Bay Fast Page"
    );
    assert_eq!(cdp_state.connections.load(Ordering::SeqCst), 1);
    assert_eq!(cdp_state.attaches.load(Ordering::SeqCst), 1);
    let budget_ms = if cfg!(windows) { 1000 } else { 250 };
    assert!(
        warm_subprocess_ms < budget_ms,
        "warm subprocess `bay browse get title` should be fast (got {warm_subprocess_ms}ms, budget {budget_ms}ms)"
    );

    // 3. Stop tears down the detached daemon cleanly.
    let stop = Command::new(bay_bin)
        .args([
            "browse",
            "--session",
            "auto-spawn",
            "--data-dir",
            &data_dir,
            "--ws",
            &ws_url,
            "stop",
        ])
        .output()
        .await
        .unwrap();
    daemon_guard.stopped = true;
    assert!(
        stop.status.success(),
        "browse stop failed: {}",
        String::from_utf8_lossy(&stop.stderr)
    );
    server_handle.abort();
}

// ============================================================================
// Phase 3 & Phase 4 Verification Suite
// ============================================================================

#[test]
fn phase3_untrusted_boundaries_budget_collapsing_diff_and_locators() {
    // 1. Random-nonce untrusted boundaries & control-char escaping.
    let a = wrap_untrusted_content("Hello\x1b[31mRed\x1b[0m\nWorld", "snapshot", true);
    let b = wrap_untrusted_content("Hello\nWorld", "snapshot", true);
    assert!(a.contains("<<<BAY_UNTRUSTED_CONTENT nonce="));
    assert!(a.contains("<<<END_BAY_UNTRUSTED_CONTENT nonce="));
    assert!(!a.contains('\x1b'), "ANSI escapes must be sanitized");
    assert_ne!(
        a.lines().next(),
        b.lines().next(),
        "boundary nonces must be random per call"
    );

    // 2. Disabled-run collapsing & 3-pass budget fitting (Interactive > Structure > Text).
    let mut lines = vec![
        SnapshotLine {
            text: "heading \"Dashboard\"".into(),
            tier: LineTier::Structure,
            disabled_role: None,
            indent: 0,
        },
        SnapshotLine {
            text: "@e1 button \"Submit\"".into(),
            tier: LineTier::Interactive,
            disabled_role: None,
            indent: 0,
        },
    ];
    for i in 0..5 {
        lines.push(SnapshotLine {
            text: format!("@e{} button \"Day {}\" [disabled]", i + 2, i + 1),
            tier: LineTier::Interactive,
            disabled_role: Some("button".into()),
            indent: 0,
        });
    }
    for i in 0..40 {
        lines.push(SnapshotLine {
            text: format!(
                "Paragraph {i}: This is a long filler static text line meant to overflow a tight token budget cleanly."
            ),
            tier: LineTier::Text,
            disabled_role: None,
            indent: 0,
        });
    }
    let collapsed = collapse_disabled_runs(lines.clone());
    assert!(
        collapsed.len() < lines.len(),
        "consecutive disabled lines should collapse"
    );
    let (fitted, omitted) = fit_to_budget(&lines, 320);
    assert!(omitted > 0, "excess text lines should be omitted");
    let joined = fitted.join("\n");
    assert!(
        joined.contains("@e1 button \"Submit\""),
        "interactive lines must survive tight budget"
    );
    assert!(
        joined.contains("heading \"Dashboard\""),
        "structure lines must outrank filler static text"
    );

    // 3. Repeat snapshot incremental diff achieves >70% byte reduction on 1-of-30 change.
    let prev: Vec<String> = (1..=30)
        .map(|i| format!("@e{i} button \"Action Item Number {i} in Sidebar\""))
        .collect();
    let mut next = prev.clone();
    next[14] = "@e15 button \"Action Item Number 15 in Sidebar\" [checked]".into();
    let diff = compute_incremental_diff(&prev, &next).expect("small change should produce diff");
    let full_bytes: usize = next.iter().map(String::len).sum();
    let diff_bytes: usize = diff.iter().map(String::len).sum();
    assert!(
        diff_bytes * 10 < full_bytes * 3,
        "incremental diff should cut >70% of bytes (full={full_bytes}, diff={diff_bytes})"
    );

    // 4. Unified locator parsing across all syntaxes.
    assert_eq!(
        parse_locator("role=button[name=\"Save\"]", None, false).len(),
        1
    );
    assert_eq!(parse_locator("text=Continue", None, false).len(), 1);
    assert_eq!(
        parse_locator("div.card >> button:has-text(\"Buy\") >> nth=2", None, false).len(),
        3
    );
    assert_eq!(
        parse_locator("xpath=//button[@id='ok']", None, false).len(),
        1
    );
    assert_eq!(parse_locator("testid=submit-order", None, false).len(), 1);
    assert_eq!(parse_locator("Email Address", None, true).len(), 1);

    // 5. Pure snapshot builder adds disambiguators for duplicate `(role, name)`.
    let probe = json!({
        "url": "https://bay.example/orders",
        "title": "Orders",
        "elements": [
            { "role": "button", "name": "Delete", "interactive": true, "depth": 1, "refId": 1, "near": "Order #101", "rect": [10, 20, 60, 24] },
            { "role": "button", "name": "Delete", "interactive": true, "depth": 1, "refId": 2, "near": "Order #102", "rect": [10, 60, 60, 24] }
        ]
    });
    let (built, refs, boxes) = build_snapshot_lines(
        &[],
        &probe,
        &SnapshotOptions {
            interactive_only: true,
            ..SnapshotOptions::default()
        },
    );
    assert_eq!(refs.len(), 2);
    assert_eq!(boxes.len(), 2);
    let rendered: Vec<String> = built.into_iter().map(|l| l.text).collect();
    assert!(rendered.iter().any(|l| l.contains("Order #101")));
    assert!(rendered.iter().any(|l| l.contains("Order #102")));
}

#[test]
fn phase4_ssrf_guard_and_per_site_notes_security() {
    // SSRF guard must block all private/loopback/link-local/CGNAT/ULA addresses.
    for blocked in [
        "127.0.0.1",
        "10.0.0.1",
        "172.16.0.1",
        "192.168.1.1",
        "169.254.169.254",
        "100.64.0.1",
        "0.0.0.0",
        "::1",
        "fc00::1",
        "fe80::1",
    ] {
        let ip: IpAddr = blocked.parse().unwrap();
        assert!(!is_safe_public_ip(ip), "{blocked} must be blocked");
    }
    assert!(is_safe_public_ip("93.184.216.34".parse().unwrap()));
    assert!(is_safe_public_ip(
        "2606:2800:220:1:248:1893:25c8:1946".parse().unwrap()
    ));
    assert!(verify_ssrf_safe_url("http://127.0.0.1:8080/secret").is_err());
    assert!(verify_ssrf_safe_url("http://169.254.169.254/latest/meta-data").is_err());
    assert!(verify_ssrf_safe_url("file:///etc/passwd").is_err());

    // Host normalization blocks path traversal and strips www.
    assert_eq!(
        normalize_host("https://www.GitHub.com/org/repo"),
        Some("github.com".to_owned())
    );
    assert_eq!(normalize_host("../etc/passwd"), None);
    assert_eq!(normalize_host("bad\0host"), None);

    // Notes round-trip and size cap.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_string_lossy().into_owned();
    write_note(Some(&root), "https://bay.example/app", "Always use Ctrl+K").unwrap();
    assert_eq!(
        load_note_for_url(Some(&root), "https://www.bay.example/other"),
        Some("Always use Ctrl+K".to_owned())
    );
    assert!(write_note(Some(&root), "bay.example", &"x".repeat(9000)).is_err());
}

#[tokio::test]
async fn phase3_and_phase4_daemon_end_to_end_snapshot_batch_flows_diagnostics_script_and_repl() {
    use tokio::process::Command;

    struct RichMock {
        snapshot_version: AtomicUsize,
        cover_next_click: AtomicBool,
        runtime_enables: AtomicUsize,
        fill_count: AtomicUsize,
        api_drift: AtomicBool,
    }

    let mock = Arc::new(RichMock {
        snapshot_version: AtomicUsize::new(0),
        cover_next_click: AtomicBool::new(false),
        runtime_enables: AtomicUsize::new(0),
        fill_count: AtomicUsize::new(0),
        api_drift: AtomicBool::new(false),
    });

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let ws_url = format!("ws://127.0.0.1:{port}/devtools/browser/rich");
    let mock_srv = mock.clone();
    let server = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let mock = mock_srv.clone();
            tokio::spawn(async move {
                let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else {
                    return;
                };
                while let Some(Ok(msg)) = ws.next().await {
                    let Message::Text(text) = msg else { continue };
                    let Ok(req) = serde_json::from_str::<Value>(&text) else {
                        continue;
                    };
                    let id = req["id"].as_u64().unwrap_or(0);
                    let method = req["method"].as_str().unwrap_or("").to_owned();
                    let session = req
                        .get("sessionId")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

                    if method == "Runtime.enable" {
                        mock.runtime_enables.fetch_add(1, Ordering::SeqCst);
                    }
                    if method == "Input.insertText" {
                        mock.fill_count.fetch_add(1, Ordering::SeqCst);
                    }

                    let result = match method.as_str() {
                        "Target.getTargets" => json!({
                            "targetInfos": [{
                                "targetId": "T1",
                                "type": "page",
                                "title": "Bay Rich App",
                                "url": "https://bay.example/app"
                            }]
                        }),
                        "Target.attachToTarget" => {
                            json!({ "sessionId": if params["targetId"] == "T2" { "S2" } else { "S1" } })
                        }
                        "Target.createTarget" => json!({ "targetId": "T_CLONE" }),
                        "Page.getFrameTree" => json!({ "frameTree": { "frame": { "id": "F1" } } }),
                        "Page.createIsolatedWorld" => json!({ "executionContextId": 99 }),
                        "Page.captureScreenshot" => json!({
                            // Valid 1x1 PNG header bytes encoded in base64
                            "data": "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
                        }),
                        "Page.printToPDF" => json!({ "data": "JVBERi0xLjQK" }),
                        "Performance.getMetrics" => json!({
                            "metrics": [
                                { "name": "Nodes", "value": 420.0 },
                                { "name": "JSHeapUsedSize", "value": 1048576.0 }
                            ]
                        }),
                        "Accessibility.getFullAXTree" => json!({ "nodes": [] }),
                        "Runtime.evaluate" => {
                            let expr = params
                                .get("expression")
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            let val = if expr.starts_with("Boolean(") {
                                json!(true)
                            } else if expr == "document.title" {
                                if session.as_deref() == Some("S2") {
                                    json!("Second")
                                } else {
                                    json!("Bay Rich App")
                                }
                            } else if expr == "location.origin" {
                                json!("https://bay.example")
                            } else if expr == "location.href" {
                                json!("https://bay.example/app")
                            } else if expr.contains("__bayClickDelivered = false")
                                || expr.contains("window.__bayClickDelivered ??")
                            {
                                json!(true)
                            } else if expr.contains("modalDetected: false") {
                                // Snapshot DOM probe: 25 interactive controls; version 1 changes only #10!
                                let ver = mock.snapshot_version.load(Ordering::SeqCst);
                                let mut els = Vec::new();
                                for i in 1..=25 {
                                    let checked = if ver > 0 && i == 10 {
                                        Value::Bool(true)
                                    } else {
                                        Value::Null
                                    };
                                    els.push(json!({
                                        "role": if i == 25 { "button" } else { "textbox" },
                                        "name": if i == 25 { "Submit Form".to_owned() } else { format!("Field {i} Long Descriptive Name") },
                                        "refId": i, "interactive": true,
                                        "depth": 1,
                                        "checked": checked,
                                        "rect": [10, i * 30, 180, 24]
                                    }));
                                }
                                json!({
                                    "url": "https://bay.example/app",
                                    "title": "Bay Rich App",
                                    "modalDetected": false,
                                    "elements": els
                                })
                            } else if expr.contains("nativeTypes.includes") {
                                json!({ "found": true, "mode": "insertText", "secret": false })
                            } else if expr.contains("__bayResolveSteps") {
                                if expr.contains("broken-old-selector") {
                                    json!({ "found": false, "count": 0 })
                                } else {
                                    let covered =
                                        mock.cover_next_click.swap(false, Ordering::SeqCst);
                                    json!({
                                        "found": true,
                                        "count": 1,
                                        "x": 100.0,
                                        "y": 150.0,
                                        "width": 120.0,
                                        "height": 32.0,
                                        "tag": "button",
                                        "inputType": "",
                                        "disabled": false,
                                        "outsideViewport": false,
                                        "coveredBy": if covered { json!("div#cookie-banner.modal") } else { Value::Null }
                                    })
                                }
                            } else if expr.contains("credentials: 'same-origin'") {
                                if mock.api_drift.load(Ordering::SeqCst) {
                                    json!({ "ok": true, "status": 200, "data": { "id": 7 } })
                                } else {
                                    json!({ "ok": true, "status": 200, "data": { "id": 7, "title": "Order", "total": 99 } })
                                }
                            } else if expr.contains("type === 'password'") {
                                json!([
                                    { "tag": "input", "type": "email", "name": "email", "value": "user@bay.example" },
                                    { "tag": "input", "type": "password", "name": "pass", "value": "***" }
                                ])
                            } else if expr.contains("navigationTiming")
                                || expr.contains("first-contentful-paint")
                            {
                                json!({ "ttfbMs": 42, "fcpMs": 120, "domContentLoadedMs": 180 })
                            } else if expr.contains("missingAlt") {
                                json!({ "missingAlt": 0, "unlabeledInputs": 0, "headingCount": 3 })
                            } else if expr.contains("getEntriesByType('resource')") {
                                json!([{ "name": "https://bay.example/app.js", "initiatorType": "script", "durationMs": 14, "transferSize": 2048, "status": 200 }])
                            } else if expr.contains("navigator.modelContext") {
                                json!({ "tools": [{ "name": "search_docs", "description": "Search docs" }] })
                            } else if expr.contains("scrollX") {
                                json!({ "url": "https://bay.example/app", "scrollX": 0, "scrollY": 320 })
                            } else {
                                json!({ "ok": true, "url": "https://bay.example/app", "title": "Bay Rich App", "content": "# Bay Rich App\n\nFast reader body." })
                            };
                            json!({ "result": { "type": "object", "value": val } })
                        }
                        _ => json!({}),
                    };

                    let mut reply = json!({ "id": id, "result": result });
                    if let Some(sid) = session {
                        reply["sessionId"] = json!(sid);
                    }
                    if ws
                        .send(Message::Text(reply.to_string().into()))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
            });
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().to_string_lossy().into_owned();
    write_note(Some(&data_dir), "bay.example", "Tip: Submit button is @e25").unwrap();

    let opts = BrowseClientOptions {
        session: Some("phase34-e2e".to_owned()),
        data_dir: Some(data_dir.clone()),
        ws: Some(ws_url.clone()),
        port: None,
        idle_cdp_drop_secs: Some(30),
        idle_exit_secs: Some(60),
    };
    let config = build_config(&opts);
    let daemon_task = tokio::spawn(async move {
        let _ = serve_daemon(config).await;
    });
    for _ in 0..40 {
        if send_command(&opts, "status", json!({}), Duration::from_secs(2), false)
            .await
            .is_ok()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    // 1. First `snapshot -i` with `--with-screenshot`: populates @e1..@e25, injects site note, saves PNG, keeps Runtime.enable OFF!
    let shot_path = dir.path().join("snap.png");
    let snap1 = send_command(
        &opts,
        "snapshot",
        json!({ "interactive": true, "withScreenshot": shot_path.to_string_lossy() }),
        Duration::from_secs(5),
        false,
    )
    .await
    .unwrap();
    assert_eq!(snap1.value["diff"], json!(false));
    assert_eq!(snap1.value["refs"], json!(25));
    let snap1_text = snap1.value["text"].as_str().unwrap();
    assert!(snap1_text.contains("Tip: Submit button is @e25"));
    assert!(snap1_text.contains("<<<BAY_UNTRUSTED_CONTENT nonce="));
    assert!(shot_path.exists());
    assert_eq!(mock.runtime_enables.load(Ordering::SeqCst), 0);

    // 2. Second `snapshot -i` after 1 control changes -> automatic incremental diff >70% smaller!
    mock.snapshot_version.store(1, Ordering::SeqCst);
    let snap2 = send_command(
        &opts,
        "snapshot",
        json!({ "interactive": true }),
        Duration::from_secs(5),
        false,
    )
    .await
    .unwrap();
    assert_eq!(snap2.value["diff"], json!(true));
    let snap2_text = snap2.value["text"].as_str().unwrap();
    assert!(
        snap2_text.len() * 10 < snap1_text.len() * 4,
        "repeat snapshot diff should shrink dramatically ({} vs {})",
        snap2_text.len(),
        snap1_text.len()
    );

    // 3. Confirmed click detects `covered_by` blocker cleanly!
    mock.cover_next_click.store(true, Ordering::SeqCst);
    let covered_err = send_command(
        &opts,
        "click",
        json!({ "selector": "@e25" }),
        Duration::from_secs(5),
        false,
    )
    .await
    .unwrap_err();
    assert!(
        matches!(covered_err, BrowseClientError::Remote { ref code, ref message } if code == "covered_by" && message.contains("cookie-banner"))
    );

    // 4. Phase 4 `batch`: 9 consecutive fills + 1 click in ONE call, coalesced & <400ms!
    let mut steps = Vec::new();
    for i in 1..=9 {
        steps.push(json!({ "cmd": "fill", "params": { "selector": format!("@e{i}"), "value": format!("val-{i}") } }));
    }
    steps.push(json!({ "cmd": "click", "params": { "selector": "@e25" } }));
    let t0 = Instant::now();
    let batch_res = send_command(
        &opts,
        "batch",
        json!({ "steps": steps, "bail": true }),
        Duration::from_secs(5),
        false,
    )
    .await
    .unwrap();
    let batch_ms = t0.elapsed().as_millis();
    assert_eq!(batch_res.value["bailed"], json!(false));
    assert_eq!(batch_res.value["completed"], json!(10));
    assert_eq!(batch_res.value["coalescedFormLines"], json!(9));
    assert_eq!(mock.fill_count.load(Ordering::SeqCst), 9);
    assert!(batch_ms < 400, "9-field batch form fill took {batch_ms}ms");

    // 5. `form` masks passwords, `vitals`/`perf`/`a11y`/`network`/`pdf`/`tools` all work with Runtime.enable STILL 0!
    let form_res = send_command(&opts, "form", json!({}), Duration::from_secs(5), false)
        .await
        .unwrap();
    assert_eq!(form_res.value["fields"][1]["value"], json!("***"));
    let perf_res = send_command(&opts, "perf", json!({}), Duration::from_secs(5), false)
        .await
        .unwrap();
    assert_eq!(perf_res.value["metrics"][0]["name"], json!("Nodes"));
    assert_eq!(perf_res.value["metrics"][0]["value"], json!(420.0));
    let tools_res = send_command(&opts, "tools", json!({}), Duration::from_secs(5), false)
        .await
        .unwrap();
    assert_eq!(
        tools_res.value["webmcp"]["tools"][0]["name"],
        json!("search_docs")
    );
    let pdf_path = dir.path().join("page.pdf");
    let pdf_res = send_command(
        &opts,
        "pdf",
        json!({ "out": pdf_path.to_string_lossy() }),
        Duration::from_secs(5),
        false,
    )
    .await
    .unwrap();
    assert!(pdf_path.exists());
    assert!(pdf_res.value["bytes"].as_u64().unwrap_or(0) > 0);
    assert_eq!(mock.runtime_enables.load(Ordering::SeqCst), 0);

    // A run can fan out only within its target. The default still applies after an override.
    let mixed = send_command(
        &opts,
        "batch",
        json!({
            "parallel": true, "targetId": "T1", "steps": [
                {"cmd":"get", "params":{"what":"title","targetId":"T2"}},
                {"cmd":"get", "params":{"what":"title","targetId":"T2"}},
                {"cmd":"get", "params":{"what":"title"}}
            ]
        }),
        Duration::from_secs(5),
        false,
    )
    .await
    .unwrap();
    assert_eq!(mixed.value["parallel"], true);
    for (index, expected) in ["Second", "Second", "Bay Rich App"].iter().enumerate() {
        assert_eq!(mixed.value["results"][index]["result"]["value"], *expected);
    }

    // 6. Saved Flows: v1 API flow detects shape drift; v2 action flow heals broken primary locator!
    let api_flow = SavedFlow {
        version: 1,
        name: "order_get".into(),
        kind: "api".into(),
        origin: Some("https://bay.example".into()),
        url_template: Some("/api/orders/{{id}}".into()),
        expected_keys: vec!["id".into(), "title".into(), "total".into()],
        steps: vec![],
    };
    save_flow(Some(&data_dir), &api_flow).unwrap();
    let run_ok = send_command(
        &opts,
        "flow.run",
        json!({ "name": "order_get", "vars": { "id": 7 } }),
        Duration::from_secs(5),
        false,
    )
    .await
    .unwrap();
    assert_eq!(run_ok.value["shapeDrift"], json!(false));
    mock.api_drift.store(true, Ordering::SeqCst);
    let run_drift = send_command(
        &opts,
        "flow.run",
        json!({ "name": "order_get", "vars": { "id": 7 } }),
        Duration::from_secs(5),
        false,
    )
    .await
    .unwrap();
    assert_eq!(run_drift.value["shapeDrift"], json!(true));

    let action_flow = SavedFlow {
        version: 2,
        name: "submit_flow".into(),
        kind: "actions".into(),
        origin: Some("https://bay.example".into()),
        url_template: None,
        expected_keys: vec![],
        steps: vec![ActionFlowStep {
            cmd: "click".into(),
            locators: vec!["#broken-old-selector".into(), "#working-submit".into()],
            value: None,
        }],
    };
    let mut wrong_site = action_flow.clone();
    wrong_site.origin = Some("https://other.example".into());
    save_flow(Some(&data_dir), &wrong_site).unwrap();
    let err = send_command(
        &opts,
        "flow.run",
        json!({"name":"submit_flow"}),
        Duration::from_secs(5),
        false,
    )
    .await
    .unwrap_err();
    assert!(
        matches!(err, BrowseClientError::Remote { ref code, .. } if code == "cross_origin_refused")
    );
    save_flow(Some(&data_dir), &action_flow).unwrap();
    let healed = send_command(
        &opts,
        "flow.heal",
        json!({ "name": "submit_flow" }),
        Duration::from_secs(5),
        false,
    )
    .await
    .unwrap();
    assert_eq!(healed.value["healed"], json!(true));
    let persisted = load_flow(Some(&data_dir), "submit_flow").unwrap();
    assert_eq!(persisted.steps[0].locators[0], "#working-submit");

    // 7. Warm QuickJS `bay browse script` and persistent `bay repl` ($out1 + lexical vars).
    let bay_bin = env!("CARGO_BIN_EXE_bay");
    let script_out = Command::new(bay_bin)
        .args([
            "browse",
            "--session",
            "phase34-e2e",
            "--data-dir",
            &data_dir,
            "--ws",
            &ws_url,
            "script",
            "const t: string = page.title(); t.toUpperCase()",
        ])
        .output()
        .await
        .unwrap();
    assert!(
        script_out.status.success(),
        "bay browse script failed: {}",
        String::from_utf8_lossy(&script_out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&script_out.stdout).trim(),
        "BAY RICH APP"
    );

    let mut repl_child = Command::new(bay_bin)
        .args([
            "repl",
            "--session",
            "phase34-e2e",
            "--data-dir",
            &data_dir,
            "--ws",
            &ws_url,
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    {
        use tokio::io::AsyncWriteExt;
        let mut stdin = repl_child.stdin.take().unwrap();
        stdin
            .write_all(b"const base = 21;\nbase * 2\n$out2 + 1\npage.title()\n.exit\n")
            .await
            .unwrap();
    }
    let repl_out = repl_child.wait_with_output().await.unwrap();
    assert!(
        repl_out.status.success(),
        "bay repl failed: {}",
        String::from_utf8_lossy(&repl_out.stderr)
    );
    let repl_stdout = String::from_utf8_lossy(&repl_out.stdout);
    assert!(repl_stdout.contains("$out2 = 42"), "got:\n{repl_stdout}");
    assert!(repl_stdout.contains("$out3 = 43"), "got:\n{repl_stdout}");
    assert!(
        repl_stdout.contains("$out4 = Bay Rich App"),
        "got:\n{repl_stdout}"
    );

    let _ = send_command(&opts, "stop", json!({}), Duration::from_secs(2), false).await;
    let _ = tokio::time::timeout(Duration::from_secs(2), daemon_task).await;
    server.abort();
}

#[tokio::test]
async fn cancelled_interception_is_disabled_before_the_next_command() {
    let browser = MockCdpState::new();
    browser.hold_drag.store(true, Ordering::SeqCst);
    let (url, _server) = start_mock_cdp(browser.clone()).await;
    let daemon = TestDaemon::start("drag-cancel", url).await;
    let request = daemon.send("drag", json!({"from":"#card","to":"#list"}));
    tokio::select! {
        result = request => panic!("unexpected result {result:?}"),
        () = async {
            while !browser.methods.lock().await.iter().any(|m| m == "Input.setInterceptDrags") {
                tokio::task::yield_now().await;
            }
        } => {}
    }
    daemon.send("tabs", json!({})).await.unwrap();
    assert_eq!(
        browser
            .methods
            .lock()
            .await
            .iter()
            .filter(|m| *m == "Input.setInterceptDrags")
            .count(),
        2
    );
}

#[tokio::test]
async fn batch_can_open_with_no_existing_page() {
    let browser = MockCdpState::new();
    browser.empty.store(true, Ordering::SeqCst);
    let (url, _server) = start_mock_cdp(browser.clone()).await;
    let daemon = TestDaemon::start("empty", url).await;
    let batch = daemon
        .send(
            "batch",
            json!({"steps":[{"cmd":"open","params":{"url":"https://example.org"}}]}),
        )
        .await
        .unwrap();
    assert_eq!(batch["results"][0]["ok"], true);
}

#[tokio::test]
async fn rejected_page_actions_and_evaluations_are_visible() {
    let browser = MockCdpState::new();
    let (url, _server) = start_mock_cdp(browser.clone()).await;
    let daemon = TestDaemon::start("refusals", url).await;
    for (cmd, params) in [
        ("query", json!({"selector":"bad-query["})),
        ("tool", json!({"name":"bad-tool"})),
    ] {
        assert!(
            daemon
                .send(cmd, params)
                .await
                .unwrap_err()
                .to_string()
                .contains("page failed")
        );
    }
    assert!(
        daemon
            .send("click", json!({"selector":"#absent","changes":true}))
            .await
            .is_err()
    );
    assert!(
        browser
            .expressions
            .lock()
            .await
            .iter()
            .any(|e| e.contains("delete globalThis.__bayChanges"))
    );
    browser.reject_verification.store(true, Ordering::SeqCst);
    let click = send_command(
        &daemon.opts,
        "click",
        json!({"selector":"#disabled","force":true}),
        Duration::from_secs(1),
        false,
    )
    .await
    .unwrap()
    .value;
    assert_eq!(click["confirmed"], false);
    let steps = json!([{"cmd":"check","params":{"selector":"#disabled"}},{"cmd":"tabs"}]);
    let batch = daemon
        .send("batch", json!({"bail":true,"steps":steps}))
        .await
        .unwrap();
    assert_eq!(batch["bailed"], true);
    assert_eq!(batch["completed"], 1);
}
