//! What the store asks of the engine (`bay_state::store::Effect`) as engine calls (bay-engine-api); what only the app
//! can do (opening an app address, ending a private WebKit session) comes back as `Routed::App`.

use bay_engine_api::{Call, Engine, OnError, call};
use bay_state::JsNumber;
use bay_state::store::Effect;
use serde_json::{Value, json};

/// Chromium defaults to enabling battery saver below 20%. Override that default
/// at launch, even for an existing session without a saved choice. This is a
/// browser-wide preference, so switching profiles never needs another write.
#[derive(Default)]
pub struct BatterySaver {
    requested: Option<bool>,
    managed: Option<bool>,
}

impl BatterySaver {
    /// A policy overrides the local choice without replacing it. Once it goes
    /// away, apply the user's saved choice again on the next sync.
    pub fn set_managed(&mut self, managed: Option<bool>) -> bool {
        if self.managed == managed {
            return false;
        }
        self.managed = managed;
        self.requested = None;
        true
    }

    pub fn managed(&self) -> Option<bool> {
        self.managed
    }

    pub fn follow(&mut self, settings: &bay_state::store::Settings) -> Option<Call> {
        let enabled = settings.value("batterySaver").and_then(Value::as_bool) == Some(true);
        if self.managed.is_some() || self.requested == Some(enabled) {
            return None;
        }
        self.requested = Some(enabled);
        // performance_manager::user_tuning::prefs::BatterySaverModeState
        const DISABLED: i32 = 0;
        const ENABLED_BELOW_THRESHOLD: i32 = 1;
        Some(Call {
            name: "nn_prefs_set".into(),
            profile: String::new(),
            args: json!({
                "name": "performance_tuning.battery_saver_mode.state",
                "value": if enabled { ENABLED_BELOW_THRESHOLD } else { DISABLED },
            }),
        })
    }
}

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
            // Whole numbers go as integers, as JavaScript's JSON writes them.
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

/// A history request with no rows or addresses: there is nothing to send the engine.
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

    use super::{BatterySaver, dispatch};

    #[test]
    fn battery_saver_overrides_chromiums_default_once_and_follows_changes() {
        let mut settings = bay_state::store::Settings::default();
        let mut saver = BatterySaver::default();
        let off = saver.follow(&settings).unwrap();
        assert_eq!(off.name, "nn_prefs_set");
        assert_eq!(off.profile, "");
        assert_eq!(
            off.args,
            json!({"name": "performance_tuning.battery_saver_mode.state", "value": 0})
        );
        assert_eq!(saver.follow(&settings), None);
        settings.0.insert("batterySaver".into(), json!(true));
        assert_eq!(saver.follow(&settings).unwrap().args["value"], 1);
        assert_eq!(saver.follow(&settings), None);
        assert_eq!(
            BatterySaver::default().follow(&settings).unwrap().args["value"],
            1
        );
        settings.0.insert("batterySaver".into(), json!(false));
        assert_eq!(saver.follow(&settings), Some(off));
    }

    #[test]
    fn battery_saver_restores_the_local_choice_after_policy_is_removed() {
        let settings = bay_state::store::Settings::default();
        let mut saver = BatterySaver::default();
        let off = saver.follow(&settings).unwrap();
        assert!(saver.set_managed(Some(true)));
        assert_eq!(saver.follow(&settings), None);
        assert!(!saver.set_managed(Some(true)));
        assert!(saver.set_managed(None));
        assert_eq!(saver.follow(&settings), Some(off));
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
        let mut b = bay_state::Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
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
