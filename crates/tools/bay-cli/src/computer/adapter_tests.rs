//! The adapter against a stand-in driver whose replies were recorded from the real one.
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use super::*;

/// Answers each call from `replies` in order, and returns the calls it got.
fn driver(
    replies: Vec<Value>,
) -> (
    impl Future<Output = Connection>,
    tokio::task::JoinHandle<Vec<Value>>,
) {
    let (ours, theirs) = tokio::io::duplex(1 << 16);
    let calls = tokio::spawn(async move {
        let (reader, mut writer) = tokio::io::split(theirs);
        let mut lines = BufReader::new(reader).lines();
        let mut replies = replies.into_iter();
        let mut calls = Vec::new();
        while let Ok(Some(line)) = lines.next_line().await {
            let message: Value = serde_json::from_str(&line).unwrap();
            let result = match message["method"].as_str() {
                Some("initialize") => json!({}),
                Some("tools/call") => {
                    calls.push(message["params"].clone());
                    replies.next().expect("a call the test has no reply for")
                }
                _ => continue,
            };
            // A stray notification and a late reply must not be taken for the answer.
            let lines = format!(
                "{}\n{}\n{}\n",
                json!({ "jsonrpc": "2.0", "method": "notifications/message" }),
                json!({ "jsonrpc": "2.0", "id": 999, "result": {} }),
                json!({ "jsonrpc": "2.0", "id": message["id"], "result": result }),
            );
            writer.write_all(lines.as_bytes()).await.unwrap();
        }
        calls
    });
    let (reader, writer) = tokio::io::split(ours);
    let open = async { Connection::open(reader, writer).await.unwrap() };
    (open, calls)
}

/// Runs one tool on `desktop` and returns its result and the driver calls it made.
async fn on(
    desktop: &str,
    tool: &str,
    params: Value,
    replies: Vec<Value>,
) -> (Result<Value, String>, Vec<Value>) {
    let (open, calls) = driver(replies);
    let mut connection = open.await;
    let result = execute(&mut connection, tool, &params, desktop).await;
    drop(connection);
    (result, calls.await.unwrap())
}

async fn run(
    tool: &str,
    params: Value,
    replies: Vec<Value>,
) -> (Result<Value, String>, Vec<Value>) {
    on("x11", tool, params, replies).await
}

fn ok(data: Value) -> Value {
    json!({ "content": [{ "type": "text", "text": "" }], "structuredContent": data })
}

fn refused(code: &str, text: &str) -> Value {
    json!({
        "isError": true,
        "content": [{ "type": "text", "text": text }],
        "structuredContent": { "code": code },
    })
}

fn sent() -> Value {
    ok(json!({ "effect": "unverifiable", "route": "global_input" }))
}

fn window_row(app: &str, title: &str, id: u64, z_index: Value) -> Value {
    json!({
        "app_name": app, "title": title, "pid": id * 10, "window_id": id, "z_index": z_index,
        "is_on_screen": true, "x": 390, "y": 207, "width": 500, "height": 400,
    })
}

fn two_windows() -> Value {
    ok(json!({ "windows": [
        window_row("Files", "Home", 1, json!(0)),
        window_row("Editor", "notes.txt - Files", 2, json!(1)),
    ] }))
}

fn tree(label: &str) -> Value {
    ok(json!({
        "elements_complete": true,
        "tree_markdown": "- frame = \"Editor\"\n    - [0] push button \"Save\" [actions=[click]]\n    - [1] text \"Password\"\n      - [2] list item \"\" [actions=[]]\n        - label = \"Row \"0\"\"\n        - label = \"second\"\n",
        "elements": [
            { "element_index": 0, "element_token": "s1:0", "role": "push button", "label": label, "depth": 2, "frame": { "x": 390, "y": 207, "w": 500, "h": 34 } },
            { "element_index": 1, "element_token": "s1:1", "role": "text", "label": "Password", "depth": 2, "value": "hunter2", "is_password": true },
            { "element_index": 2, "element_token": "s1:2", "role": "list item", "depth": 5 },
        ],
    }))
}

#[tokio::test]
async fn windows_come_front_first_and_an_exact_name_wins() {
    let (result, _) = run("list_windows", json!({}), vec![two_windows()]).await;
    let windows = &result.unwrap()["windows"];
    assert_eq!(windows[0]["app"], "Editor");
    assert_eq!(windows[0]["position"], json!([390, 207]));
    assert_eq!(windows[0]["size"], json!([500, 400]));

    // "Files" is also in the editor's title.
    let params = json!({ "app": "files" });
    let (result, _) = run("list_windows", params, vec![two_windows()]).await;
    let result = result.unwrap();
    assert_eq!(result["windows"].as_array().unwrap().len(), 1);
    assert_eq!(result["windows"][0]["window"], 1);
}

#[tokio::test]
async fn an_app_with_two_windows_is_listed_once() {
    let mut second = window_row("Files", "Music", 3, json!(2));
    second["pid"] = json!(10);
    let windows = json!({ "windows": [window_row("Files", "Home", 1, json!(0)), second] });
    let (result, _) = run("list_apps", json!({}), vec![ok(windows)]).await;
    assert_eq!(
        result.unwrap()["apps"],
        json!([{ "name": "Files", "pid": 10 }])
    );
}

#[tokio::test]
async fn a_desktop_without_window_order_asks_which_window() {
    let windows = || {
        ok(json!({ "windows": [
            window_row("Files", "Home", 1, Value::Null),
            window_row("Editor", "notes.txt", 2, Value::Null),
        ] }))
    };
    let (result, _) = on("sway", "accessibility_tree", json!({}), vec![windows()]).await;
    assert!(result.unwrap_err().contains("`app` or `window`"));
    let params = json!({ "window": 2 });
    let (result, calls) = on(
        "sway",
        "accessibility_tree",
        params,
        vec![windows(), tree("Save")],
    )
    .await;
    assert_eq!(result.unwrap()["app"], "Editor");
    assert_eq!(calls[1]["arguments"]["pid"], 20);
}

#[tokio::test]
async fn the_tree_hides_passwords_and_names_rows_by_their_text() {
    let (result, _) = run(
        "accessibility_tree",
        json!({}),
        vec![two_windows(), tree("Save")],
    )
    .await;
    let result = result.unwrap();
    assert!(!result.to_string().contains("hunter2"));
    assert_eq!(result["elements"][2]["title"], "Row \"0\"");
    assert_eq!(result["partial"], false);

    let params = json!({ "maxDepth": 2 });
    let (result, _) = run(
        "accessibility_tree",
        params,
        vec![two_windows(), tree("Save")],
    )
    .await;
    assert_eq!(result.unwrap()["elements"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn an_element_is_found_again_and_a_changed_one_is_refused() {
    let (result, _) = run(
        "accessibility_tree",
        json!({}),
        vec![two_windows(), tree("Save")],
    )
    .await;
    let save = json!({ "element": result.unwrap()["elements"][0]["element"] });

    let confirmed = ok(json!({ "effect": "confirmed" }));
    let (result, calls) = run("click", save.clone(), vec![tree("Save"), confirmed]).await;
    assert_eq!(result.unwrap()["effect"], "confirmed");
    let click = &calls[1]["arguments"];
    assert_eq!(click["element_token"], "s1:0");
    assert_eq!(click["window_id"], 2);

    let (result, calls) = run("click", save, vec![tree("Delete")]).await;
    assert!(result.unwrap_err().contains("Read accessibility_tree"));
    assert_eq!(calls.len(), 1);
    let (result, calls) = run("click", json!({ "element": "nonsense" }), vec![]).await;
    assert!(result.unwrap_err().contains("Expected an element"));
    assert!(calls.is_empty());
}

#[tokio::test]
async fn a_click_looks_at_the_screen_first_when_the_driver_asks() {
    let missing = refused("screenshot_context_missing", "Take a screenshot first.");
    let point = json!({ "x": 640, "y": 266, "button": "right", "count": 2 });
    let (result, calls) = run("click", point, vec![missing, ok(json!({})), sent()]).await;
    assert_eq!(result.unwrap()["effect"], "unconfirmed");
    let names: Vec<_> = calls.iter().map(|call| &call["name"]).collect();
    assert_eq!(names, ["click", "get_desktop_state", "click"]);
    assert_eq!(
        calls[2]["arguments"],
        json!({
            "target": { "kind": "desktop", "display_id": "primary" },
            "x": 640.0, "y": 266.0, "button": "right", "count": 2,
        })
    );
}

#[tokio::test]
async fn bad_input_never_reaches_the_driver() {
    for (tool, params) in [
        ("click", json!({ "x": 1 })),
        ("click", json!({ "x": 1, "y": 1, "count": 4 })),
        ("click", json!({ "x": 1, "y": 1, "button": "middle" })),
        ("scroll", json!({ "x": 1, "y": 1, "dy": 0 })),
        ("scroll", json!({ "x": 1, "y": 1, "dy": "far" })),
        ("type_text", json!({})),
        ("press_key", json!({ "key": "cmd+k" })),
        ("press_key", json!({ "key": "hyper+k" })),
        ("press_key", json!({ "key": "f13" })),
        ("screenshot", json!({ "display": 2 })),
        ("open_app", json!({})),
        ("clipboard_read", json!({})),
    ] {
        let (result, calls) = run(tool, params, vec![]).await;
        assert!(result.is_err(), "{tool}");
        assert!(calls.is_empty(), "{tool}");
    }
}

#[tokio::test]
async fn an_app_that_ignores_input_is_an_error() {
    let ignored = ok(json!({ "effect": "suspected_noop" }));
    let (result, _) = run("type_text", json!({ "text": "hi" }), vec![ignored]).await;
    assert!(result.unwrap_err().contains("type text"));
}

#[tokio::test]
async fn shifted_and_accented_characters_are_typed() {
    for (key, tool, field) in [
        ("a", "press_key", "key"),
        ("P", "type_text", "text"),
        ("é", "type_text", "text"),
        ("+", "type_text", "text"),
    ] {
        let (result, calls) = run("press_key", json!({ "key": key }), vec![sent()]).await;
        assert_eq!(result.unwrap()["pressed"], key);
        assert_eq!(calls[0]["name"], tool);
        assert_eq!(calls[0]["arguments"][field], key);
    }
}

#[test]
fn shortcuts_split_into_modifiers_and_a_key() {
    let parsed = |keys| shortcut(keys).unwrap();
    assert_eq!(parsed("Return"), ("return".into(), vec![]));
    assert_eq!(parsed("ctrl+Shift+T"), ("t".into(), vec!["ctrl", "shift"]));
    assert_eq!(parsed("ctrl++"), ("+".into(), vec!["ctrl"]));
    assert_eq!(parsed("alt+F4"), ("f4".into(), vec!["alt"]));
    assert_eq!(parsed("ctrl+ArrowLeft"), ("left".into(), vec!["ctrl"]));
}

#[tokio::test]
async fn scrolling_keeps_the_mac_direction() {
    let point = json!({ "x": 5, "y": 5, "dx": 90 });
    let (result, calls) = run("scroll", point, vec![sent(), sent()]).await;
    assert_eq!(result.unwrap()["dy"], -300.0);
    let step = |call: &Value| {
        let arguments = &call["arguments"];
        (arguments["direction"].clone(), arguments["amount"].clone())
    };
    assert_eq!(step(&calls[0]), (json!("down"), json!(3)));
    assert_eq!(step(&calls[1]), (json!("left"), json!(1)));
    assert_eq!(wheel(-1e9, "down", "up"), ("down", 50));
}

#[tokio::test]
async fn focus_reports_a_window_that_stayed_behind() {
    let files = json!({ "app": "Files" });
    let front = ok(json!({ "front_window_id": 2 }));
    let (result, _) = run("focus_app", files.clone(), vec![two_windows(), front]).await;
    assert!(result.unwrap_err().contains("front"));
    let front = ok(json!({ "platform": "linux", "window_id": 1 }));
    let (result, _) = run("focus_app", files, vec![two_windows(), front]).await;
    assert_eq!(result.unwrap()["window"], 1);
}

#[tokio::test]
async fn wayland_refusals_say_what_to_do() {
    let waiting = || {
        refused(
            "tool_invocation_failed",
            "foreground_timeout: desktop press_key did not complete within 12.04s",
        )
    };
    let key = || json!({ "key": "a" });
    let (result, _) = on("gnome", "press_key", key(), vec![waiting()]).await;
    assert!(result.unwrap_err().contains("Approve it"));
    let (result, _) = on("sway", "press_key", key(), vec![waiting()]).await;
    assert!(result.unwrap_err().contains("`element`"));
    let (result, _) = on("x11", "press_key", key(), vec![waiting()]).await;
    assert!(result.unwrap_err().contains("did not complete"));
}

#[tokio::test]
async fn a_driver_that_ends_early_is_an_error() {
    let (ours, theirs) = tokio::io::duplex(1024);
    let (reader, writer) = tokio::io::split(ours);
    drop(theirs);
    let error = Connection::open(reader, writer).await.err().unwrap();
    assert!(error.contains("stopped"));
}
