use std::path::PathBuf;

use serde_json::{Value, json};

use super::caller::{CallerKind, clean_display_name, known_agent_display_name, sanitize_caller};
use super::peer::{
    ApprovalDecision, Doorbell, DoorbellStatus, PeerClass, PeerIdentity, is_relay_or_interpreter,
};
use super::pill::{ControlPillState, PILL_LINGER_SECS};
use super::protocol::{
    MAX_JSON_DEPTH, MAX_LINE_BYTES, PROTOCOL, check_client_protocol, hello_payload,
    method_catalog_json, method_mutates, parse_request, shows_control_pill,
};

#[test]
fn parse_request_validates_shape_depth_and_whole_numbers() {
    let req = parse_request(br#"{"id":1,"method":"hello","params":{"protocol":1.0,"n":42.0}}"#)
        .expect("valid request");
    assert_eq!(req.id, json!(1));
    assert_eq!(req.method, "hello");
    assert_eq!(req.params["protocol"], json!(1));
    assert_eq!(req.params["n"], json!(42));

    // Omitted params default to empty object.
    let req = parse_request(br#"{"id":"req-1","method":"ping"}"#).expect("valid request");
    assert_eq!(req.params, json!({}));

    // Missing id or non-object params fail cleanly.
    assert!(parse_request(br#"{"method":"ping"}"#).is_err());
    assert!(parse_request(br#"{"id":1,"method":"ping","params":[1,2]}"#).is_err());
    assert!(parse_request(br#"{"id":1,"method":""}"#).is_err());

    // Oversized line fails cleanly.
    let oversized = vec![b' '; MAX_LINE_BYTES + 1];
    assert!(parse_request(&oversized).is_err());

    // Nesting past MAX_JSON_DEPTH fails cleanly.
    let deep = format!(
        r#"{{"id":1,"method":"ping","params":{{"a":{}{}}}}}"#,
        "[".repeat(MAX_JSON_DEPTH + 2),
        "]".repeat(MAX_JSON_DEPTH + 2)
    );
    assert!(parse_request(deep.as_bytes()).is_err());
}

#[test]
fn hello_and_methods_catalog_validate_protocol() {
    let payload = hello_payload("1.9.0");
    assert_eq!(payload["app"], json!("Bay"));
    assert_eq!(payload["protocol"], json!(PROTOCOL));
    assert!(check_client_protocol(&json!({"protocol": PROTOCOL}), "1.9.0").is_ok());
    assert!(check_client_protocol(&json!({"protocol": 0}), "1.9.0").is_err());

    let all = method_catalog_json(None).expect("catalog");
    let list = all["methods"].as_array().expect("methods array");
    assert!(list.iter().any(|m| m["name"] == "hello"));
    assert!(list.iter().any(|m| m["name"] == "control.devtoolsEndpoint"));
    assert!(list.iter().any(|m| m["name"] == "plugins.run"));

    assert!(!method_mutates("hello"));
    assert!(!shows_control_pill("plugins.list"));
    assert!(method_mutates("plugins.run"));
    assert!(shows_control_pill("plugins.run"));
    assert!(method_catalog_json(Some("nonexistent")).is_err());
}

#[test]
fn caller_sanitization_strips_controls_and_validates_app_paths() {
    let cleaned = clean_display_name("  \u{001b}Claude\u{202E}   Code\n\t ").unwrap();
    assert_eq!(cleaned, "Claude Code");
    assert_eq!(known_agent_display_name("claude"), Some("Claude Code"));
    assert_eq!(known_agent_display_name("CODEX"), Some("Codex"));

    let info = sanitize_caller(&json!({
        "name": "Claude Code",
        "app": "/Applications/Visual Studio Code.app",
    }))
    .expect("sanitized");
    assert_eq!(info.kind, CallerKind::Agent);
    assert_eq!(
        info.app.as_deref(),
        Some("/Applications/Visual Studio Code.app")
    );

    // Traversal or nested inner `.app` rejected.
    let bad_app = sanitize_caller(&json!({
        "name": "Tool",
        "app": "/Applications/Foo.app/Contents/Helper.app",
    }))
    .expect("name still accepted");
    assert_eq!(bad_app.app, None);
    assert_eq!(bad_app.kind, CallerKind::Unknown);
}

#[test]
fn doorbell_admits_bundled_cli_and_restricts_interpreters_to_allow_once() {
    let mut doorbell = Doorbell::default();
    let bundled = PeerIdentity::from_process(
        100,
        Some(501),
        Some(PathBuf::from(
            "/Applications/Bay.app/Contents/Resources/cli/bay",
        )),
        true,
    );
    assert_eq!(
        doorbell.check_or_ring(1, &bundled, 10.0),
        DoorbellStatus::Admitted
    );

    assert!(is_relay_or_interpreter("python3.13"));
    assert!(is_relay_or_interpreter("node"));
    assert!(is_relay_or_interpreter("socat"));
    assert!(!is_relay_or_interpreter("Raycast"));

    // Interpreter can only be allowed once — AlwaysAllow does not persist a grant.
    let python = PeerIdentity::from_process(
        200,
        Some(501),
        Some(PathBuf::from("/usr/bin/python3")),
        false,
    );
    assert_eq!(python.class, PeerClass::RelayOrInterpreter);
    let ask_id = match doorbell.check_or_ring(2, &python, 10.0) {
        DoorbellStatus::Ask(q) => {
            assert!(!q.allow_persistent);
            q.ask_id
        }
        other => panic!("expected Ask, got {other:?}"),
    };
    // Second connection from same PID joins the open ask.
    assert_eq!(
        doorbell.check_or_ring(3, &python, 11.0),
        DoorbellStatus::Joined(ask_id)
    );
    let resolved = doorbell
        .answer(ask_id, ApprovalDecision::AlwaysAllow, 12.0)
        .unwrap();
    assert!(resolved.allowed);
    assert_eq!(resolved.connections, vec![2, 3]);
    assert!(doorbell.approvals(12.0).is_empty());

    // Native app DOES persist AlwaysAllow and can be revoked.
    let app = PeerIdentity::from_process(
        300,
        Some(501),
        Some(PathBuf::from(
            "/Applications/Raycast.app/Contents/MacOS/Raycast",
        )),
        false,
    );
    assert_eq!(app.class, PeerClass::NativeApp);
    let ask_id = match doorbell.check_or_ring(4, &app, 20.0) {
        DoorbellStatus::Ask(q) => {
            assert!(q.allow_persistent);
            q.ask_id
        }
        other => panic!("expected Ask, got {other:?}"),
    };
    let resolved = doorbell
        .answer(ask_id, ApprovalDecision::AlwaysAllow, 21.0)
        .unwrap();
    assert!(resolved.allowed);
    assert_eq!(
        doorbell.check_or_ring(5, &app, 22.0),
        DoorbellStatus::Admitted
    );
    assert!(doorbell.revoke("/Applications/Raycast.app/Contents/MacOS/Raycast"));
    assert!(matches!(
        doorbell.check_or_ring(6, &app, 23.0),
        DoorbellStatus::Ask(_)
    ));
}

#[test]
fn doorbell_enforces_quiet_cooldown_after_denial() {
    let mut doorbell = Doorbell::default();
    let app = PeerIdentity::from_process(
        400,
        Some(501),
        Some(PathBuf::from("/usr/local/bin/tool")),
        false,
    );
    let ask_id = match doorbell.check_or_ring(1, &app, 100.0) {
        DoorbellStatus::Ask(q) => q.ask_id,
        other => panic!("expected Ask, got {other:?}"),
    };
    let resolved = doorbell
        .answer(ask_id, ApprovalDecision::Deny, 101.0)
        .unwrap();
    assert!(!resolved.allowed);
    assert!(matches!(
        doorbell.check_or_ring(2, &app, 110.0),
        DoorbellStatus::Refused(_)
    ));
    assert!(matches!(
        doorbell.check_or_ring(3, &app, 140.0),
        DoorbellStatus::Ask(_)
    ));
}

#[test]
fn control_pill_lingers_across_bursts_and_hides_immediately_on_stop() {
    let mut pill = ControlPillState::default();
    assert!(pill.display(0.0).is_none());

    let caller = sanitize_caller(&json!({"name": "Claude Code"})).unwrap();
    pill.note_native_activity(1, Some(caller), 10.0);
    let shown = pill.display(10.0).expect("pill visible");
    assert_eq!(shown.label, "Claude Code is controlling Bay");

    // Lingers after disconnect for PILL_LINGER_SECS.
    pill.note_native_disconnect(1, 10.5);
    assert!(pill.display(10.5 + PILL_LINGER_SECS - 0.1).is_some());
    assert!(pill.display(10.5 + PILL_LINGER_SECS + 0.1).is_none());

    // Stop hides immediately even while DevTools connections were active.
    pill.note_devtools_connections(2, 20.0);
    assert!(pill.display(20.0).is_some());
    pill.stop();
    assert!(pill.display(20.0).is_none());
}

#[cfg(unix)]
#[test]
fn unix_control_server_round_trips_requests_and_cleans_up_socket() {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;

    let dir = tempfile::tempdir().unwrap();
    let sock_path = dir.path().join("BayControl.sock");
    let (tx, rx) = async_channel::unbounded();
    let mut server = super::server::ControlServer::start(sock_path.clone(), tx).unwrap();

    // Responder thread simulating bay-app's main thread.
    let responder = std::thread::spawn(move || {
        while let Ok(event) = rx.recv_blocking() {
            if let super::server::ControlEvent::Request(inbound) = event {
                let id = inbound.request.id.clone();
                let answer = match inbound.request.method.as_str() {
                    "hello" => super::protocol::reply_ok(id, hello_payload("test-1.0")),
                    "ping" => super::protocol::reply_ok(id, json!({"ok": true})),
                    other => super::protocol::reply_err(
                        id,
                        super::protocol::ControlError::unknown_method(other),
                    ),
                };
                let _ = inbound.reply.send_blocking(answer);
            }
        }
    });

    let mut client = UnixStream::connect(&sock_path).unwrap();
    client
        .write_all(b"{\"id\":1,\"method\":\"hello\",\"params\":{\"protocol\":1}}\n")
        .unwrap();
    let mut reader = BufReader::new(client.try_clone().unwrap());
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let parsed: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(parsed["id"], json!(1));
    assert_eq!(parsed["result"]["app"], json!("Bay"));
    assert_eq!(parsed["result"]["protocol"], json!(PROTOCOL));

    // Reuse same connection for second command.
    client
        .write_all(b"{\"id\":\"p2\",\"method\":\"ping\"}\n")
        .unwrap();
    line.clear();
    reader.read_line(&mut line).unwrap();
    let parsed: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(parsed["id"], json!("p2"));
    assert_eq!(parsed["result"]["ok"], json!(true));

    drop(reader);
    drop(client);
    server.stop();
    assert!(!sock_path.exists());
    let _ = responder.join();
}
