//! The engine interface on the stand-in engine: what's refused, what the store's requests become, and events.

use std::cell::RefCell;
use std::rc::Rc;

use bay_engine_api::{Call, StandIn, call, dispatch};
use bay_state::store::{Effect, HistoryRow};
use serde_json::{Value, json};

fn ask(engine: &StandIn, name: &str, profile: &str, args: Value) -> Value {
    let answer = Rc::new(RefCell::new(Value::Null));
    let out = answer.clone();
    call(
        engine,
        Call {
            name: name.into(),
            profile: profile.into(),
            args,
        },
        Box::new(move |v| *out.borrow_mut() = v),
    );
    answer.take()
}

#[test]
fn only_the_apps_services_and_never_a_private_profile_reach_the_engine() {
    let engine = StandIn::new();
    engine.answer("nn_prefs_get", json!({ "value": true }));
    assert_eq!(
        ask(&engine, "nn_prefs_get", "", json!({ "name": "x" })),
        json!({ "value": true })
    );
    assert!(
        ask(&engine, "nn_cookies_apply", "", json!({}))["error"]
            .as_str()
            .unwrap()
            .contains("not an engine call")
    );
    assert!(ask(&engine, "nn_history_query", "incognito:w1", json!({}))["error"].is_string());
    assert!(ask(&engine, "nn_history_query", "", json!([1]))["error"].is_string());
    assert_eq!(
        engine.calls.borrow().len(),
        1,
        "a refused call never reaches the engine"
    );
    // A private window's own downloads can be paused.
    engine.answer("nn_downloads_pause", json!({}));
    assert_eq!(
        ask(
            &engine,
            "nn_downloads_pause",
            "incognito:w1",
            json!({ "id": "d" })
        ),
        json!({})
    );
}

#[test]
fn dispatch_sends_the_stores_requests_and_returns_the_apps() {
    let engine = StandIn::new();
    engine.answer(
        "nn_history_import",
        json!({ "error": "profile not loaded" }),
    );
    let failures = Rc::new(RefCell::new(Vec::new()));
    let seen = failures.clone();
    let left = dispatch(
        &engine,
        vec![
            Effect::DeleteHistoryUrls {
                profile: "".into(),
                urls: vec![],
            },
            Effect::ImportHistory {
                profile: "".into(),
                rows: vec![HistoryRow {
                    url: "https://b.com/".into(),
                    title: "B".into(),
                    visits: 1.0,
                    last_visit: 1.0,
                }],
            },
            Effect::EndPrivateSession {
                space_id: "incognito:w".into(),
            },
        ],
        Rc::new(move |c: &Call, answer: &Value| {
            seen.borrow_mut().push((c.name.clone(), answer.clone()))
        }),
    );
    assert_eq!(
        left,
        [Effect::EndPrivateSession {
            space_id: "incognito:w".into()
        }]
    );
    let names: Vec<String> = engine
        .calls
        .borrow()
        .iter()
        .map(|c| c.name.clone())
        .collect();
    assert_eq!(names, ["nn_history_import"], "an empty delete isn't sent");
    assert_eq!(failures.borrow()[0].0, "nn_history_import");
}

#[test]
fn the_store_and_the_engine_meet_through_effects() {
    let mut b = bay_state::Browser::new(bay_state::store::resolve_typed);
    b.import_history(
        "default",
        &[HistoryRow {
            url: "https://visited.example/".into(),
            title: "V".into(),
            visits: 1.0,
            last_visit: 5.0,
        }],
    );
    b.remove_history("default", &["https://visited.example/".into()]);
    let engine = StandIn::new();
    let left = dispatch(&engine, b.take_effects(), Rc::new(|_: &Call, _: &Value| {}));
    assert!(left.is_empty());
    let calls = engine.calls.borrow();
    assert_eq!(
        calls.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["nn_history_import", "nn_history_delete_urls"]
    );
    assert_eq!(calls[0].profile, "", "the default space's engine profile");
}
