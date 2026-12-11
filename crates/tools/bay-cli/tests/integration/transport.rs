use std::time::Duration;

use bay_cli::cdp::{Cdp, CdpFailure};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio_tungstenite::tungstenite::Message;

#[tokio::test]
async fn navigation_waits_for_its_own_document_in_rust_and_exec() {
    use bay_cli::browser::Session;
    use bay_cli::endpoint::Endpoint;
    use bay_cli::engine::{self, ExecOptions};

    tokio::task::LocalSet::new().run_until(async {
    for javascript in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = Endpoint {
            ws: format!(
                "ws://{}/devtools/browser/navigation",
                listener.local_addr().unwrap()
            ),
            source: "navigation fixture".into(),
            explicit: true,
            active: None,
        };
        let (waiting, started) = oneshot::channel();
        let (finish, current_load) = oneshot::channel();
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(socket).await.unwrap();
            let mut waiting = Some(waiting);
            let mut current_load = Some(current_load);
            while let Some(Ok(message)) = socket.next().await {
                if matches!(message, Message::Close(_)) {
                    break;
                }
                let command: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
                let method = command["method"].as_str().unwrap();
                if method == "Page.enable" {
                    socket.send(Message::Text(json!({
                        "method": "Page.loadEventFired", "sessionId": "page", "params": {"timestamp": 1}
                    }).to_string().into())).await.unwrap();
                }
                let navigation = method == "Page.navigate"
                    && command["params"]["url"] == "https://next.example/";
                let result = match method {
                    "Target.getTargets" => json!({"targetInfos": []}),
                    "Target.createTarget" => json!({"targetId": "tab"}),
                    "Target.attachToTarget" => json!({"sessionId": "page"}),
                    "Runtime.evaluate" => json!({"result":{"value":"complete"}}),
                    "Page.navigate" if navigation => json!({"frameId":"main", "loaderId":"next"}),
                    "Page.navigate" if command["params"]["url"] == "https://blocked.example/" => {
                        json!({"frameId":"main", "errorText":"net::ERR_BLOCKED_BY_CLIENT"})
                    }
                    "Page.navigate" => json!({"frameId":"main"}),
                    _ => json!({}),
                };
                socket
                    .send(Message::Text(
                        json!({"id":command["id"], "result":result})
                            .to_string()
                            .into(),
                    ))
                    .await
                    .unwrap();
                if navigation {
                    socket.send(Message::Text(json!({
                        "method":"Page.loadEventFired", "sessionId":"page", "params":{"timestamp":2}
                    }).to_string().into())).await.unwrap();
                    for (frame, loader) in [("main", "previous"), ("subframe", "next")] {
                        socket
                            .send(Message::Text(
                                json!({
                                    "method":"Page.lifecycleEvent", "sessionId":"page",
                                    "params":{"name":"load", "frameId":frame, "loaderId":loader}
                                })
                                .to_string()
                                .into(),
                            ))
                            .await
                            .unwrap();
                    }
                    // Keep the new main document loading while a prior-page load and complete readyState are available.
                    waiting.take().unwrap().send(()).unwrap();
                    current_load.take().unwrap().await.unwrap();
                    socket
                        .send(Message::Text(
                            json!({
                                "method":"Page.lifecycleEvent", "sessionId":"page",
                                "params":{"name":"load", "frameId":"main", "loaderId":"next"}
                            })
                            .to_string()
                            .into(),
                        ))
                        .await
                        .unwrap();
                }
            }
        });
        let mut navigation = tokio::task::spawn_local(async move {
            if javascript {
                engine::run(
                    "const target = await newTab(); await target.goto('https://next.example/'); await target.goto('https://next.example/#fragment'); let blocked = false; try { await target.goto('https://blocked.example/'); } catch (error) { blocked = error.message.includes('ERR_BLOCKED_BY_CLIENT'); } if (!blocked) throw new Error('navigation error was lost'); 'loaded'",
                    ExecOptions { endpoint, filename:"navigation.ts".into(), root:None, timeout_seconds:Some(5.0) }
                ).await.map(|_| ()).map_err(|error| format!("{error:?}"))
            } else {
                let session = Session::new(endpoint);
                session.connect().await.map_err(|error| error.to_string())?;
                let tab = session.tab_for("tab");
                let result = async {
                    tab.goto("https://next.example/").await?;
                    tab.goto("https://next.example/#fragment").await?;
                    let error = tab.goto("https://blocked.example/").await.unwrap_err();
                    assert!(error.to_string().contains("ERR_BLOCKED_BY_CLIENT"));
                    Ok::<(), bay_cli::browser::BrowserError>(())
                }
                .await;
                session.close().await;
                result.map_err(|error| error.to_string())
            }
        });
        tokio::time::timeout(Duration::from_secs(2), started)
            .await
            .unwrap()
            .unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(100), &mut navigation)
                .await
                .is_err(),
            "old main-frame or unrelated-frame loads must not finish navigation, javascript={javascript}"
        );
        finish.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(3), navigation)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        tokio::time::timeout(Duration::from_secs(2), server)
            .await
            .unwrap()
            .unwrap();
    }
    }).await;
}

#[tokio::test]
async fn close_releases_the_socket_and_pending_requests_without_stopping_the_runtime() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (sent, received) = oneshot::channel();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(socket).await.unwrap();
        let message = socket.next().await.unwrap().unwrap();
        let command: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
        assert_eq!(command["method"], "Runtime.enable");
        sent.send(()).unwrap();
        assert!(matches!(socket.next().await, Some(Ok(Message::Close(_)))));
    });
    let cdp = Cdp::new();
    cdp.open(&format!("ws://{address}"), 1_000).await.unwrap();
    let pending_cdp = cdp.clone();
    let pending = tokio::spawn(async move {
        pending_cdp
            .call("Runtime.enable", &json!({}), None, 0)
            .await
    });
    received.await.unwrap();
    let ((), ()) = tokio::join!(cdp.close(), cdp.close());
    assert_eq!(pending.await.unwrap(), Err(CdpFailure::Lost));
    assert_eq!(cdp.next_event().await, json!({"closed": true}));
    assert_eq!(cdp.next_event().await, json!({"closed": true}));
    assert_eq!(
        cdp.call("Runtime.enable", &json!({}), None, 0).await,
        Err(CdpFailure::Lost)
    );
    tokio::time::timeout(Duration::from_secs(2), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn expect_navigation_ignores_prior_document_and_subframe_loads() {
    use bay_cli::endpoint::Endpoint;
    use bay_cli::engine::{self, ExecOptions};

    tokio::task::LocalSet::new().run_until(async {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = Endpoint {
        ws: format!("ws://{}/devtools/browser/expect-navigation", listener.local_addr().unwrap()),
        source: "expect navigation fixture".into(),
        explicit: true,
        active: None,
    };
    let (waiting, started) = oneshot::channel();
    let (finish, next_document) = oneshot::channel();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(socket).await.unwrap();
        let mut waiting = Some(waiting);
        let mut next_document = Some(next_document);
        let mut loader = "previous";
        while let Some(Ok(message)) = socket.next().await {
            if matches!(message, Message::Close(_)) { break; }
            let command: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
            let method = command["method"].as_str().unwrap();
            let navigation = method == "Page.navigate" && command["params"]["url"] == "https://next.example/";
            let result = match method {
                "Target.getTargets" => json!({"targetInfos":[]}),
                "Target.createTarget" => json!({"targetId":"tab"}),
                "Target.attachToTarget" => json!({"sessionId":"page"}),
                "Page.getFrameTree" => json!({"frameTree":{"frame":{"id":"main", "loaderId":loader}}}),
                "Page.navigate" if navigation => json!({"frameId":"main", "loaderId":"next"}),
                _ => json!({}),
            };
            socket.send(Message::Text(json!({"id":command["id"], "result":result}).to_string().into())).await.unwrap();
            if navigation {
                for event in [
                    json!({"method":"Page.frameNavigated", "params":{"frame":{"id":"child", "parentId":"main", "loaderId":"child"}}}),
                    json!({"method":"Page.loadEventFired", "params":{"timestamp":1}}),
                    json!({"method":"Page.lifecycleEvent", "params":{"name":"load", "frameId":"main", "loaderId":"previous"}}),
                ] {
                    let mut event = event;
                    event["sessionId"] = json!("page");
                    socket.send(Message::Text(event.to_string().into())).await.unwrap();
                }
                waiting.take().unwrap().send(()).unwrap();
                next_document.take().unwrap().await.unwrap();
                loader = "next";
                for event in [
                    json!({"method":"Page.frameNavigated", "params":{"frame":{"id":"main", "loaderId":"next"}}}),
                    json!({"method":"Page.lifecycleEvent", "params":{"name":"load", "frameId":"main", "loaderId":"next"}}),
                ] {
                    let mut event = event;
                    event["sessionId"] = json!("page");
                    socket.send(Message::Text(event.to_string().into())).await.unwrap();
                }
            } else if method == "Page.navigate" {
                socket.send(Message::Text(json!({
                    "method":"Page.navigatedWithinDocument", "sessionId":"page", "params":{"frameId":"main", "url":"https://next.example/#same"}
                }).to_string().into())).await.unwrap();
            }
        }
    });
    let mut navigation = tokio::task::spawn_local(async move {
        engine::run(
            "const target = await newTab(); await target.expectNavigation(() => target.send('Page.navigate', {url:'https://next.example/'}), 1000); await target.expectNavigation(() => target.send('Page.navigate', {url:'https://next.example/#same'}), 1000); 'loaded'",
            ExecOptions { endpoint, filename:"expect-navigation.ts".into(), root:None, timeout_seconds:Some(5.0) },
        ).await
    });
    tokio::time::timeout(Duration::from_secs(2), started).await.unwrap().unwrap();
    assert!(tokio::time::timeout(Duration::from_millis(100), &mut navigation).await.is_err(),
        "an old main-frame load or a child's navigation must not satisfy the action's navigation");
    finish.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(3), navigation).await.unwrap().unwrap().unwrap();
    tokio::time::timeout(Duration::from_secs(2), server).await.unwrap().unwrap();
    }).await;
}

#[tokio::test]
async fn replacing_connections_does_not_leave_authenticated_sockets_open() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        for _ in 0..3 {
            let (socket, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(socket).await.unwrap();
            assert!(matches!(socket.next().await, Some(Ok(Message::Close(_)))));
        }
    });
    for _ in 0..3 {
        let cdp = Cdp::new();
        cdp.open(&format!("ws://{address}/?token=scoped"), 1_000)
            .await
            .unwrap();
        cdp.close().await;
    }
    tokio::time::timeout(Duration::from_secs(2), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn secure_endpoints_use_trusted_certificates_and_reject_untrusted_ones() {
    use std::sync::Arc;
    use tokio::process::Command;
    use tokio_rustls::rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
    use tokio_rustls::{TlsAcceptor, rustls};

    let root = tempfile::tempdir().unwrap();
    let certificate = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let trust_file = root.path().join("trusted.pem");
    std::fs::write(&trust_file, certificate.cert.pem()).unwrap();
    #[expect(
        deprecated,
        reason = "exercise the same ring provider as the CLI TLS client"
    )]
    let provider = rustls::crypto::ring::default_provider();
    let server_config = rustls::ServerConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![certificate.cert.der().clone()],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
                certificate.signing_key.serialize_der(),
            )),
        )
        .unwrap();
    // The URL names localhost, so listen where it resolves first (::1 on Windows), not on a fixed loopback address.
    let listener = TcpListener::bind("localhost:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let acceptor = TlsAcceptor::from(Arc::new(server_config));
        let (socket, _) = listener.accept().await.unwrap();
        let socket = acceptor.accept(socket).await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(socket).await.unwrap();
        while let Some(Ok(message)) = socket.next().await {
            match message {
                Message::Text(text) => {
                    let command: Value = serde_json::from_str(&text).unwrap();
                    let result = match command["method"].as_str().unwrap() {
                        "Target.getTargets" => json!({"targetInfos": []}),
                        _ => json!({}),
                    };
                    socket
                        .send(Message::Text(
                            json!({"id": command["id"], "result": result})
                                .to_string()
                                .into(),
                        ))
                        .await
                        .unwrap();
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
        let (socket, _) = listener.accept().await.unwrap();
        assert!(
            acceptor.accept(socket).await.is_err(),
            "an untrusted certificate must fail the TLS handshake"
        );
    });
    let url = format!("wss://localhost:{}/devtools/browser/test", address.port());
    let trusted = Command::new(env!("CARGO_BIN_EXE_bay"))
        .args(["exec", "tabs.length", "--ws", &url, "--timeout", "10"])
        .env("SSL_CERT_FILE", &trust_file)
        .env("SSL_CERT_DIR", root.path().join("no-certificate-directory"))
        .env("BAY_CDP_URL", "")
        .kill_on_drop(true)
        .output();
    let trusted = tokio::time::timeout(Duration::from_secs(20), trusted)
        .await
        .unwrap()
        .unwrap();
    assert!(
        trusted.status.success(),
        "{}",
        String::from_utf8_lossy(&trusted.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&trusted.stdout).trim(), "0");
    let untrusted = Command::new(env!("CARGO_BIN_EXE_bay"))
        .args(["exec", "1", "--ws", &url, "--timeout", "10"])
        .env("SSL_CERT_FILE", root.path().join("no-certificate-file.pem"))
        .env("SSL_CERT_DIR", root.path().join("no-certificate-directory"))
        .env("BAY_CDP_URL", "")
        .kill_on_drop(true)
        .output();
    let untrusted = tokio::time::timeout(Duration::from_secs(20), untrusted)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        untrusted.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&untrusted.stderr)
    );
    let error = String::from_utf8_lossy(&untrusted.stderr);
    assert!(!error.contains("TLS support not compiled in"), "{error}");
    assert!(
        error.to_ascii_lowercase().contains("certificate"),
        "{error}"
    );
    tokio::time::timeout(Duration::from_secs(2), server)
        .await
        .unwrap()
        .unwrap();
}
