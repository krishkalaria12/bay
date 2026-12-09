use std::time::Duration;

use bay_cli::cdp::{Cdp, CdpFailure};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio_tungstenite::tungstenite::Message;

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
