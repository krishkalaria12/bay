//! End-to-end integration tests between `bay_runtime::control::ControlServer` and
//! `bay_cli::control_client::ControlClient` (plus the `bay call` / `bay methods` binary).

use std::time::{Duration, Instant};

use bay_cli::control_client::{ControlClient, ControlClientError};
use bay_runtime::control::{
    ControlError, ControlEvent, ControlServer, check_client_protocol, control_channel,
    hello_payload, method_catalog_json, reply_err, reply_ok,
};
use serde_json::{Value, json};

#[test]
fn cli_and_host_agree_on_native_and_devtools_endpoints() {
    let root = std::path::Path::new("test profile");
    let docs = bay_cli::browsing::documents_root(root);
    assert_eq!(
        bay_cli::control_client::socket_path(root.to_str()),
        bay_runtime::control::control_socket_path(&docs),
    );
    assert_eq!(
        bay_runtime::control::devtools_control_file(&docs),
        Some(bay_cli::endpoint::chromium_root(root).join(bay_cli::endpoint::CONTROL_FILE)),
    );
}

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

#[tokio::test]
async fn phase1_end_to_end_workspace_apply_and_offline_config_theme() {
    use std::collections::HashMap;
    use std::process::Command;

    use bay_runtime::control::{
        dispatch_store_method, execute_apply, list_commands_json, method_catalog_filtered_json,
    };

    let dir = tempfile::tempdir().unwrap();
    let docs_dir = bay_cli::browsing::documents_root(dir.path());
    std::fs::create_dir_all(&docs_dir).unwrap();
    let sock = bay_runtime::control::control_socket_path(&docs_dir);
    let (tx, rx) = control_channel();
    let mut server = ControlServer::start(sock.clone(), tx).unwrap();

    // Live mock Bay server backed by a real `bay_state::Browser` + Phase 1 runtime dispatcher!
    let responder = std::thread::spawn(move || {
        let mut browser =
            bay_state::Browser::new(bay_state::store::resolve_typed, bay_runtime::clock::now_ms);
        let _ = browser.create_window(bay_state::store::CreateWindow {
            url: Some("https://start.example".to_owned()),
            ..Default::default()
        });
        let facts = HashMap::new();

        while let Ok(event) = rx.recv_blocking() {
            if let ControlEvent::Request(inbound) = event {
                let id = inbound.request.id.clone();
                let method = inbound.request.method.as_str();
                let params = &inbound.request.params;
                let answer = match method {
                    "hello" => match check_client_protocol(params, "1.9.0") {
                        Ok(()) => reply_ok(id, hello_payload("1.9.0")),
                        Err(err) => reply_err(id, err),
                    },
                    "ping" => reply_ok(id, json!({ "ok": true })),
                    "methods" => {
                        let name = params.get("name").and_then(Value::as_str);
                        let area = params.get("area").and_then(Value::as_str);
                        match method_catalog_filtered_json(name, area) {
                            Ok(val) => reply_ok(id, val),
                            Err(err) => reply_err(id, err),
                        }
                    }
                    "commands.list" => reply_ok(id, list_commands_json(|_| true)),
                    "apply" => match execute_apply(&mut browser, params, &facts) {
                        Ok(out) => reply_ok(id, out.value),
                        Err(err) => reply_err(id, err),
                    },
                    other => match dispatch_store_method(&mut browser, other, params, &facts) {
                        Ok(Some(out)) => reply_ok(id, out.value),
                        Ok(None) => reply_err(id, ControlError::unknown_method(other)),
                        Err(err) => reply_err(id, err),
                    },
                };
                let _ = inbound.reply.send_blocking(answer);
            }
        }
    });

    let bay_bin = env!("CARGO_BIN_EXE_bay");
    let data_arg = dir.path().to_string_lossy().into_owned();

    // 1. `bay methods --area tabs --json`
    let out = Command::new(bay_bin)
        .args([
            "methods",
            "--area",
            "tabs",
            "--json",
            "--data-dir",
            &data_arg,
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let parsed: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(parsed["methods"].as_array().unwrap().len() >= 15);

    // 2. `bay apply` with $0.id/$1.id backrefs creates a space, 3 tabs, and a group atomically!
    let ops = json!([
        { "op": "spaces.create", "name": "Research", "color": "green" },
        { "op": "tabs.open", "url": "https://one.example", "spaceId": "$0.id", "background": true },
        { "op": "tabs.open", "url": "https://two.example", "spaceId": "$0.id", "background": true },
        { "op": "groups.create", "name": "Papers", "tabIds": ["$1.id", "$2.id"] }
    ]);
    let out = Command::new(bay_bin)
        .args(["apply", &ops.to_string(), "--json", "--data-dir", &data_arg])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let applied: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(applied["applied"], json!(4));

    // 3. `bay tabs --json`, `bay groups --json`, `bay spaces --json`, `bay windows --json`, `bay commands --json`
    for sub in ["tabs", "groups", "spaces", "windows", "commands"] {
        let out = Command::new(bay_bin)
            .args([sub, "--json", "--data-dir", &data_arg])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "`bay {sub}` failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // 4. `bay config set cliControl false` is strictly refused (control-switch sovereignty).
    let refused = Command::new(bay_bin)
        .args([
            "config",
            "set",
            "cliControl",
            "false",
            "--data-dir",
            &data_arg,
        ])
        .output()
        .unwrap();
    assert!(!refused.status.success());

    // 5. `bay theme appearance dark` updates live settings via socket.
    let out = Command::new(bay_bin)
        .args([
            "theme",
            "appearance",
            "dark",
            "--json",
            "--data-dir",
            &data_arg,
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    // Stop server and verify offline `bay config` + `bay theme` work directly on session.json!
    server.stop();
    let _ = responder.join();

    let out = Command::new(bay_bin)
        .args([
            "config",
            "set",
            "density",
            "compact",
            "--offline",
            "--json",
            "--data-dir",
            &data_arg,
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = Command::new(bay_bin)
        .args([
            "config",
            "get",
            "density",
            "--offline",
            "--json",
            "--data-dir",
            &data_arg,
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let val: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(val["value"], json!("compact"));
}

#[test]
fn fresh_offline_edits_write_a_session_the_desktop_can_read() {
    let root = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_bay"))
            .env("BAY_DATA_DIR", root.path())
            .args(args)
            .output()
            .unwrap()
    };
    let dir = bay_state::DataDir::new(bay_cli::browsing::documents_root(root.path()));
    assert!(
        !run(&["theme", "--offline", "space", "missing", "--color", "blue"])
            .status
            .success()
    );
    assert!(!dir.root().join("session.json").exists());
    let set = run(&["config", "--offline", "set", "adaptiveDarkMode", "true"]);
    assert!(set.status.success(), "{:?}", set.stderr);
    let saved = bay_state::Session::load(&dir, 1.).unwrap().unwrap();
    assert!(!saved.spaces.is_empty());
    assert_eq!(saved.settings["adaptiveDarkMode"], true);
    let dark = run(&["theme", "--offline", "--json", "adaptive-dark"]);
    assert!(dark.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&dark.stdout).unwrap()["enabled"],
        true
    );
}
