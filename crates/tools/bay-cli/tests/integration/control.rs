//! End-to-end integration tests between `bay_runtime::control::ControlServer` and
//! `bay_cli::control_client::ControlClient` (plus the `bay call` / `bay methods` binary).

use std::time::{Duration, Instant};

use bay_cli::control_client::{ControlClient, ControlClientError};
use bay_runtime::control::{
    ControlError, ControlEvent, ControlServer, check_client_protocol, control_channel,
    hello_payload, method_catalog_json, reply_err, reply_ok,
};
use serde_json::{Value, json};

#[tokio::test]
async fn native_control_socket_round_trips_and_measures_low_latency() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("BayControl.sock");
    let (tx, rx) = control_channel();
    let mut server = ControlServer::start(sock.clone(), tx).unwrap();

    let responder = std::thread::spawn(move || {
        while let Ok(event) = rx.recv_blocking() {
            if let ControlEvent::Request(inbound) = event {
                let id = inbound.request.id.clone();
                let answer = match inbound.request.method.as_str() {
                    "hello" => match check_client_protocol(&inbound.request.params, "1.9.0") {
                        Ok(()) => reply_ok(id, hello_payload("1.9.0")),
                        Err(err) => reply_err(id, err),
                    },
                    "ping" => reply_ok(id, json!({ "ok": true })),
                    "methods" => {
                        let filter = inbound.request.params.get("name").and_then(Value::as_str);
                        match method_catalog_json(filter) {
                            Ok(val) => reply_ok(id, val),
                            Err(err) => reply_err(id, err),
                        }
                    }
                    "plugins.list" => reply_ok(id, json!({ "plugins": [] })),
                    other => reply_err(id, ControlError::unknown_method(other)),
                };
                let _ = inbound.reply.send_blocking(answer);
            }
        }
    });

    let mut client = ControlClient::connect_path(&sock, Duration::from_secs(5))
        .await
        .expect("connect + hello");
    assert_eq!(client.hello["app"], json!("Bay"));
    assert_eq!(client.hello["protocol"], json!(1));

    // Measure warm round-trip latency on the native control socket.
    let started = Instant::now();
    let pong = client
        .call("ping", json!({}), Duration::from_secs(5))
        .await
        .expect("ping");
    let elapsed = started.elapsed();
    assert_eq!(pong["ok"], json!(true));
    assert!(
        elapsed < Duration::from_millis(250),
        "expected sub-250ms even under heavy CI load, got {elapsed:?}"
    );

    // Discover methods and inspect one.
    let catalog = client
        .call("methods", json!({}), Duration::from_secs(5))
        .await
        .expect("methods");
    assert!(catalog["methods"].as_array().is_some_and(|a| !a.is_empty()));

    // Native plugins dispatch works without CDP polling.
    let plugins = client
        .call("plugins.list", json!({}), Duration::from_secs(5))
        .await
        .expect("plugins.list");
    assert_eq!(plugins["plugins"], json!([]));

    // Unknown method returns typed Remote error with exit code 1.
    let err = client
        .call("does.not.exist", json!({}), Duration::from_secs(5))
        .await
        .unwrap_err();
    assert_eq!(err.exit_code(), 1);
    assert!(matches!(err, ControlClientError::Remote { code, .. } if code == "unknown_method"));

    drop(client);
    server.stop();
    let _ = responder.join();
}
