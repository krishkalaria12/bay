//! The engine as the desktop app sees it: service calls by name for a profile, with a JSON object in and out, and
//! events by topic. NNCore's are its `nn_*` exports
//! (engine/nncore/src/bay/core/public/nncore_engine.h, ABI 1), reached on macOS through the host glue's
//! NNCoreEngineBridge (bay-engine); tests use `StandIn`. Every engine answers the same way to what this crate refuses
//! itself: a service the app may not call, or a private window's profile.
//!
//! The store's requests become calls in bay-runtime (`bay_runtime::engine_requests`), so this crate knows nothing of
//! the store.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use serde_json::{Value, json};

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

/// The engine services the app calls (Windows and Linux allow only these: scripts/windows/generate-engine-calls.py): history, icons, closed tabs,
/// bookmarks, the preferences the engine allows, suggestions, spelling, the command-line agent, and the settings' saved
/// passwords, autofill, extensions, site settings, zoom levels and external apps, Adaptive Dark Mode, and what an import
/// from another browser writes (cookies, autofill, extensions).
pub const SERVICES: [&str; 61] = [
    "nn_telemetry_set_period",
    "nn_telemetry_take",
    "nn_history_query",
    "nn_history_add",
    "nn_history_import",
    "nn_history_delete_urls",
    "nn_history_watch",
    "nn_favicons_get",
    "nn_favicons_set",
    "nn_tab_restore_load",
    "nn_bookmarks_tree",
    "nn_bookmarks_apply",
    "nn_bookmarks_watch",
    "nn_downloads_list",
    "nn_downloads_pause",
    "nn_downloads_resume",
    "nn_downloads_cancel",
    "nn_downloads_remove",
    "nn_prefs_get",
    "nn_prefs_set",
    "nn_search_suggestions",
    "nn_spare_warmup",
    "nn_spell_words",
    "nn_spell_word",
    "nn_cli_control",
    "nn_cli_agents",
    "nn_cli_agent_answer",
    "nn_cli_agent_revoke",
    // Settings › Privacy, Passwords, Autofill and Extensions.
    "nn_passwords_list",
    "nn_passwords_unlock",
    "nn_passwords_reveal",
    "nn_passwords_add",
    "nn_passwords_update",
    "nn_passwords_remove",
    "nn_passwords_exceptions",
    "nn_passwords_allow",
    "nn_autofill_addresses",
    "nn_autofill_cards",
    "nn_autofill_save_address",
    "nn_autofill_save_card",
    "nn_autofill_remove",
    "nn_autofill_card_number",
    "nn_extensions_list",
    "nn_extensions_set_enabled",
    "nn_extensions_configure",
    "nn_extensions_reload",
    "nn_extensions_uninstall",
    "nn_extensions_install",
    "nn_site_settings_get",
    "nn_site_settings_set",
    "nn_site_settings_origins",
    "nn_site_settings_reset",
    "nn_site_data_clear",
    "nn_zoom_list",
    "nn_zoom_set",
    "nn_external_apps_allowances",
    "nn_external_apps_remove",
    // Adaptive Dark Mode: which pages are darkened while the app is dark.
    "nn_adaptive_dark_set",
    // What an import from another browser writes.
    "nn_cookies_import",
    "nn_autofill_import",
    "nn_extensions_import",
];

/// The engine C interface's version this app speaks.
pub const ABI_VERSION: i32 = 1;

/// A service call: its name, the engine profile ("" the default one) and its arguments (a JSON object).
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub name: String,
    pub profile: String,
    pub args: Value,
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
    if !SERVICES.contains(&call.name.as_str()) {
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

/// An engine for tests: it records calls, answers each from what it was told for its name (`{}` otherwise), and sends
/// events when told to.
#[derive(Default)]
pub struct StandIn {
    pub calls: RefCell<Vec<Call>>,
    answers: RefCell<HashMap<String, Value>>,
    sink: RefCell<Option<Sink>>,
}

impl StandIn {
    pub fn new() -> Self {
        Self::default()
    }

    /// What the service answers from now on.
    pub fn answer(&self, name: &str, value: Value) {
        self.answers.borrow_mut().insert(name.to_owned(), value);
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
            .get(&call.name)
            .cloned()
            .unwrap_or_else(|| json!({}));
        self.calls.borrow_mut().push(call);
        reply(answer);
    }

    fn set_sink(&self, sink: Sink) {
        *self.sink.borrow_mut() = Some(sink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
