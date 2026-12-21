//! NNCore on macOS, through `bridge.mm` (include/bay_engine_mac.h). Everything here runs on the main thread, inside
//! Chromium's run loop.

use std::cell::RefCell;
use std::ffi::{CString, c_char, c_int, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::{self, NonNull};

// The host glue compiled into this crate calls these crates' C functions (bay_blocker_*, bay_lists_*, bay_plugins_*):
// naming them keeps them linked.
use bay_adblock as _;
use bay_lists as _;
use bay_plugins as _;

pub use crate::host::{AppEvent, HotKeyStatus, SystemState};
use crate::host::{decode_app_event, wipe};

mod ffi;
use ffi::{SinkSlot, StrReply, dispatch_sink, extern_or_stub, owned, text};

pub mod boosts;
pub mod capture;
pub mod easel_live;
pub mod extensions;
pub mod mac;
pub mod media;
pub mod prompts;
pub mod shell;
pub mod site;
pub mod swift;
pub mod system;
pub mod webkit;

type Launched = unsafe extern "C" fn(context: *mut c_void);
type VoidSuper = unsafe extern "C" fn(thunk: *mut c_void);
type BoolSuper = unsafe extern "C" fn(thunk: *mut c_void) -> bool;
type AppHandler = unsafe extern "C" fn(kind: *const c_char);
type EventHandler =
    unsafe extern "C" fn(context: *mut c_void, topic: *const c_char, json: *const c_char);

#[repr(C)]
struct HostedHooks {
    send_event: unsafe extern "C" fn(*mut c_void, *mut c_void, VoidSuper, *mut c_void),
    key_down: unsafe extern "C" fn(*mut c_void, *mut c_void, VoidSuper, *mut c_void),
    make_first_responder:
        unsafe extern "C" fn(*mut c_void, *mut c_void, BoolSuper, *mut c_void) -> bool,
    perform_key_equivalent:
        unsafe extern "C" fn(*mut c_void, *mut c_void, BoolSuper, *mut c_void) -> bool,
}

extern_or_stub! {
    fn bay_engine_run(argc: c_int, argv: *mut *mut c_char, launched: Launched, context: *mut c_void) -> c_int = {
        eprintln!("bay: built without the NNCore framework (packages/chromium/scripts/stage-framework.sh, then rebuild)");
        1
    };
    fn bay_engine_route_window(ns_window: *mut c_void, hooks: *const HostedHooks) -> bool;
    fn bay_engine_abi_version() -> c_int;
    fn bay_engine_service_call(name: *const c_char, profile: *const c_char, args: *const c_char, reply: StrReply, context: *mut c_void) =
        unsafe { reply(context, c"{\"error\":\"built without the engine\"}".as_ptr()) };
    fn bay_engine_set_event_handler(handler: Option<EventHandler>, context: *mut c_void);
    fn bay_engine_secret_call(name: *const c_char, profile: *const c_char, args: *const c_char, length: usize, reply: StrReply, context: *mut c_void) =
        unsafe { bay_engine_service_call(name, profile, args, reply, context) };
    fn bay_engine_data_directory() -> *mut c_char;
    fn bay_engine_uses_mock_keychain() -> bool = true;
    fn bay_engine_set_app_handler(handler: Option<AppHandler>);
    fn bay_engine_reply_terminate(quit: bool);
    fn bay_engine_system_state(memory: *mut u64, low_power: *mut bool, on_battery: *mut bool);
    fn bay_engine_terminate();
    fn bay_engine_little_bay_menu_bar(on: bool);
    fn bay_engine_little_bay_hot_key(key_code: c_int, modifiers: u32) -> c_int;
}

/// Runs Chromium on this thread (the process's main thread) and returns its exit code when the app quits.
/// `launched` runs once, inside Chromium's loop, when the engine is up and windows can be made.
pub fn run(args: impl IntoIterator<Item = String>, launched: impl FnOnce() + 'static) -> i32 {
    // Chromium reads argv for the process's life (its helpers relaunch with it): the strings are never freed.
    let mut argv: Vec<*mut c_char> = args
        .into_iter()
        .filter_map(|arg| CString::new(arg).ok())
        .map(CString::into_raw)
        .collect();
    let argc = argv.len() as c_int;
    argv.push(ptr::null_mut());
    let argv = Box::leak(argv.into_boxed_slice()).as_mut_ptr();
    let launched: Box<Box<dyn FnOnce()>> = Box::new(Box::new(launched));
    unsafe extern "C" fn trampoline(context: *mut c_void) {
        // SAFETY: `context` is the box `run` leaked, and the bridge calls this once.
        let launched = unsafe { Box::from_raw(context.cast::<Box<dyn FnOnce()>>()) };
        if catch_unwind(AssertUnwindSafe(launched)).is_err() {
            eprintln!("[bay-engine] the app's launch panicked");
        }
    }
    // SAFETY: argv is a null-terminated array of C strings that lives for the process; the context is a leaked box
    // the trampoline takes back.
    unsafe { bay_engine_run(argc, argv, trampoline, Box::into_raw(launched).cast()) }
}

/// Where a routed window's input goes first. `call_super` runs the window's own handling (at most once); not calling
/// it consumes the event.
pub trait HostedRoutes {
    fn send_event(
        &self,
        window: NonNull<c_void>,
        event: NonNull<c_void>,
        call_super: &mut dyn FnMut(),
    );
    fn key_down(
        &self,
        window: NonNull<c_void>,
        event: NonNull<c_void>,
        call_super: &mut dyn FnMut(),
    );
    fn make_first_responder(
        &self,
        window: NonNull<c_void>,
        responder: Option<NonNull<c_void>>,
        call_super: &mut dyn FnMut() -> bool,
    ) -> bool;
    fn perform_key_equivalent(
        &self,
        window: NonNull<c_void>,
        event: NonNull<c_void>,
        call_super: &mut dyn FnMut() -> bool,
    ) -> bool;
}

type AppSink = SinkSlot<dyn Fn(AppEvent)>;

thread_local! {
    static ROUTES: RefCell<Option<Box<dyn HostedRoutes>>> = const { RefCell::new(None) };
    static APP_SINK: AppSink = const { RefCell::new(None) };
    static SINK: RefCell<Option<bay_engine_api::Sink>> = const { RefCell::new(None) };
}

/// Routes the NSWindow's input through `routes` (the last routes given win; there is one UI).
pub fn route_ns_window(ns_window: NonNull<c_void>, routes: impl HostedRoutes + 'static) -> bool {
    // A window opened from an event's own handler finds the routes running (they're borrowed): they're the ones it
    // would set, so they stay.
    ROUTES.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            *slot = Some(Box::new(routes));
        }
    });
    let hooks = HostedHooks {
        send_event: send_event_hook,
        key_down: key_down_hook,
        make_first_responder: make_first_responder_hook,
        perform_key_equivalent: perform_key_equivalent_hook,
    };
    // SAFETY: main thread; the bridge copies the table.
    unsafe { bay_engine_route_window(ns_window.as_ptr(), &hooks) }
}

/// Runs `route` with the routes, or `fallback` when there are none, a route is already running (a nested event), or
/// the route panics.
fn with_routes<T>(route: impl FnOnce(&dyn HostedRoutes) -> T, fallback: impl FnOnce() -> T) -> T {
    let answer = ROUTES.with(|slot| {
        let routes = slot.try_borrow().ok()?;
        let routes = routes.as_deref()?;
        catch_unwind(AssertUnwindSafe(|| route(routes))).ok()
    });
    answer.unwrap_or_else(fallback)
}

macro_rules! event_hook {
    ($fn_name:ident, $method:ident, $super_ty:ty $(, $ret:ty)?) => {
        unsafe extern "C" fn $fn_name(
            window: *mut c_void,
            event: *mut c_void,
            call_super: $super_ty,
            thunk: *mut c_void,
        ) $(-> $ret)? {
            // SAFETY: the bridge passes its own thunk, valid for this call.
            let mut call = || unsafe { call_super(thunk) };
            match (NonNull::new(window), NonNull::new(event)) {
                (Some(window), Some(event)) => with_routes(
                    |routes| routes.$method(window, event, &mut call),
                    || unsafe { call_super(thunk) },
                ),
                _ => call(),
            }
        }
    };
}

event_hook!(send_event_hook, send_event, VoidSuper);
event_hook!(key_down_hook, key_down, VoidSuper);
event_hook!(
    perform_key_equivalent_hook,
    perform_key_equivalent,
    BoolSuper,
    bool
);

unsafe extern "C" fn make_first_responder_hook(
    window: *mut c_void,
    responder: *mut c_void,
    call_super: BoolSuper,
    thunk: *mut c_void,
) -> bool {
    // SAFETY: as send_event_hook.
    let mut call = || unsafe { call_super(thunk) };
    match NonNull::new(window) {
        Some(window) => with_routes(
            |routes| routes.make_first_responder(window, NonNull::new(responder), &mut call),
            || unsafe { call_super(thunk) },
        ),
        None => call(),
    }
}

unsafe extern "C" fn app_event(kind: *const c_char) {
    if let Some(event) = decode_app_event(&text(kind)) {
        dispatch_sink(&APP_SINK, |sink| sink(event));
    }
}

/// The app's events go to `handler` from now on. Once it's set, a quit waits for `reply_terminate`.
pub fn on_app_event(handler: impl Fn(AppEvent) + 'static) {
    APP_SINK.with_borrow_mut(|sink| *sink = Some(Box::new(handler)));
    // SAFETY: `app_event` reads the sink this thread keeps.
    unsafe { bay_engine_set_app_handler(Some(app_event)) };
}

/// Little Bay's menu bar button, shown or taken away.
pub fn set_little_bay_menu_bar(on: bool) {
    // SAFETY: main thread.
    unsafe { bay_engine_little_bay_menu_bar(on) }
}

/// Registers Little Bay's global shortcut (a Mac key code and its modifiers: "command", "option", "control",
/// "shift"), or takes it away (None).
pub fn set_little_bay_hot_key(shortcut: Option<(u16, &[String])>) -> HotKeyStatus {
    let (code, mods) = shortcut.map_or((-1, 0), |(code, modifiers)| {
        let bit = |name: &str, bit: u32| u32::from(modifiers.iter().any(|m| m == name)) * bit;
        (
            c_int::from(code),
            bit("command", 1) | bit("option", 2) | bit("control", 4) | bit("shift", 8),
        )
    });
    // SAFETY: main thread.
    match unsafe { bay_engine_little_bay_hot_key(code, mods) } {
        1 => HotKeyStatus::Ok,
        2 => HotKeyStatus::Taken,
        _ => HotKeyStatus::Off,
    }
}

/// The Mac's memory (bytes), and whether it's in Low Power Mode or on battery.
/// Kept as a tuple for existing callers; [`read_system_state`] returns named host values.
pub fn system_state() -> (u64, bool, bool) {
    read_system_state().into()
}

/// Reads the native memory and power facts for the app's lifecycle policy.
pub fn read_system_state() -> SystemState {
    let mut state = SystemState::default();
    // SAFETY: plain out-parameters, main thread.
    unsafe {
        bay_engine_system_state(
            &mut state.memory_bytes,
            &mut state.low_power,
            &mut state.on_battery,
        )
    };
    state
}

/// Quits: the app's quit flow (AppEvent::Quit) follows.
pub fn terminate() {
    // SAFETY: main thread.
    unsafe { bay_engine_terminate() }
}

/// The answer to a quit: true goes on quitting, false cancels it.
pub fn reply_terminate(quit: bool) {
    // SAFETY: main thread; AppKit takes the answer to the quit it asked about.
    unsafe { bay_engine_reply_terminate(quit) }
}

// MARK: Engine services

unsafe extern "C" fn service_replied(context: *mut c_void, json: *const c_char) {
    // SAFETY: `context` is the boxed reply `NativeEngine::send` leaked for this call, taken back exactly once.
    let reply = unsafe { Box::from_raw(context.cast::<bay_engine_api::Reply>()) };
    let answer = serde_json::from_str(&text(json))
        .unwrap_or_else(|_| serde_json::json!({ "error": "bad reply from the engine" }));
    let _ = catch_unwind(AssertUnwindSafe(move || reply(answer)));
}

unsafe extern "C" fn event_arrived(_: *mut c_void, topic: *const c_char, json: *const c_char) {
    let event = bay_engine_api::Event {
        topic: text(topic),
        payload: serde_json::from_str(&text(json)).unwrap_or(serde_json::Value::Null),
    };
    if let Some(sink) = SINK.with(|s| s.borrow().clone()) {
        let _ = catch_unwind(AssertUnwindSafe(|| sink(event)));
    }
}

/// The calls whose arguments hold cookies or card numbers.
const SECRET_CALLS: [&str; 2] = ["nn_cookies_import", "nn_autofill_import"];

/// Bay's own engine data folder, once the engine has started.
pub fn data_directory() -> Option<std::path::PathBuf> {
    // SAFETY: a malloc'd string (or null from the stand-in), freed once.
    owned(unsafe { bay_engine_data_directory() })
        .filter(|dir| !dir.is_empty())
        .map(Into::into)
}

/// Whether the engine seals its secrets with the stand-in Keychain item ("mock_password").
pub fn uses_mock_keychain() -> bool {
    // SAFETY: a plain C call with no arguments.
    unsafe { bay_engine_uses_mock_keychain() }
}

/// NNCore's services, through the host glue's bridge. Main thread only.
#[derive(Clone, Copy, Debug, Default)]
pub struct NativeEngine;

impl bay_engine_api::Engine for NativeEngine {
    fn abi_version(&self) -> i32 {
        // SAFETY: a plain C call with no arguments.
        unsafe { bay_engine_abi_version() }
    }

    fn send(&self, mut call: bay_engine_api::Call, reply: bay_engine_api::Reply) {
        // Cookies and card numbers: neither the bridge's copy nor these outlive the call.
        let secret = SECRET_CALLS.contains(&call.name.as_str());
        // JSON escapes a NUL in a string, so only the name and profile can hold one.
        let mut args = zeroize::Zeroizing::new(call.args.to_string().into_bytes());
        wipe(&mut call.args);
        let (Ok(name), Ok(profile)) = (CString::new(call.name), CString::new(call.profile)) else {
            return reply(serde_json::json!({ "error": "a call can't hold a NUL" }));
        };
        // The bridge wants the NUL inside the length.
        args.push(0);
        let context = Box::into_raw(Box::new(reply)).cast::<c_void>();
        // SAFETY: the strings outlive the call (the bridge copies them), and `context` goes back to `service_replied`.
        unsafe {
            if secret {
                bay_engine_secret_call(
                    name.as_ptr(),
                    profile.as_ptr(),
                    args.as_ptr().cast(),
                    args.len(),
                    service_replied,
                    context,
                )
            } else {
                bay_engine_service_call(
                    name.as_ptr(),
                    profile.as_ptr(),
                    args.as_ptr().cast(),
                    service_replied,
                    context,
                )
            }
        };
    }

    fn set_sink(&self, sink: bay_engine_api::Sink) {
        SINK.with(|s| *s.borrow_mut() = Some(sink));
        // SAFETY: `event_arrived` reads the sink this thread keeps; it needs no context.
        unsafe { bay_engine_set_event_handler(Some(event_arrived), ptr::null_mut()) };
    }
}
