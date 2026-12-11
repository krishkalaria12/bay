//! The engine interface on the stand-in engine: what's refused.

use std::cell::RefCell;
use std::rc::Rc;

use bay_engine_api::{Call, StandIn, call};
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
