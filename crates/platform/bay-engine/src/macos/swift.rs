//! The Mac services only Swift can reach (swift/Services.swift): verbs with JSON in and out, and the events they send,
//! each heard by its subscriber. Main thread only.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use bay_engine_api::verbs::{Event, Verb};
use serde_json::Value;

use super::c;

type Reply = unsafe extern "C" fn(*mut c_void, *const c_char);
type OnEvent = unsafe extern "C" fn(*const c_char, *const c_char);
type Done = Box<dyn FnOnce(Value)>;
type Subscriber = Rc<dyn Fn(Value)>;

#[cfg(not(bay_engine_stub))]
unsafe extern "C" {
    fn bay_swift_call(name: *const c_char, args: *const c_char, reply: Reply, context: *mut c_void);
    fn bay_swift_set_event_handler(handler: Option<OnEvent>);
}

// Builds without the engine's framework have no Swift library: every service answers null.
#[cfg(bay_engine_stub)]
unsafe fn bay_swift_call(_: *const c_char, _: *const c_char, reply: Reply, context: *mut c_void) {
    // SAFETY: the context is the reply the caller boxed; answering takes it back once.
    unsafe { reply(context, c"null".as_ptr()) }
}
#[cfg(bay_engine_stub)]
unsafe fn bay_swift_set_event_handler(_: Option<OnEvent>) {}

thread_local! {
    static SUBSCRIBERS: RefCell<HashMap<Event, Subscriber>> = RefCell::default();
}

unsafe fn parse(json: *const c_char) -> Value {
    if json.is_null() {
        return Value::Null;
    }
    // SAFETY: a NUL-terminated string valid for the callback.
    let text = unsafe { CStr::from_ptr(json) }.to_string_lossy();
    serde_json::from_str(&text).unwrap_or(Value::Null)
}

unsafe extern "C" fn replied(context: *mut c_void, json: *const c_char) {
    // SAFETY: the context `call` boxed, given back once; the string is valid for the callback.
    let (done, value) = unsafe { (Box::from_raw(context as *mut Done), parse(json)) };
    let _ = catch_unwind(AssertUnwindSafe(move || done(value)));
}

/// Asks `verb`; `done` hears the answer on the main thread (null when it failed), at once when the service answers at
/// once.
pub fn call(verb: Verb, args: &Value, done: impl FnOnce(Value) + 'static) {
    let (name, args) = (c(verb.name()), c(&args.to_string()));
    let done: Done = Box::new(done);
    let context = Box::into_raw(Box::new(done)) as *mut c_void;
    // SAFETY: main thread; the library copies the strings and `replied` takes the context back once.
    unsafe { bay_swift_call(name.as_ptr(), args.as_ptr(), replied, context) }
}

/// Asks a service that answers at once; null when it doesn't.
pub fn ask(verb: Verb, args: &Value) -> Value {
    let answer = Rc::new(RefCell::new(Value::Null));
    let slot = answer.clone();
    call(verb, args, move |value| *slot.borrow_mut() = value);
    answer.take()
}

unsafe extern "C" fn on_event(name: *const c_char, json: *const c_char) {
    if name.is_null() {
        return;
    }
    // SAFETY: NUL-terminated strings valid for the callback.
    let (name, value) = unsafe { (CStr::from_ptr(name).to_string_lossy(), parse(json)) };
    let subscriber = Event::named(&name)
        .and_then(|event| SUBSCRIBERS.with_borrow(|all| all.get(&event).cloned()));
    if let Some(subscriber) = subscriber {
        let _ = catch_unwind(AssertUnwindSafe(move || subscriber(value)));
    }
}

/// Hears `event` from now on, in place of who did.
pub fn subscribe(event: Event, handler: impl Fn(Value) + 'static) {
    SUBSCRIBERS.with_borrow_mut(|all| all.insert(event, Rc::new(handler)));
    // SAFETY: main thread; `on_event` lives as long as the process.
    unsafe { bay_swift_set_event_handler(Some(on_event)) }
}
