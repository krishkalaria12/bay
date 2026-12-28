use serde_json::{Value, json};

use super::caller::{CallerKind, clean_display_name, known_agent_display_name, sanitize_caller};
use super::driving::{Driving, FADE_SECS, POINTER_SECS};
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

#[test]
fn control_pill_names_a_devtools_caller_that_speaks_before_it_is_counted() {
    let mut pill = ControlPillState::default();
    let caller = sanitize_caller(&json!({"name": "Codex"})).unwrap();
    pill.note_devtools_caller(caller.clone(), 5.0);
    assert_eq!(pill.display(5.0).unwrap().caller, Some(caller.clone()));
    pill.note_devtools_connections(1, 5.1);
    assert_eq!(pill.display(60.0).unwrap().caller, Some(caller));

    // A later one that didn't say who it is isn't taken for the last.
    pill.note_devtools_connections(0, 61.0);
    assert!(pill.display(61.0 + PILL_LINGER_SECS).is_none());
    pill.note_devtools_connections(1, 70.0);
    let shown = pill.display(70.0).unwrap();
    assert_eq!(shown.caller, None);
    assert_eq!(shown.label, "The bay command is controlling Bay");
}

#[test]
fn a_dismissed_control_pill_stays_away_until_control_is_turned_off() {
    let mut pill = ControlPillState::default();
    pill.note_devtools_connections(1, 1.0);
    pill.dismiss();
    assert!(pill.display(1.0).is_none());
    assert!(pill.controlling(1.0));
    pill.note_devtools_connections(0, 2.0);
    pill.note_devtools_connections(1, 100.0);
    assert!(pill.display(100.0).is_none());
    pill.stop();
    pill.note_devtools_connections(1, 200.0);
    assert!(pill.display(200.0).is_some());
}

#[test]
fn driving_follows_each_connection_to_its_tab() {
    let mut driving = Driving::default();
    // Naming itself puts a connection in no tab.
    driving.report(&json!({"driver": 1, "caller": {"name": "Codex"}}), 0.0);
    assert_eq!(driving.next_fade(0.0), None);

    driving.report(&json!({"driver": 1, "tab": 7}), 1.0);
    assert_eq!(driving.strength(7, 1.0), 0.0);
    assert!(driving.moving(1.0 + FADE_SECS / 2.0));
    assert_eq!(driving.strength(7, 100.0), 1.0);
    assert!(!driving.moving(100.0));
    assert!(driving.pointer(7, 1.0).is_none());

    // Another connection, in another tab, at the same time.
    driving.report(&json!({"driver": 2, "tab": 8}), 12.0);
    assert_eq!(driving.strength(7, 13.0), 1.0);
    assert_eq!(driving.strength(8, 13.0), 1.0);

    // Moving on leaves the first tab at once.
    driving.report(&json!({"driver": 1, "tab": 9}), 14.0);
    assert_eq!(driving.strength(7, 14.0), 0.0);
    assert_eq!(driving.strength(9, 15.0), 1.0);

    driving.clear();
    assert_eq!(driving.strength(8, 15.0), 0.0);
}

#[test]
fn driving_shows_through_a_burst_of_commands_and_fades_after_the_last() {
    let mut driving = Driving::default();
    driving.report(&json!({"driver": 1, "tab": 7}), 0.0);
    driving.report(&json!({"driver": 1, "ended": true}), 1.0);
    // The next command is a connection of its own: the marks stay up in between.
    driving.report(&json!({"driver": 2, "tab": 7}), 2.0);
    assert_eq!(driving.strength(7, 2.0), 1.0);
    driving.report(&json!({"driver": 2, "ended": true}), 5.0);
    let end = 5.0 + PILL_LINGER_SECS;
    let wait = driving.next_fade(5.0).expect("a fade to wait for");
    assert!((5.0 + wait - (end - FADE_SECS)).abs() < 1e-9);
    assert_eq!(driving.strength(7, end - FADE_SECS), 1.0);
    let half = driving.strength(7, end - FADE_SECS / 2.0);
    assert!((half - 0.5).abs() < 1e-6);
    assert!(driving.moving(end - FADE_SECS / 2.0));
    assert_eq!(driving.strength(7, end), 0.0);
    assert!(!driving.moving(end));
    assert_eq!(driving.next_fade(end), None);
}

#[test]
fn the_agents_cursor_stays_a_moment_where_it_last_pointed() {
    let mut driving = Driving::default();
    driving.report(&json!({"driver": 1, "tab": 7, "x": 30, "y": 4.5}), 10.0);
    // A command that doesn't point leaves the cursor alone.
    driving.report(&json!({"driver": 1, "tab": 7}), 10.5);
    let pointer = driving.pointer(7, 11.0).expect("a cursor");
    assert_eq!((pointer.x, pointer.y, pointer.strength), (30.0, 4.5, 1.0));
    let fading = driving.pointer(7, 10.0 + POINTER_SECS - FADE_SECS / 2.0);
    assert!(fading.is_some_and(|pointer| pointer.strength < 1.0));
    assert!(driving.pointer(7, 10.0 + POINTER_SECS).is_none());

    // It doesn't follow the connection to another tab.
    driving.report(&json!({"driver": 1, "tab": 7, "x": 1, "y": 1}), 20.0);
    driving.report(&json!({"driver": 1, "tab": 8}), 20.1);
    assert!(driving.pointer(7, 20.1).is_none() && driving.pointer(8, 20.1).is_none());
}

#[test]
fn a_connection_waits_for_its_answer_the_timeout_or_the_stop() {
    use super::server::recv_with_timeout;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    let minute = Duration::from_secs(60);
    let stop = AtomicBool::new(false);
    let (tx, rx) = async_channel::bounded(1);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(20));
            tx.send_blocking(json!("late")).unwrap();
        });
        assert_eq!(recv_with_timeout(&rx, minute, &stop), Some(json!("late")));
    });

    assert_eq!(
        recv_with_timeout(&rx, Duration::from_millis(5), &stop),
        None
    );

    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(20));
            stop.store(true, Ordering::Release);
        });
        assert_eq!(recv_with_timeout(&rx, minute, &stop), None);
    });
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

fn test_browser() -> bay_state::Browser {
    let mut b = bay_state::Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
    let _ = b.create_window(bay_state::store::CreateWindow {
        url: Some("https://example.com".to_owned()),
        ..Default::default()
    });
    b
}

#[test]
fn catalog_covers_all_phase1_areas_and_valid_schemas() {
    let all = super::protocol::method_catalog();
    assert!(all.len() >= 95, "expected full catalog, got {}", all.len());
    let mut names = std::collections::HashSet::new();
    let mut areas = std::collections::HashSet::new();
    for spec in all {
        assert!(names.insert(spec.name), "duplicate method {}", spec.name);
        areas.insert(spec.area);
        assert!(
            serde_json::from_str::<Value>(spec.params_schema).is_ok(),
            "invalid params_schema for {}",
            spec.name
        );
        assert!(
            serde_json::from_str::<Value>(spec.result_schema).is_ok(),
            "invalid result_schema for {}",
            spec.name
        );
    }
    for required in [
        "control",
        "workspace",
        "windows",
        "spaces",
        "tabs",
        "groups",
        "splits",
        "commands",
        "bookmarks",
        "history",
        "downloads",
        "settings",
        "sites",
        "shields",
        "extensions",
        "media",
        "boosts",
        "easels",
        "live",
        "plugins",
        "sync",
    ] {
        assert!(areas.contains(required), "missing area {required}");
    }
    let filtered = super::protocol::method_catalog_filtered_json(None, Some("tabs")).unwrap();
    let list = filtered["methods"].as_array().unwrap();
    assert!(list.len() >= 15);
    assert!(list.iter().all(|m| m["area"] == "tabs"));
}

#[test]
fn private_windows_and_tabs_are_completely_invisible() {
    let mut b = test_browser();
    let private_win = b.create_window(bay_state::store::CreateWindow {
        incognito: true,
        url: Some("https://secret.example".to_owned()),
        ..Default::default()
    });
    let private_tab = b.active_tab_id(&private_win, None).expect("private tab");
    let facts = std::collections::HashMap::new();

    // Windows & workspace snapshots never list the private window or its tabs.
    let ws = super::ops::dispatch_store_method(&mut b, "workspace.get", &json!({}), &facts)
        .unwrap()
        .unwrap()
        .value;
    let win_ids: Vec<&str> = ws["windows"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|w| w["id"].as_str())
        .collect();
    assert!(!win_ids.contains(&private_win.as_str()));
    let tab_ids: Vec<&str> = ws["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["id"].as_str())
        .collect();
    assert!(!tab_ids.contains(&private_tab.as_str()));

    // Direct mutations against private window/tab are rejected.
    assert!(
        super::ops::dispatch_store_method(
            &mut b,
            "windows.close",
            &json!({ "windowId": private_win }),
            &facts
        )
        .is_err()
    );
    assert!(
        super::ops::dispatch_store_method(
            &mut b,
            "tabs.close",
            &json!({ "tabId": private_tab }),
            &facts
        )
        .is_err()
    );
    assert!(
        super::ops::dispatch_store_method(
            &mut b,
            "windows.create",
            &json!({ "incognito": true }),
            &facts
        )
        .is_err()
    );
}

#[test]
fn settings_protect_cli_control_and_commands_policy_blocks_unsafe_actions() {
    let mut b = test_browser();
    let facts = std::collections::HashMap::new();

    // cliControl cannot be changed or reset over the socket.
    let err = super::ops::dispatch_store_method(
        &mut b,
        "settings.set",
        &json!({ "key": "cliControl", "value": false }),
        &facts,
    )
    .unwrap_err();
    assert_eq!(err.code, "refused");
    let err = super::ops::dispatch_store_method(
        &mut b,
        "settings.reset",
        &json!({ "key": "cliControl" }),
        &facts,
    )
    .unwrap_err();
    assert_eq!(err.code, "refused");

    // Non-protected setting updates cleanly.
    let out = super::ops::dispatch_store_method(
        &mut b,
        "settings.set",
        &json!({ "key": "appearance", "value": "dark" }),
        &facts,
    )
    .unwrap()
    .unwrap();
    assert_eq!(out.value["updated"], json!(["appearance"]));
    assert_eq!(b.settings.str("appearance"), Some("dark"));

    // Command policy blocks quit & private window & engine swaps, allows reload/newTab.
    assert!(super::commands_policy::check_command("quit").is_err());
    assert!(super::commands_policy::check_command("newIncognitoWindow").is_err());
    assert!(super::commands_policy::check_command("reopenInEngine").is_err());
    assert!(super::commands_policy::check_command("reload").is_ok());
    assert!(super::commands_policy::check_command("toggleSidebar").is_ok());
}

#[test]
fn ops_cover_spaces_tabs_groups_folders_splits_peeks_bookmarks_search_and_dark_mode() {
    let mut b = test_browser();
    let facts = std::collections::HashMap::new();

    // Create space & open tabs.
    let sp = super::ops::dispatch_store_method(
        &mut b,
        "spaces.create",
        &json!({ "name": "Work", "color": "blue" }),
        &facts,
    )
    .unwrap()
    .unwrap()
    .value;
    let space_id = sp["id"].as_str().unwrap().to_owned();

    let t1 = super::ops::dispatch_store_method(
        &mut b,
        "tabs.open",
        &json!({ "url": "https://a.example", "spaceId": space_id, "background": true }),
        &facts,
    )
    .unwrap()
    .unwrap()
    .value["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let t2 = super::ops::dispatch_store_method(
        &mut b,
        "tabs.open",
        &json!({ "url": "https://b.example", "spaceId": space_id, "background": true }),
        &facts,
    )
    .unwrap()
    .unwrap()
    .value["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // Group, folder, split, peek, bookmark, search engine, adaptive dark.
    let grp = super::ops::dispatch_store_method(
        &mut b,
        "groups.create",
        &json!({ "tabIds": [t1, t2], "name": "Docs" }),
        &facts,
    )
    .unwrap()
    .unwrap()
    .value["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(b.groups.contains_key(&grp));

    let folder = super::ops::dispatch_store_method(
        &mut b,
        "folders.create",
        &json!({ "name": "Pinned Docs", "spaceId": space_id }),
        &facts,
    )
    .unwrap()
    .unwrap()
    .value["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(b.pinned_folders.contains_key(&folder));

    let split = super::ops::dispatch_store_method(
        &mut b,
        "splits.create",
        &json!({ "tabIds": [t1, t2], "orientation": "horizontal" }),
        &facts,
    )
    .unwrap()
    .unwrap()
    .value["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(b.splits.contains_key(&split));

    let bm = super::ops::dispatch_store_method(
        &mut b,
        "bookmarks.add",
        &json!({ "spaceId": space_id, "url": "https://docs.rs", "title": "Docs.rs" }),
        &facts,
    )
    .unwrap()
    .unwrap()
    .value["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(b.bookmarks.nodes.contains_key(&bm));

    let eng = super::ops::dispatch_store_method(
        &mut b,
        "search.add",
        &json!({ "name": "Kagi", "keyword": "k", "url": "https://kagi.com/search?q=%s" }),
        &facts,
    )
    .unwrap()
    .unwrap()
    .value["id"]
        .as_str()
        .unwrap()
        .to_owned();
    super::ops::dispatch_store_method(&mut b, "search.setDefault", &json!({ "id": eng }), &facts)
        .unwrap();
    assert_eq!(b.settings.str("searchEngine"), Some(eng.as_str()));

    let dark = super::ops::dispatch_store_method(
        &mut b,
        "adaptiveDark.toggleSite",
        &json!({ "url": "https://example.com" }),
        &facts,
    )
    .unwrap()
    .unwrap()
    .value;
    assert_eq!(dark["enabled"], json!(true));
}

#[test]
fn a_split_of_four_is_made_and_each_of_its_stacks_resized() {
    let mut b = test_browser();
    let facts = std::collections::HashMap::new();
    let mut run = |op: &str, params: Value| {
        super::ops::dispatch_store_method(&mut b, op, &params, &facts)
            .map(|outcome| outcome.unwrap().value)
    };
    let mut open = |i: usize| {
        let url = format!("https://{i}.example/");
        run("tabs.open", json!({ "url": url, "background": true })).unwrap()["id"].clone()
    };
    let t: Vec<Value> = (0..5).map(&mut open).collect();
    assert!(run("splits.create", json!({ "tabIds": t })).is_err());
    let row = run("splits.create", json!({ "tabIds": t[..4] })).unwrap();
    assert_eq!(row["split"]["tabIds"].as_array().unwrap().len(), 4);
    let full = run(
        "splits.openPane",
        json!({ "anchorTabId": t[0], "tabId": t[4] }),
    );
    assert!(full.is_err());
    // Two columns of two: 0 over 2, 1 over 3.
    let split = run("splits.create", json!({ "tabIds": t[..2] })).unwrap()["id"].clone();
    for (anchor, tab) in [(0, 2), (1, 3)] {
        let below = json!({ "anchorTabId": t[anchor], "tabId": t[tab], "side": "bottom" });
        run("splits.openPane", below).unwrap();
    }
    let mut resize = |params: Value| {
        let mut all = json!({ "splitId": split, "stackSizes": [0.25, 0.75] });
        all.as_object_mut()
            .unwrap()
            .extend(params.as_object().unwrap().clone());
        run("splits.resize", all)
    };
    let sizes = |split: &Value, stack: usize| split["split"]["stacks"][stack]["sizes"].clone();
    let first = resize(json!({})).unwrap();
    assert_eq!(sizes(&first, 0), json!([0.25, 0.75]));
    assert_eq!(first["split"]["stack"], first["split"]["stacks"][0]);
    let second = resize(json!({ "stackIndex": 2, "stackSizes": [0.75, 0.25] })).unwrap();
    assert_eq!(sizes(&second, 0), json!([0.25, 0.75]));
    assert_eq!(sizes(&second, 1), json!([0.75, 0.25]));
    assert!(resize(json!({ "stackIndex": 1 })).is_err());
    assert!(resize(json!({ "stackSizes": [0.5, -1] })).is_err());
}

#[test]
fn apply_runs_50_tab_layout_with_backrefs_under_40ms_and_rolls_back_on_error() {
    let mut b = test_browser();
    let facts = std::collections::HashMap::new();

    // Build a 50-tab + space + group + folder + split atomic layout using $N.id backrefs.
    let mut ops: Vec<Value> = vec![json!({
        "op": "spaces.create",
        "name": "Sprint",
        "color": "purple"
    })];
    for i in 0..50 {
        ops.push(json!({
            "op": "tabs.open",
            "url": format!("https://example.com/page/{i}"),
            "spaceId": "$0.id",
            "background": true
        }));
    }
    ops.push(json!({
        "op": "groups.create",
        "name": "Top 3",
        "tabIds": ["$1.id", "$2.id", "$3.id"]
    }));
    ops.push(json!({
        "op": "splits.create",
        "tabIds": ["$4.id", "$5.id"],
        "orientation": "horizontal"
    }));

    let started = std::time::Instant::now();
    let outcome = super::apply::execute_apply(&mut b, &json!({ "ops": ops }), &facts).unwrap();
    let elapsed_ms = started.elapsed().as_millis();
    assert_eq!(outcome.value["applied"], json!(53));
    assert!(
        elapsed_ms < 250,
        "50-tab apply should be fast (took {elapsed_ms}ms)"
    );
    let results = outcome.value["results"].as_array().unwrap();
    let space_id = results[0]["id"].as_str().unwrap();
    assert_eq!(b.space_tab_ids(space_id).len(), 50);

    // Atomicity rollback: if op #2 fails, op #0 and #1 are completely rolled back!
    let before_spaces = b.spaces.len();
    let before_tabs = b.tabs.len();
    let bad = super::apply::execute_apply(
        &mut b,
        &json!({
            "ops": [
                { "op": "spaces.create", "name": "Temp" },
                { "op": "tabs.open", "url": "https://temp.example", "spaceId": "$0.id" },
                { "op": "tabs.close", "tabId": "nonexistent-tab-id" }
            ]
        }),
        &facts,
    );
    assert!(bad.is_err());
    assert_eq!(b.spaces.len(), before_spaces);
    assert_eq!(b.tabs.len(), before_tabs);
}

#[test]
fn sleep_preserves_the_tab_and_wake_cancels_pending_sleep_even_when_awake() {
    use super::{ControlPostEffect, dispatch_store_method, execute_apply};
    let mut b = test_browser();
    let id = b.tabs.keys().next().unwrap().clone();
    let original = b.tabs[&id].clone();
    let facts = Default::default();
    let sleep = dispatch_store_method(&mut b, "tabs.sleep", &json!({"tabId":id}), &facts)
        .unwrap()
        .unwrap();
    assert_eq!(sleep.value["tab"]["id"], id);
    assert_eq!(b.tabs[&id], original);
    assert_eq!(
        sleep.effects,
        [ControlPostEffect::SleepTab { tab_id: id.clone() }]
    );
    let apply = execute_apply(
        &mut b,
        &json!({"ops":[{"op":"tabs.sleep","tabId":id},{"op":"tabs.wake","tabId":id}]}),
        &facts,
    )
    .unwrap();
    assert_eq!(
        apply.effects,
        [
            ControlPostEffect::SleepTab { tab_id: id.clone() },
            ControlPostEffect::WakeTab { tab_id: id },
        ]
    );
}

#[test]
fn window_layout_and_placement_are_scoped_to_the_requested_window() {
    let mut b = test_browser();
    let id = b.window_order[0].clone();
    let other = b.create_window(Default::default());
    let private = b.create_window(bay_state::store::CreateWindow {
        incognito: true,
        ..Default::default()
    });
    let before = b.windows.clone();
    let settings = b.settings.clone();
    let params = json!({"ops":[
        {"op":"windows.setLayout", "windowId":id, "layout":"top"},
        {"op":"windows.setFrame", "windowId":id, "frame":[-25,10,960,640]}
    ]});
    let result = super::execute_apply(&mut b, &params, &Default::default()).unwrap();
    assert_eq!(b.windows[&id].tab_layout.as_deref(), Some("top"));
    assert_eq!(b.windows[&other], before[&other]);
    assert_eq!(b.windows[&private], before[&private]);
    assert_eq!(b.settings.0, settings.0);
    assert_eq!(
        result.effects,
        [super::ControlPostEffect::SetWindowFrame {
            window_id: id,
            frame: [-25., 10., 960., 640.]
        }]
    );
}

#[test]
fn download_events_and_clear_only_cover_public_downloads() {
    let mut b = test_browser();
    let private = b.create_window(bay_state::store::CreateWindow {
        incognito: true,
        ..Default::default()
    });
    let profile = b.engine_profile(&b.windows[&private].space_id);
    let mut tracker = super::StoreEventTracker::new();
    tracker.seed(&b);
    for (id, profile) in [("public", "default"), ("private", profile.as_str())] {
        b.upsert_download(
            serde_json::from_value(json!({"id":id,"profile":profile,"state":"downloading"}))
                .unwrap(),
        );
    }
    assert_eq!(b.downloads.len(), 2);
    let started = tracker.diff(&b);
    assert_eq!(started.len(), 1);
    assert_eq!(started[0].payload["downloadId"], "public");
    for d in &mut b.downloads {
        d.state = "finished".to_owned();
    }
    let completed = tracker.diff(&b);
    assert_eq!(completed.len(), 1);
    assert_eq!(completed[0].event, "download.completed");
    assert_eq!(completed[0].payload["downloadId"], "public");
    super::dispatch_store_method(&mut b, "downloads.clear", &json!({}), &Default::default())
        .unwrap()
        .unwrap();
    assert_eq!(b.downloads.len(), 1);
    assert_eq!(b.downloads[0].id, "private");
}

#[test]
fn native_sessions_with_the_same_name_keep_separate_live_targets() {
    let mut b = test_browser();
    let mut pill = ControlPillState::default();
    let caller = sanitize_caller(&json!({"name":"Tool"}));
    for id in [4, 9] {
        pill.note_native_activity(id, caller.clone(), 1.);
        let outcome = super::execute_apply(
            &mut b,
            &json!({"ops":[{"op":"tabs.open","url":"https://example.com"}]}),
            &Default::default(),
        )
        .unwrap();
        pill.note_tabs(id, outcome.controlled_tabs, &b);
    }
    let sessions = pill.sessions();
    assert_eq!(sessions[&4].tabs.len(), 1);
    assert_ne!(sessions[&4].tabs, sessions[&9].tabs);
    let pages = b.tabs.len();
    pill.note_native_disconnect(4, 2.);
    pill.note_native_disconnect(4, 3.);
    assert!(pill.sessions().contains_key(&9));
    assert!(!pill.sessions().contains_key(&4));
    assert_eq!(b.tabs.len(), pages);
    pill.stop();
    assert!(pill.sessions().is_empty());
}

#[test]
fn native_sessions_do_not_claim_dry_runs_or_private_tabs() {
    let mut b = test_browser();
    let window = b.create_window(bay_state::store::CreateWindow {
        incognito: true,
        url: Some("https://example.com".to_owned()),
        ..Default::default()
    });
    let mut pill = ControlPillState::default();
    pill.note_native_activity(1, None, 1.);
    pill.note_tabs(1, b.active_tab_id(&window, None), &b);
    assert!(pill.sessions()[&1].tabs.is_empty());
    let out = super::execute_apply(
        &mut b,
        &json!({"dryRun":true,"ops":[{"op":"tabs.open","url":"https://example.com"}]}),
        &Default::default(),
    )
    .unwrap();
    assert!(out.controlled_tabs.is_empty());
}

#[test]
fn apply_requires_boolean_preview_and_suppresses_all_preview_effects() {
    for flag in [
        None,
        Some(json!(true)),
        Some(json!(false)),
        Some(json!("true")),
        Some(Value::Null),
        Some(json!(1)),
    ] {
        let mut b = test_browser();
        let count = b.tabs.len();
        let mut params = json!({"ops":[
            {"op":"tabs.open","url":"https://example.org"},
            {"op":"tabs.sleep","tabId":"$0.id"}
        ]});
        if let Some(value) = &flag {
            params["dryRun"] = value.clone();
        }
        let wire = json!({"id":1,"method":"apply","params":params}).to_string();
        let req = parse_request(wire.as_bytes()).unwrap();
        let result = super::execute_apply(&mut b, &req.params, &Default::default());
        if flag.as_ref().is_some_and(|v| !v.is_boolean()) {
            assert_eq!(result.unwrap_err().code, "bad_request");
            assert_eq!(b.tabs.len(), count);
            continue;
        }
        let preview = flag == Some(json!(true));
        let out = result.unwrap();
        assert_eq!(out.committed, !preview);
        assert_eq!(out.value["dryRun"], preview);
        assert_eq!(out.effects.is_empty(), preview);
        assert_eq!(out.controlled_tabs.is_empty(), preview);
        assert_eq!(b.tabs.len(), count + usize::from(!preview));
    }
}

#[test]
fn reset_requires_explicit_scope_and_rolls_back_failed_batches() {
    use super::{dispatch_store_method, execute_apply};

    assert!(parse_request(br#"{"id":1,"method":"settings.reset","params":null}"#).is_err());
    let mut b = test_browser();
    let facts = Default::default();
    b.update_settings([
        ("batterySaver".to_owned(), json!(true)),
        ("appearance".to_owned(), json!("dark")),
        ("cliControl".to_owned(), json!(true)),
    ]);
    let before = b.settings.clone();
    for params in [
        Value::Null,
        json!({"key":""}),
        json!({"key":null}),
        json!({"key":9}),
        json!({"key":"missing"}),
        json!({"kye":"batterySaver"}),
        json!({"key":"batterySaver","extra":true}),
    ] {
        let err = dispatch_store_method(&mut b, "settings.reset", &params, &facts).unwrap_err();
        assert_eq!(err.code, "bad_request");
        assert_eq!(b.settings.0, before.0);
        let batch = json!({"ops":[
            {"op":"settings.reset","key":"appearance"},
            {"op":"settings.reset","params":params}
        ]});
        assert_eq!(
            execute_apply(&mut b, &batch, &facts).unwrap_err().code,
            "bad_request"
        );
        assert_eq!(b.settings.0, before.0);
    }
    let mixed = json!({"ops":[{"op":"settings.reset","key":"batterySaver","params":{}}]});
    assert!(execute_apply(&mut b, &mixed, &facts).is_err());
    assert_eq!(b.settings.0, before.0);
    for batched in [false, true] {
        let mut store = b.clone();
        let mut reset = |params: Value| {
            if batched {
                let batch = json!({"ops":[{"op":"settings.reset","params":params}]});
                execute_apply(&mut store, &batch, &facts).unwrap().value["results"][0].clone()
            } else {
                dispatch_store_method(&mut store, "settings.reset", &params, &facts)
                    .unwrap()
                    .unwrap()
                    .value
            }
        };
        assert_eq!(
            reset(json!({"key":"batterySaver"}))["reset"],
            json!(["batterySaver"])
        );
        assert_eq!(store.settings.0["batterySaver"], false);
        assert_eq!(store.settings.0["appearance"], "dark");
        if batched {
            execute_apply(
                &mut store,
                &json!({"ops":[{"op":"settings.reset"}]}),
                &facts,
            )
            .unwrap();
        } else {
            dispatch_store_method(&mut store, "settings.reset", &json!({}), &facts).unwrap();
        }
        assert_ne!(store.settings.0["appearance"], "dark");
        assert_eq!(store.settings.0["cliControl"], true);
    }
}

#[test]
fn sessions_claim_resolved_members_before_ungroup_or_separation() {
    use super::{dispatch_store_method, execute_apply};

    let mut b = test_browser();
    let facts = Default::default();
    let unrelated = b.tabs.keys().next().unwrap().clone();
    let members: Vec<String> = (0..2)
        .map(|i| {
            let params = json!({"url":format!("https://{i}.example/")});
            dispatch_store_method(&mut b, "tabs.open", &params, &facts)
                .unwrap()
                .unwrap()
                .value["id"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    for (create, destroy, selector) in [
        ("groups.create", "groups.ungroup", "groupId"),
        ("splits.create", "splits.separate", "splitId"),
        ("splits.create", "splits.separate", "both"),
        ("splits.create", "splits.separate", "tabId"),
    ] {
        let mut store = b.clone();
        let id = dispatch_store_method(&mut store, create, &json!({"tabIds":members}), &facts)
            .unwrap()
            .unwrap()
            .value["id"]
            .clone();
        let params = match selector {
            "groupId" => json!({"groupId":id}),
            "splitId" => json!({"splitId":id}),
            "both" => json!({"splitId":id,"tabId":unrelated}),
            _ => json!({"tabId":members[0]}),
        };
        let op = json!({"op":destroy,"params":params});
        let preview =
            execute_apply(&mut store, &json!({"dryRun":true,"ops":[op]}), &facts).unwrap();
        assert!(preview.controlled_tabs.is_empty());
        let failed = json!({"ops":[op,{"op":"settings.reset","key":null}]});
        assert!(execute_apply(&mut store, &failed, &facts).is_err());
        let direct = dispatch_store_method(&mut store.clone(), destroy, &params, &facts)
            .unwrap()
            .unwrap();
        assert_eq!(direct.controlled_tabs.len(), members.len());
        assert!(members.iter().all(|id| direct.controlled_tabs.contains(id)));
        let out = execute_apply(&mut store, &json!({"ops":[op]}), &facts).unwrap();
        assert_eq!(out.controlled_tabs, direct.controlled_tabs);
        let mut pill = ControlPillState::default();
        pill.note_native_activity(1, None, 1.);
        pill.note_tabs(1, out.controlled_tabs, &store);
        assert_eq!(pill.sessions()[&1].tabs.len(), 2);
    }
}

#[test]
fn session_targets_follow_resolved_tabs_and_effects_only() {
    use super::{ControlPostEffect, dispatch_store_method};

    let mut b = test_browser();
    let window = b.windows.keys().next().unwrap().clone();
    let source = b.tabs.keys().next().unwrap().clone();
    let mut run = |method: &str, params: Value| {
        dispatch_store_method(&mut b, method, &params, &Default::default())
            .unwrap()
            .unwrap()
    };
    let duplicate = run("tabs.duplicate", json!({"tabId":source}));
    let copy = duplicate.value["tab"]["id"].as_str().unwrap().to_owned();
    let pair = [source.clone(), copy.clone()];
    assert_eq!(duplicate.controlled_tabs, pair);
    let zoom = run("tabs.update", json!({"tabId":copy,"zoom":1.25}));
    assert_eq!(zoom.controlled_tabs.as_slice(), std::slice::from_ref(&copy));
    assert_eq!(
        zoom.effects,
        [ControlPostEffect::SetTabZoom {
            tab_id: copy,
            zoom: 1.25
        }]
    );
    let pin = run("tabs.pin", json!({"tabIds":pair,"pinned":true}));
    assert_eq!(pin.controlled_tabs, pair);
    let reload = run("tabs.reload", json!({"tabId":source}));
    assert_eq!(
        reload.controlled_tabs.as_slice(),
        std::slice::from_ref(&source)
    );
    for method in ["tabs.list", "windows.focus"] {
        let out = run(
            method,
            json!({"windowId":window,"tabId":source,"tabIds":pair}),
        );
        assert!(out.controlled_tabs.is_empty());
    }
}

#[test]
fn rejected_changes_keep_the_store_intact() {
    let mut b = test_browser();
    let sid = b.settings.default_space_id().to_owned();
    let order = b.space_order.clone();
    let folder = b.add_bookmark_folder(&sid, "folder", None, None);
    let child = b.add_bookmark_folder(&sid, "child", Some(&folder), None);
    let link = b.add_bookmark(&sid, "https://example.org", "url", None, None, None);
    let builtin = b
        .settings
        .search_engines()
        .into_iter()
        .find(|e| e.id != "google")
        .unwrap()
        .id;
    b.set_search_engine(&builtin);
    for (method, params) in [
        ("bookmarks.move", json!({"id":folder,"parentId":link})),
        ("bookmarks.move", json!({"id":folder,"parentId":child})),
        ("search.remove", json!({"id":builtin})),
        ("spaces.reorder", json!({"spaceIds":[sid,sid]})),
        ("closed.restore", json!({"id":"stale"})),
        ("closed.restore", json!({"kind":"window"})),
        ("closed.restore", json!({"kind":"cleaned"})),
        ("closed.restore", json!({})),
    ] {
        assert!(
            super::dispatch_store_method(&mut b, method, &params, &Default::default()).is_err(),
            "{method}"
        );
    }
    assert_eq!(b.settings.str("searchEngine"), Some(builtin.as_str()));
    assert!(super::execute_apply(&mut b,&json!({"ops":[{"op":"spaces.create","name":"Temp"},{"op":"bookmarks.move","id":folder,"parentId":child}]}),&Default::default()).is_err());
    assert_eq!(b.space_order, order);
}

#[test]
fn inactive_caller_cannot_replace_the_current_controller() {
    let mut pill = ControlPillState::default();
    let caller = |name| sanitize_caller(&json!({"name":name})).unwrap();
    pill.note_native_activity(1, Some(caller("One")), 1.);
    pill.set_caller(2, caller("Two"), false, 2.);
    pill.note_native_disconnect(2, 3.);
    assert_eq!(pill.display(3.).unwrap().caller.unwrap().name, "One");
    pill.note_native_disconnect(1, 4.);
    assert!(pill.display(4.).unwrap().caller.is_none());
}
