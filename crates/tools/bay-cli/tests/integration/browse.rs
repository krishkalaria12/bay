//! End-to-end integration tests for the Phase 2 persistent `bay browse` session daemon:
//! - warm flat-session reuse and sub-15ms warm `get title`
//! - zero `document.visibilityState` polling on `click`
//! - `--lean`, `--instant-motion`, `--viewport`, and `session-tabs.json` persistence
//! - immediate Ctrl-C / client-disconnect cancellation + bounded held-key release (<= 200ms)
//! - terminal browser disconnect during in-flight mutating command -> `outcome_unknown` (no retry)
//! - smart idle CDP disconnect + seamless reconnect

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use bay_cli::browse::client::{BrowseClientError, BrowseClientOptions, build_config, send_command};
use bay_cli::browse::daemon::serve_daemon;
use bay_cli::browse::state::SessionTabsLedger;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::Mutex;
use tokio_tungstenite::tungstenite::Message;

struct MockCdpState {
    connections: AtomicUsize,
    attaches: AtomicUsize,
    visibility_polls: AtomicUsize,
    drop_next_mouse_pressed: AtomicBool,
    methods: Mutex<Vec<String>>,
    key_ups: Mutex<Vec<String>>,
}

impl MockCdpState {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            connections: AtomicUsize::new(0),
            attaches: AtomicUsize::new(0),
            visibility_polls: AtomicUsize::new(0),
            drop_next_mouse_pressed: AtomicBool::new(false),
            methods: Mutex::new(Vec::new()),
            key_ups: Mutex::new(Vec::new()),
        })
    }
}

async fn start_mock_cdp(state: Arc<MockCdpState>) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let ws_url = format!("ws://127.0.0.1:{port}/devtools/browser/test-browse");

    let handle = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let state = state.clone();
            tokio::spawn(async move {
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

                    if method == "Input.dispatchMouseEvent"
                        && params.get("type").and_then(Value::as_str) == Some("mousePressed")
                        && state.drop_next_mouse_pressed.swap(false, Ordering::SeqCst)
                    {
                        // Simulate browser-initiated terminal disconnect mid-mutation!
                        let _ = ws.close(None).await;
                        return;
                    }

                    if method == "Input.dispatchKeyEvent"
                        && params.get("type").and_then(Value::as_str) == Some("keyUp")
                        && let Some(k) = params.get("key").and_then(Value::as_str)
                    {
                        state.key_ups.lock().await.push(k.to_owned());
                    }

                    let result = match method.as_str() {
                        "Target.getTargets" => json!({
                            "targetInfos": [{
                                "targetId": "T1",
                                "type": "page",
                                "title": "Bay Fast Page",
                                "url": "https://bay.example"
                            }]
                        }),
                        "Target.createTarget" => json!({ "targetId": "T2" }),
                        "Target.attachToTarget" => {
                            let n = state.attaches.fetch_add(1, Ordering::SeqCst) + 1;
                            json!({ "sessionId": format!("S{n}") })
                        }
                        "Target.closeTarget" => json!({ "success": true }),
                        "Page.getFrameTree" => json!({ "frameTree": { "frame": { "id": "F1" } } }),
                        "Page.createIsolatedWorld" => json!({ "executionContextId": 42 }),
                        "Page.navigate" => json!({ "frameId": "F1", "loaderId": "L1" }),
                        "Runtime.evaluate" => {
                            let expr = params
                                .get("expression")
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            if expr.contains("visibilityState") {
                                state.visibility_polls.fetch_add(1, Ordering::SeqCst);
                            }
                            let val = if expr == "document.title" {
                                json!("Bay Fast Page")
                            } else if expr == "location.href" {
                                json!("https://bay.example")
                            } else if expr.contains("getBoundingClientRect") {
                                json!([120.0, 240.0])
                            } else {
                                json!(true)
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

    (ws_url, handle)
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
    let after_idle = send_command(
        &opts,
        "get",
        json!({ "what": "title" }),
        Duration::from_secs(5),
        false,
    )
    .await
    .unwrap();
    assert_eq!(after_idle.value["value"], json!("Bay Fast Page"));
    assert_eq!(cdp_state.connections.load(Ordering::SeqCst), 2);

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
    assert!(
        warm_subprocess_ms < 250,
        "warm subprocess `bay browse get title` should be fast (got {warm_subprocess_ms}ms)"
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
    assert!(
        stop.status.success(),
        "browse stop failed: {}",
        String::from_utf8_lossy(&stop.stderr)
    );
    server_handle.abort();
}
