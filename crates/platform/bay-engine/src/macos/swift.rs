//! The Mac services only Swift can reach (swift/Services.swift): asked by name with JSON in and out, and the events they
//! send, each heard by its area's subscriber ("area.event"). Main thread only.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use serde_json::Value;

type Reply = unsafe extern "C" fn(*mut c_void, *const c_char);
type Event = unsafe extern "C" fn(*const c_char, *const c_char);
type Done = Box<dyn FnOnce(Value)>;
type Subscriber = Rc<dyn Fn(&str, Value)>;

#[cfg(not(bay_engine_stub))]
unsafe extern "C" {
    fn bay_swift_call(name: *const c_char, args: *const c_char, reply: Reply, context: *mut c_void);
    fn bay_swift_set_event_handler(handler: Option<Event>);
}

// Builds without the engine's framework have no Swift library: every service answers null.
#[cfg(bay_engine_stub)]
unsafe fn bay_swift_call(_: *const c_char, _: *const c_char, reply: Reply, context: *mut c_void) {
    // SAFETY: the context is the reply the caller boxed; answering takes it back once.
    unsafe { reply(context, c"null".as_ptr()) }
}
#[cfg(bay_engine_stub)]
unsafe fn bay_swift_set_event_handler(_: Option<Event>) {}

thread_local! {
    static SUBSCRIBERS: RefCell<HashMap<&'static str, Subscriber>> = RefCell::default();
}

fn c(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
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

/// Asks `name`; `done` hears the answer on the main thread (null when it failed), at once when the service answers at
/// once.
pub fn call(name: &str, args: &Value, done: impl FnOnce(Value) + 'static) {
    let (name, args) = (c(name), c(&args.to_string()));
    let done: Done = Box::new(done);
    let context = Box::into_raw(Box::new(done)) as *mut c_void;
    // SAFETY: main thread; the library copies the strings and `replied` takes the context back once.
    unsafe { bay_swift_call(name.as_ptr(), args.as_ptr(), replied, context) }
}

/// Asks a service that answers at once; null when it doesn't.
pub fn ask(name: &str, args: &Value) -> Value {
    let answer = Rc::new(RefCell::new(Value::Null));
    let slot = answer.clone();
    call(name, args, move |value| *slot.borrow_mut() = value);
    answer.take()
}

unsafe extern "C" fn event(name: *const c_char, json: *const c_char) {
    if name.is_null() {
        return;
    }
    // SAFETY: NUL-terminated strings valid for the callback.
    let (name, value) = unsafe { (CStr::from_ptr(name).to_string_lossy(), parse(json)) };
    let area = name.split('.').next().unwrap_or_default();
    let subscriber = SUBSCRIBERS.with_borrow(|all| all.get(area).cloned());
    if let Some(subscriber) = subscriber {
        let _ = catch_unwind(AssertUnwindSafe(move || subscriber(&name, value)));
    }
}

/// Hears every event of `area` ("webkit" hears "webkit.navigation"), by its full name; one subscriber an area.
pub fn subscribe(area: &'static str, handler: impl Fn(&str, Value) + 'static) {
    SUBSCRIBERS.with_borrow_mut(|all| all.insert(area, Rc::new(handler)));
    // SAFETY: main thread; `event` lives as long as the process.
    unsafe { bay_swift_set_event_handler(Some(event)) }
}
