//! What the store asks of the engine (`bay_state::store::Effect`) as engine calls (bay-engine-api); what only the app
//! can do (opening an app address, ending a private WebKit session) comes back as `Routed::App`.

use bay_engine_api::{Call, Engine, OnError, call};
use bay_state::JsNumber;
use bay_state::store::Effect;
use serde_json::{Value, json};

/// What a store request needs: an engine call, or the app's own handling.
#[derive(Clone, Debug, PartialEq)]
pub enum Routed {
    Engine(Call),
    App(Effect),
}

/// What a store request becomes.
pub fn route(effect: Effect) -> Routed {
    match effect {
        Effect::DeleteHistoryUrls { profile, urls } => Routed::Engine(Call {
            name: "nn_history_delete_urls".into(),
            profile,
            args: json!({ "urls": urls }),
        }),
        Effect::ImportHistory { profile, rows } => {
            // Whole numbers go as integers, as the React Native app's JSON writes them.
            let number = |n: f64| serde_json::to_value(JsNumber(n)).unwrap_or(Value::Null);
            let rows: Vec<Value> =
                rows.iter().map(|r| json!({ "u": r.url, "t": r.title, "n": number(r.visits), "l": number(r.last_visit) })).collect();
            Routed::Engine(Call {
                name: "nn_history_import".into(),
                profile,
                args: json!({ "rows": rows }),
            })
        }
        other => Routed::App(other),
    }
}

/// A history request with no rows or addresses: the React Native app doesn't call the engine for one.
fn nothing_to_send(call: &Call) -> bool {
    ["urls", "rows"].iter().any(|key| {
        call.args
            .get(*key)
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
    })
}

/// Sends what the store asked of the engine; the requests only the app can handle, in order. A request with nothing
/// to send is dropped.
pub fn dispatch(engine: &dyn Engine, effects: Vec<Effect>, on_error: OnError) -> Vec<Effect> {
    let mut app = Vec::new();
    for effect in effects {
        match route(effect) {
            Routed::Engine(c) => {
                if nothing_to_send(&c) {
                    continue;
                }
                let failed = on_error.clone();
                let sent = c.clone();
                call(
                    engine,
                    c,
                    Box::new(move |answer| {
                        if answer.get("error").is_some() {
                            failed(&sent, &answer);
                        }
                    }),
                );
            }
            Routed::App(e) => app.push(e),
        }
    }
    app
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use bay_engine_api::{Call, StandIn};
    use bay_state::store::{Effect, HistoryRow};
    use serde_json::{Value, json};

    use super::dispatch;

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
}
