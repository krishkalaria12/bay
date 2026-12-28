//! The service bus on the Chromium host (Windows, Linux): each verb goes through [`routes`] to the host session's
//! modules, and the host's events come back to the area that subscribed. Main thread only.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

use bay_engine::chromium::services as host;
use serde_json::Value;

use super::routes::{self, HostCall, HostEvent, Reply, Route};

type Subscriber = Rc<dyn Fn(&str, Value)>;
type WatchDone = Box<dyn FnOnce(Value)>;

thread_local! {
    static SUBSCRIBERS: RefCell<HashMap<&'static str, Subscriber>> = RefCell::default();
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
        if host::requires_window(module, method) {
            (crate::hooks::hooks().picker_without_window)();
        }
        host::call(module, method, &call.args, reply);
    }
}

/// Asks `verb`; `done` hears the answer on the main thread, null when it failed or has no host service.
pub fn call(verb: &str, args: &Value, done: impl FnOnce(Value) + 'static) {
    dispatch(None, verb, args, done);
}

pub(super) fn dispatch(
    parent: Option<super::ServiceParent>,
    verb: &str,
    args: &Value,
    done: impl FnOnce(Value) + 'static,
) {
    match routes::route(verb, args) {
        Route::Import => (crate::hooks::hooks().call)(verb, args, Box::new(done)),
        Route::Unsupported => {
            eprintln!("bay: service {verb} is unavailable on this desktop");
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
pub fn ask(verb: &str, args: &Value) -> Value {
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

fn deliver(name: &'static str, payload: Value) {
    let subscriber = SUBSCRIBERS.with_borrow(|all| all.get(routes::area(name)).cloned());
    if let Some(subscriber) = subscriber {
        subscriber(name, payload);
    }
}

/// Hears every event of `area` by its full name ("updater" hears "updater.changed"); one subscriber an area.
pub fn subscribe(area: &'static str, handler: impl Fn(&str, Value) + 'static) {
    SUBSCRIBERS.with_borrow_mut(|all| all.insert(area, Rc::new(handler)));
    for &module in routes::event_modules(area) {
        if !HOST_MODULES.with_borrow_mut(|modules| modules.insert(module)) {
            continue;
        }
        host::subscribe(module, move |event, payload| {
            match routes::host_event(module, event, payload) {
                Some(HostEvent::Deliver(name, payload)) => deliver(name, payload),
                Some(HostEvent::Refresh(call, name)) => send(None, call, move |answer| {
                    if let Some(payload) = answer {
                        deliver(name, payload);
                    }
                }),
                None => {}
            }
        });
    }
}
