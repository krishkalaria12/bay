#![cfg(unix)]

use std::process::Stdio;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::process::Command;
use tokio_tungstenite::tungstenite::Message;

async fn interrupt_at(phase: &str, keep: bool, answer_interrupted_request: bool) -> Vec<Value> {
    signal_at(phase, keep, answer_interrupted_request, libc::SIGINT).await
}

async fn signal_at(
    phase: &str,
    keep: bool,
    answer_interrupted_request: bool,
    signal: i32,
) -> Vec<Value> {
    let directory = tempfile::tempdir().unwrap();
    let script = directory.path().join("test.user.ts");
    std::fs::write(&script, "// ==UserScript==\n// @name interruption regression\n// @match https://example.test/*\n// @noframes\n// ==/UserScript==\nconsole.log('test');\n").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let url = format!("ws://{address}/devtools/browser/test");
    let mut command = Command::new(env!("CARGO_BIN_EXE_bay"));
    command
        .args(["scripts", "test"])
        .arg(&script)
        .args([
            "--url",
            "https://example.test/page",
            "--ws",
            &url,
            "--wait",
            "0",
        ])
        .env("BAY_DATA_DIR", directory.path().join("no-bay-data"))
        .env("BAY_CDP_URL", "")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if keep {
        command.arg("--keep");
    }
    let child = command.spawn().unwrap();
    let child_id = child.id().unwrap();
    let phase = phase.to_owned();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(socket).await.unwrap();
        let mut received = Vec::new();
        let mut created_url = String::new();
        while let Some(Ok(message)) = socket.next().await {
            let Message::Text(text) = message else {
                break;
            };
            let command: Value = serde_json::from_str(&text).unwrap();
            let method = command["method"].as_str().unwrap();
            if method == "Target.createTarget" {
                created_url = command["params"]["url"].as_str().unwrap().to_owned();
            }
            received.push(command.clone());
            if method == phase {
                // SAFETY: this test owns the still-running child identified by child_id.
                assert_eq!(unsafe { libc::kill(child_id as i32, signal) }, 0);
                if !answer_interrupted_request {
                    continue;
                }
                tokio::time::sleep(Duration::from_millis(75)).await;
            }
            let result = match method {
                "Target.createTarget" => json!({"targetId": "owned-test-tab"}),
                "Target.attachToTarget" => json!({"sessionId": "test-session"}),
                "Page.addScriptToEvaluateOnNewDocument" => json!({"identifier": "injected-script"}),
                "Target.getTargets" => json!({"targetInfos": [
                    {"targetId": "owned-test-tab", "type": "page", "url": created_url},
                    {"targetId": "users-existing-tab", "type": "page", "url": "about:blank"},
                ]}),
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
        received
    });
    let output = tokio::time::timeout(Duration::from_secs(8), child.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(130),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    tokio::time::timeout(Duration::from_secs(2), server)
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn interrupting_an_in_flight_navigation_removes_the_script_and_closes_only_its_tab() {
    let received = interrupt_at("Page.navigate", false, false).await;
    let removed = received
        .iter()
        .find(|command| command["method"] == "Page.removeScriptToEvaluateOnNewDocument")
        .unwrap();
    assert_eq!(removed["params"]["identifier"], "injected-script");
    assert_eq!(removed["sessionId"], "test-session");
    let closed = received
        .iter()
        .find(|command| command["method"] == "Target.closeTarget")
        .unwrap();
    assert_eq!(closed["params"]["targetId"], "owned-test-tab");
}

#[tokio::test]
async fn interruption_during_tab_creation_waits_for_its_identity_before_cleanup() {
    let received = interrupt_at("Target.createTarget", false, true).await;
    assert!(
        received
            .iter()
            .any(|command| command["method"] == "Target.closeTarget"
                && command["params"]["targetId"] == "owned-test-tab")
    );
    assert!(
        !received
            .iter()
            .any(|command| command["method"] == "Target.attachToTarget")
    );
}

#[tokio::test]
async fn a_lost_creation_reply_closes_only_the_tab_marked_for_this_test() {
    let received = interrupt_at("Target.createTarget", false, false).await;
    let closed = received
        .iter()
        .filter(|command| command["method"] == "Target.closeTarget")
        .collect::<Vec<_>>();
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0]["params"]["targetId"], "owned-test-tab");
}

#[tokio::test]
async fn interruption_during_script_registration_removes_the_registered_script() {
    let received = interrupt_at("Page.addScriptToEvaluateOnNewDocument", false, true).await;
    assert!(received.iter().any(|command| command["method"]
        == "Page.removeScriptToEvaluateOnNewDocument"
        && command["params"]["identifier"] == "injected-script"));
    assert!(
        received
            .iter()
            .any(|command| command["method"] == "Target.closeTarget")
    );
    assert!(
        !received
            .iter()
            .any(|command| command["method"] == "Page.navigate")
    );
}

#[tokio::test]
async fn interrupted_keep_preserves_the_requested_tab_and_script() {
    let received = interrupt_at("Page.navigate", true, false).await;
    assert!(!received.iter().any(|command| command["method"]
        == "Page.removeScriptToEvaluateOnNewDocument"
        || command["method"] == "Target.closeTarget"));
}

#[tokio::test]
async fn termination_during_navigation_removes_the_script_and_closes_its_tab() {
    let received = signal_at("Page.navigate", false, false, libc::SIGTERM).await;
    assert!(received.iter().any(|command| command["method"]
        == "Page.removeScriptToEvaluateOnNewDocument"
        && command["params"]["identifier"] == "injected-script"));
    assert!(
        received
            .iter()
            .any(|command| command["method"] == "Target.closeTarget"
                && command["params"]["targetId"] == "owned-test-tab")
    );
}

#[tokio::test]
async fn termination_during_script_registration_waits_for_cleanup_identity() {
    let received = signal_at(
        "Page.addScriptToEvaluateOnNewDocument",
        false,
        true,
        libc::SIGTERM,
    )
    .await;
    assert!(received.iter().any(|command| command["method"]
        == "Page.removeScriptToEvaluateOnNewDocument"
        && command["params"]["identifier"] == "injected-script"));
    assert!(
        received
            .iter()
            .any(|command| command["method"] == "Target.closeTarget")
    );
    assert!(
        !received
            .iter()
            .any(|command| command["method"] == "Page.navigate")
    );
}

#[tokio::test]
async fn termination_with_keep_preserves_the_requested_tab_and_script() {
    let received = signal_at("Page.navigate", true, false, libc::SIGTERM).await;
    assert!(!received.iter().any(|command| command["method"]
        == "Page.removeScriptToEvaluateOnNewDocument"
        || command["method"] == "Target.closeTarget"));
}
