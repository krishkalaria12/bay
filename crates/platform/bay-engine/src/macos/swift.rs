//! The Mac services only Swift can reach (swift/Services.swift): asked by name with JSON in and out, and the events they
//! send, each heard by its area's subscriber ("area.event"). Main thread only.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use serde_json::Value;

use super::ffi::{PairHandler, StrReply, box_reply, c, extern_or_stub, json_reply, text};

type Subscriber = Rc<dyn Fn(&str, Value)>;

extern_or_stub! {
    fn bay_swift_call(name: *const c_char, args: *const c_char, reply: StrReply, context: *mut c_void) =
        unsafe { reply(context, c"null".as_ptr()) };
    fn bay_swift_set_event_handler(handler: Option<PairHandler>);
}

thread_local! {
    static SUBSCRIBERS: RefCell<HashMap<&'static str, Subscriber>> = RefCell::default();
}

/// Asks `name`; `done` hears the answer on the main thread (null when it failed), at once when the service answers at
/// once.
pub fn call(name: &str, args: &Value, done: impl FnOnce(Value) + 'static) {
    let (name, args) = (c(name), c(&args.to_string()));
    unsafe { bay_swift_call(name.as_ptr(), args.as_ptr(), json_reply, box_reply(done)) }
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
    let name = text(name);
    let value = (!json.is_null())
        .then(|| serde_json::from_str(&text(json)).ok())
        .flatten()
        .unwrap_or(Value::Null);
    let area = name.split('.').next().unwrap_or_default();
    if let Some(subscriber) = SUBSCRIBERS.with_borrow(|all| all.get(area).cloned()) {
        let _ = catch_unwind(AssertUnwindSafe(move || subscriber(&name, value)));
    }
}

/// Hears every event of `area` ("webkit" hears "webkit.navigation"), by its full name; one subscriber an area.
pub fn subscribe(area: &'static str, handler: impl Fn(&str, Value) + 'static) {
    SUBSCRIBERS.with_borrow_mut(|all| all.insert(area, Rc::new(handler)));
    unsafe { bay_swift_set_event_handler(Some(event)) }
}
