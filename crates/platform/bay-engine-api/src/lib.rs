//! The engine as the desktop app sees it: service calls for a profile, and events by topic. `calls` declares every
//! call with its arguments and answer; on the wire each is a name and a JSON object in and out. NNCore's are its
//! `nn_*` exports (engine/nncore/src/bay/core/public/nncore_engine.h, ABI 1), reached on macOS through the host glue's
//! NNCoreEngineBridge (bay-engine); tests use `StandIn`. Every engine answers the same way to what this crate refuses
//! itself: a service the app may not call, or a private window's profile.
//!
//! The store's requests become calls in bay-runtime (`bay_runtime::engine_requests`), so this crate knows nothing of
//! the store.
//!
//! `verbs` declares the app's other way to the desktop: the service bus, for what isn't the engine's.

pub mod calls;
pub mod schema;
mod secret;
pub mod verbs;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use serde::de::DeserializeOwned;
use serde_json::{Value, json};

pub use secret::Secret;

/// Native hosts allocate signed 32-bit identifiers. WebKit counts down from a negative base.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BrowserId(i32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChromeTabId(i32);

impl From<BrowserId> for i64 {
    fn from(id: BrowserId) -> Self {
        i64::from(id.0)
    }
}

impl From<ChromeTabId> for i64 {
    fn from(id: ChromeTabId) -> Self {
        i64::from(id.0)
    }
}

/// WebKit alone pairs a negative browser ID with the no-Chromium-tab sentinel.
/// Chromium and NNCore supply two positive IDs, which may coincide.
pub fn ready_ids(payload: &Value) -> Option<(BrowserId, Option<ChromeTabId>)> {
    let browser = i32::try_from(payload.get("browserId")?.as_i64()?).ok()?;
    let tab = i32::try_from(payload.get("tabId")?.as_i64()?).ok()?;
    let chrome_tab = match (browser, tab) {
        (..=-1, 0) => None,
        (1.., 1..) => Some(ChromeTabId(tab)),
        _ => return None,
    };
    Some((BrowserId(browser), chrome_tab))
}

/// The engine C interface's version this app speaks.
pub const ABI_VERSION: i32 = 1;

/// A call of `calls`: its arguments, which name what it answers.
pub trait Service: schema::Sent {
    const NAME: &'static str;
    type Answer: DeserializeOwned + 'static;

    /// The call for an engine profile ("" the default one).
    fn to(self, profile: impl Into<String>) -> Call {
        Call {
            name: Self::NAME,
            profile: profile.into(),
            args: self.json().unwrap_or_default(),
        }
    }

    /// The engine's answer, read.
    fn read(answer: Value) -> Result<Self::Answer, Refused> {
        if let Some(message) = answer.get("error") {
            let message = message.as_str().unwrap_or("refused").to_owned();
            return Err(Refused { message, answer });
        }
        // What was wrong isn't said: it may quote the answer, and that can hold a password.
        serde_json::from_value(answer).map_err(|_| Refused {
            message: format!("unexpected answer from {}", Self::NAME),
            answer: Value::Null,
        })
    }
}

/// Why a call has no answer, with what else the engine said of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Refused {
    pub message: String,
    pub answer: Value,
}

impl Refused {
    /// The engine went away without an answer.
    pub fn unanswered() -> Self {
        Self {
            message: "no answer".to_owned(),
            answer: Value::Null,
        }
    }
}

/// A service call on its way: its name, the engine profile ("" the default one) and its arguments (a JSON object).
/// `Service::to` makes one.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Call {
    pub name: &'static str,
    pub profile: String,
    pub args: Value,
}

impl Call {
    /// A call typed by a person, as the dev harness takes them; None when the app has no such call.
    pub fn named(name: &str, profile: &str, args: Value) -> Option<Self> {
        let service = calls::SERVICES
            .iter()
            .find(|service| service.name == name)?;
        Some(Self {
            name: service.name,
            profile: profile.to_owned(),
            args,
        })
    }
}

/// An event the engine sends: its topic and payload, whose "profile" is the app's name for the profile.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub topic: String,
    pub payload: Value,
}

pub type Reply = Box<dyn FnOnce(Value)>;
pub type Sink = Rc<dyn Fn(Event)>;
/// Hears a store request's call the engine answered with an error.
pub type OnError = Rc<dyn Fn(&Call, &Value)>;

/// An engine: where service calls go and events come from. Main thread only, as the engine's UI thread is.
pub trait Engine {
    /// The engine's interface version, to refuse an engine this app doesn't speak.
    fn abi_version(&self) -> i32;
    /// Runs a call the app may make; `reply` gets its JSON answer (`{"error": …}` on failure), maybe before this
    /// returns.
    fn send(&self, call: Call, reply: Reply);
    /// Where the engine's events go from now on.
    fn set_sink(&self, sink: Sink);
}

fn error(message: &str) -> Value {
    json!({ "error": message })
}

/// Why a call doesn't go to the engine at all: one the app may not make, or a private window's profile (the engine
/// would answer with, or write to, its parent profile's data).
pub fn refusal(call: &Call) -> Option<Value> {
    if !calls::SERVICES
        .iter()
        .any(|service| service.name == call.name)
    {
        return Some(error(&format!("not an engine call: {}", call.name)));
    }
    // A private window's downloads are its own: they may be listed, paused, resumed and cancelled.
    if call.profile.starts_with("incognito") && !call.name.starts_with("nn_downloads_") {
        return Some(error("no engine data for a private profile"));
    }
    (!call.args.is_object()).then(|| error("arguments must be a JSON object"))
}

/// Sends the call unless it's refused, which answers at once.
pub fn call(engine: &dyn Engine, call: Call, reply: Reply) {
    match refusal(&call) {
        Some(answer) => reply(answer),
        None => engine.send(call, reply),
    }
}

/// `call`, with the answer read.
pub fn ask<S: Service>(
    engine: &dyn Engine,
    profile: &str,
    service: S,
    reply: impl FnOnce(Result<S::Answer, Refused>) + 'static,
) {
    call(
        engine,
        service.to(profile),
        Box::new(move |answer| reply(S::read(answer))),
    );
}

/// An engine for tests: it records calls, answers each as it was told to (`{"ok": true}` otherwise), and sends events
/// when told to.
#[derive(Default)]
pub struct StandIn {
    pub calls: RefCell<Vec<Call>>,
    answers: RefCell<HashMap<&'static str, Value>>,
    sink: RefCell<Option<Sink>>,
}

impl StandIn {
    pub fn new() -> Self {
        Self::default()
    }

    /// What the service answers from now on.
    pub fn answer<S: Service>(&self, value: Value) {
        self.answers.borrow_mut().insert(S::NAME, value);
    }

    /// The engine sends an event.
    pub fn emit(&self, topic: &str, payload: Value) {
        let sink = self.sink.borrow().clone();
        if let Some(sink) = sink {
            sink(Event {
                topic: topic.to_owned(),
                payload,
            });
        }
    }
}

impl Engine for StandIn {
    fn abi_version(&self) -> i32 {
        ABI_VERSION
    }

    fn send(&self, call: Call, reply: Reply) {
        let answer = self
            .answers
            .borrow()
            .get(call.name)
            .cloned()
            .unwrap_or_else(|| json!({ "ok": true }));
        self.calls.borrow_mut().push(call);
        reply(answer);
    }

    fn set_sink(&self, sink: Sink) {
        *self.sink.borrow_mut() = Some(sink);
    }
}

#[cfg(test)]
mod tests {
    use super::calls::*;
    use super::*;

    fn answer<S: Service + 'static>(
        engine: &StandIn,
        profile: &str,
        service: S,
    ) -> Result<S::Answer, String> {
        let answer = Rc::new(RefCell::new(None));
        let out = answer.clone();
        ask(engine, profile, service, move |answer| {
            *out.borrow_mut() = Some(answer);
        });
        let answer = answer.take().expect("the stand-in answers at once");
        answer.map_err(|refused| refused.message)
    }

    #[test]
    fn only_the_apps_services_and_never_a_private_profile_reach_the_engine() {
        let engine = StandIn::new();
        engine.answer::<PrefsGet>(json!({ "value": true, "managed": false }));
        let name = "x".to_owned();
        let pref = answer(&engine, "", PrefsGet { name }).unwrap();
        assert_eq!(pref.value, true);
        let path = "/tmp/passwords.csv".to_owned();
        let refused = answer(&engine, "", PasswordsExport { path }).unwrap_err();
        assert!(refused.contains("not an engine call"), "the glue's own");
        answer(&engine, "incognito:w1", HistoryWatch {}).unwrap_err();
        let list = Call::named("nn_history_watch", "", json!([1])).unwrap();
        assert!(refusal(&list).is_some(), "arguments are an object");
        assert_eq!(Call::named("nn_passwords_export", "", json!({})), None);
        assert_eq!(
            engine.calls.borrow().len(),
            1,
            "a refused call never reaches the engine"
        );
        // A private window's own downloads can be paused.
        let id = "d".to_owned();
        assert!(
            answer(&engine, "incognito:w1", DownloadsPause { id })
                .unwrap()
                .ok
        );
    }

    #[test]
    fn a_call_sends_what_it_has_under_the_engines_keys() {
        let entry = VisitedPage {
            url: "https://a.test/".into(),
            title: "A".into(),
            visits: vec![1.5],
        };
        let call = HistoryAdd {
            pages: vec![entry],
            tolerance_ms: None,
        }
        .to("work");
        assert_eq!(
            (call.name, call.profile.as_str()),
            ("nn_history_add", "work")
        );
        assert_eq!(
            call.args,
            json!({ "pages": [{ "u": "https://a.test/", "t": "A", "v": [1.5] }] })
        );
        let configure = ExtensionsConfigure {
            id: "e".into(),
            site_access: Some(SiteAccess::AllSites),
            ..Default::default()
        };
        assert_eq!(
            configure.to("").args,
            json!({ "id": "e", "siteAccess": "allSites" })
        );
    }

    #[test]
    fn an_answer_is_read_or_refused_without_quoting_it() {
        let pages =
            json!({ "pages": { "https://a.test/": { "png": "p", "icon": "i" } }, "icons": {} });
        let icons = FaviconsGet::read(pages).unwrap();
        assert_eq!(icons.pages["https://a.test/"].icon, "i");

        let refused = PasswordsReveal::read(json!({ "password": ["hunter2"] })).unwrap_err();
        assert_eq!(
            refused,
            Refused {
                message: "unexpected answer from nn_passwords_reveal".into(),
                answer: Value::Null
            }
        );
        let revealed = PasswordsReveal::read(json!({ "password": "hunter2" })).unwrap();
        assert!(!format!("{revealed:?}").contains("hunter2"));
        assert_eq!(revealed.password.unwrap().as_str(), "hunter2");

        let error = json!({ "error": "couldn’t write", "imported": 3 });
        let refused = CookiesImport::read(error).unwrap_err();
        assert_eq!(refused.message, "couldn’t write");
        assert_eq!(refused.answer["imported"], 3);

        // An agent's missing profiles mustn't read as every profile.
        let agent = json!({ "id": "a", "name": "A", "created": 0 });
        let list = json!({ "agents": [agent], "requests": [], "loaded": true });
        CliAgentsList::read(list).unwrap_err();
    }

    #[test]
    fn every_call_has_one_declaration() {
        let all = SERVICES.iter().chain(HOST_SERVICES);
        let mut names: Vec<_> = all.map(|service| service.name).collect();
        assert!(names.iter().all(|name| name.starts_with("nn_")));
        let declared = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), declared);
    }
}
