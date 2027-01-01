//! The service bus on the Chromium host (Windows, Linux): each verb goes through [`routes`] to the host session's
//! modules, and the host's events come back to their subscribers. Main thread only.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

use bay_engine::chromium::services as host;
use bay_engine_api::verbs::{Event, Verb};
use serde_json::Value;

use super::routes::{self, HostCall, HostEvent, Reply, Route};

type Subscriber = Rc<dyn Fn(Value)>;
type WatchDone = Box<dyn FnOnce(Value)>;

thread_local! {
    static SUBSCRIBERS: RefCell<HashMap<Event, Subscriber>> = RefCell::default();
    static HOST_MODULES: RefCell<HashSet<&'static str>> = RefCell::default();
    static WATCHING: Cell<bool> = const { Cell::new(false) };
    static WATCH_QUEUE: RefCell<VecDeque<(Vec<String>, WatchDone)>> = RefCell::default();
    static WATCHED_FOLDERS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn send(
    parent: Option<super::ServiceParent>,
    call: HostCall,
    done: impl FnOnce(Option<Value>) + 'static,
) {
    let (module, method) = (call.module, call.method);
    let reply = move |answer: Result<Value, String>| {
        done(
            answer
                .map_err(|error| eprintln!("bay: {module}.{method} failed: {error}"))
                .ok(),
        )
    };
    if let Some(parent) = parent {
        parent.call(module, method, &call.args, reply);
    } else {
        host::call(module, method, &call.args, reply);
    }
}

/// Asks `verb`; `done` hears the answer on the main thread, null when it failed or has no host service.
pub fn call(verb: Verb, args: &Value, done: impl FnOnce(Value) + 'static) {
    dispatch(None, verb, args, done);
}

pub(super) fn dispatch(
    parent: Option<super::ServiceParent>,
    verb: Verb,
    args: &Value,
    done: impl FnOnce(Value) + 'static,
) {
    match routes::route(verb, args) {
        Route::Import => (crate::hooks::hooks().call)(verb, args, Box::new(done)),
        Route::Unsupported => {
            eprintln!(
                "bay: service {} is unavailable on this desktop",
                verb.name()
            );
            done(Value::Null);
        }
        Route::WatchFolders(next) => {
            WATCH_QUEUE.with_borrow_mut(|queue| queue.push_back((next, Box::new(done))));
            next_watch();
        }
        Route::Host { call, reply } => send(parent, call, move |answer| match (answer, reply) {
            (None, _) => done(Value::Null),
            (Some(value), Reply::Answer) => done(value),
            (Some(_), Reply::Fixed(value)) => done(value),
            (Some(_), Reply::Then(next)) => {
                send(None, next, move |answer| done(answer.unwrap_or_default()))
            }
        }),
    }
}

/// Serializes whole-set changes, so a later update diffs against the preceding settled watch set.
fn next_watch() {
    if WATCHING.replace(true) {
        return;
    }
    let Some((next, done)) = WATCH_QUEUE.with_borrow_mut(VecDeque::pop_front) else {
        WATCHING.set(false);
        return;
    };
    let previous = WATCHED_FOLDERS.with_borrow(Clone::clone);
    let calls = routes::watch_folders(&previous, &next);
    if calls.is_empty() {
        return watch_finished(next, done, true);
    }
    let pending = Rc::new(RefCell::new((calls.len(), true, Some(done), next)));
    for call in calls {
        let pending = pending.clone();
        send(None, call, move |answer| {
            let completed = {
                let mut state = pending.borrow_mut();
                state.0 -= 1;
                state.1 &= answer.is_some_and(|value| value != false);
                (state.0 == 0).then(|| (state.1, state.2.take(), state.3.clone()))
            };
            if let Some((ok, Some(done), next)) = completed {
                watch_finished(next, done, ok);
            }
        });
    }
}

fn watch_finished(next: Vec<String>, done: WatchDone, ok: bool) {
    if ok {
        WATCHED_FOLDERS.set(next);
    }
    WATCHING.set(false);
    done(Value::Bool(ok));
    next_watch();
}

/// Asks a verb the host answers before returning; null when it can't (the host's async-only services included).
/// Prefer [`call`] or `services::answer`: most Chromium services reply later.
pub fn ask(verb: Verb, args: &Value) -> Value {
    match routes::route(verb, args) {
        Route::Import => (crate::hooks::hooks().ask)(verb, args),
        Route::Host {
            call,
            reply: reply @ (Reply::Answer | Reply::Fixed(_)),
        } => match (host::ask(call.module, call.method, &call.args), reply) {
            (Ok(value), Reply::Answer) => value,
            (Ok(_), Reply::Fixed(value)) => value,
            _ => Value::Null,
        },
        _ => Value::Null,
    }
}

fn deliver(event: Event, payload: Value) {
    let subscriber = SUBSCRIBERS.with_borrow(|all| all.get(&event).cloned());
    if let Some(subscriber) = subscriber {
        subscriber(payload);
    }
}

/// Hears `event` from now on, in place of who did.
pub fn subscribe(event: Event, handler: impl Fn(Value) + 'static) {
    SUBSCRIBERS.with_borrow_mut(|all| all.insert(event, Rc::new(handler)));
    let Some(module) = routes::event_module(event) else {
        return;
    };
    if !HOST_MODULES.with_borrow_mut(|modules| modules.insert(module)) {
        return;
    }
    host::subscribe(module, move |name, payload| {
        match routes::host_event(module, name, payload) {
            Some(HostEvent::Deliver(event, payload)) => deliver(event, payload),
            Some(HostEvent::Refresh(call, event)) => send(None, call, move |answer| {
                if let Some(payload) = answer {
                    deliver(event, payload);
                }
            }),
            None => {}
        }
    });
}
