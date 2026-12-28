//! HostSession service transport, with positional JSON arguments and exactly-once replies.
use super::{defer, ffi, host};
use serde_json::Value;
use std::{cell::RefCell, collections::HashMap, ffi::c_void, rc::Rc};

type Handler = Rc<dyn Fn(&str, Value)>;
type Reply = Box<dyn FnOnce(Result<Value, String>)>;
thread_local! { static HANDLERS: RefCell<HashMap<&'static str, Vec<Handler>>> = RefCell::new(HashMap::new()); }

pub(crate) fn decode(json: &str) -> Result<Value, String> {
    let mut envelope: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    if let Some(error) = envelope.get("error") {
        return Err(error["message"]
            .as_str()
            .or_else(|| error.as_str())
            .unwrap_or("host service failed")
            .into());
    }
    envelope
        .get_mut("value")
        .map(Value::take)
        .ok_or_else(|| "invalid host envelope".into())
}
pub fn call(
    module: &str,
    method: &str,
    args: &Value,
    done: impl FnOnce(Result<Value, String>) + 'static,
) {
    invoke(
        std::ptr::null_mut(),
        module,
        method,
        args,
        Box::new(move |result| defer(move || done(result))),
    );
}
/// Calls through the captured window's session. Missing or closed parents cancel the request;
/// they never route through the coordinator or another window.
pub fn call_parented(
    parent: Option<super::shell::ChromeWindow>,
    module: &str,
    method: &str,
    args: &Value,
    done: impl FnOnce(Result<Value, String>) + 'static,
) {
    let Some(parent) = parent.filter(|window| window.is_live()) else {
        defer(move || done(Err("parent window closed".into())));
        return;
    };
    invoke(
        parent.native(),
        module,
        method,
        args,
        Box::new(move |answer| {
            // The native host cancels pending replies on detach. A successful reply may
            // already be queued when it closes, so check the same parent again on delivery.
            defer(move || {
                done(if parent.is_live() {
                    answer
                } else {
                    Err("parent window closed".into())
                });
            });
        }),
    );
}
/// Synchronous; never spins a nested loop or waits for an asynchronous answer.
pub fn ask(module: &str, method: &str, args: &Value) -> Result<Value, String> {
    let result = Rc::new(RefCell::new(None));
    let answer = result.clone();
    invoke(
        std::ptr::null_mut(),
        module,
        method,
        args,
        Box::new(move |value| *answer.borrow_mut() = Some(value)),
    );
    result
        .borrow_mut()
        .take()
        .unwrap_or_else(|| Err("async_only".into()))
}
pub fn subscribe(module: &'static str, handler: impl Fn(&str, Value) + 'static) {
    HANDLERS.with_borrow_mut(|handlers| handlers.entry(module).or_default().push(Rc::new(handler)));
}
pub fn emit(module: String, event: String, payload: Value) {
    defer(move || {
        let handlers =
            HANDLERS.with_borrow(|all| all.get(module.as_str()).cloned().unwrap_or_default());
        for handler in handlers {
            handler(&event, payload.clone());
        }
        if module == "BayCEF"
            && event == "onEngineEvent"
            && let (Some(topic), Some(json)) =
                (payload["topic"].as_str(), payload["payload"].as_str())
            && let Ok(value) = serde_json::from_str(json)
        {
            super::engine_event(topic.to_owned(), value);
        }
    });
}
/// UI services that cannot run on the windowless coordinator.
pub fn requires_window(module: &str, method: &str) -> bool {
    matches!(
        (module, method),
        (
            "BayShell",
            "confirm" | "prompt" | "showMenu" | "pickFiles" | "openTextFile" | "saveTextFile"
        ) | ("BaySharedFolders", "pick")
            | ("BayExtensions", "chooseFolder")
            | ("BayLocalFiles", "reconnect")
            | ("BayCEF", "exportPasswords")
            | ("BayApp", "checkForUpdates" | "installPendingUpdate")
    )
}

pub(crate) fn invoke(
    window: *mut ffi::Window,
    module: &str,
    method: &str,
    args: &Value,
    done: Reply,
) {
    if window.is_null() && requires_window(module, method) {
        debug_assert!(false, "{module}.{method} requires a window");
        done(Err("parent window required".into()));
        return;
    }
    let Some(host) = host() else {
        done(Err("host stopped".into()));
        return;
    };
    if !args.is_array() {
        done(Err("service arguments must be an array".into()));
        return;
    }
    let json = args.to_string();
    unsafe {
        host.service_invoke.unwrap()(
            host.host,
            window,
            ffi::Str::new(module),
            ffi::Str::new(method),
            ffi::Str::new(&json),
            replied,
            Box::into_raw(Box::new(done)).cast(),
        )
    };
}
pub(crate) unsafe extern "C" fn replied(context: *mut c_void, json: ffi::Str) {
    let callback = unsafe { Box::from_raw(context.cast::<Reply>()) };
    let result = decode(&unsafe { json.to_string() });
    // Callers either queue before touching entities, or use a private synchronous answer slot.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| callback(result)));
}
pub(crate) fn clear() {
    HANDLERS.with_borrow_mut(HashMap::clear);
}
