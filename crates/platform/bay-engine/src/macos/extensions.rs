//! Extensions (src/macos/extensions.mm), over packages/chromium/macos ExtensionsModule.swift and ChromeUIModule.swift:
//! NNCoreServices's calls and reports, the install prompt, a tab's action states and
//! side panel, an action run on a page, and a page view made as an extension's popup or side panel. Main thread only.

use std::cell::RefCell;
use std::ffi::{c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};

use super::shell::PageView;
use super::{StringDone as Done, c, into_string_callback, text};

type Handler = unsafe extern "C" fn(*const c_char, *const c_char);

ffi_stubs! {
    fn bay_extensions_set_handler(handler: Handler);
    fn bay_extensions_call(
        method: *const c_char,
        profile: *const c_char,
        args: *const c_char,
        context: *mut c_void,
        done: Done,
    ) => unsafe { done(context, std::ptr::null()) };
    fn bay_extensions_inspect(path: *const c_char) -> *mut c_char => std::ptr::null_mut();
    fn bay_extensions_choose_folder() -> *mut c_char => std::ptr::null_mut();
    fn bay_extensions_resolve_prompt(request_id: *const c_char, accepted: bool);
    fn bay_extensions_action_states(browser_id: i32, ids: *const c_char) -> *mut c_char
        => std::ptr::null_mut();
    fn bay_extensions_side_panel_url(browser_id: i32, extension_id: *const c_char) -> *mut c_char
        => std::ptr::null_mut();
    fn bay_extensions_page_set_host(page: *mut c_void, kind: *const c_char);
    fn bay_extensions_page_execute_action(
        page: *mut c_void,
        extension_id: *const c_char,
    ) -> *mut c_char => std::ptr::null_mut();
}

type Sink = Box<dyn Fn(&str, &str)>;

thread_local! {
    static SINK: RefCell<Option<Sink>> = const { RefCell::new(None) };
}

/// A string the bridge malloc'd, taken and freed.
fn owned(raw: *mut c_char) -> Option<String> {
    // SAFETY: strdup'd by the bridge, freed once.
    unsafe { super::owned(raw) }
}

unsafe extern "C" fn event(name: *const c_char, json: *const c_char) {
    report(&text(name), &text(json));
}

/// Tells the app's extension handler what the app itself changed (an extension the importer installed), as the
/// engine's own reports do.
pub fn report(name: &str, json: &str) {
    SINK.with(|sink| {
        if let Ok(sink) = sink.try_borrow()
            && let Some(sink) = sink.as_ref()
        {
            let _ = catch_unwind(AssertUnwindSafe(|| sink(name, json)));
        }
    });
}

/// The extensions' reports go to `handler` from now on: "changed", "tabs", "installPrompt" and "sidePanel", with
/// their JSON payloads.
pub fn on_event(handler: impl Fn(&str, &str) + 'static) {
    SINK.with_borrow_mut(|sink| *sink = Some(Box::new(handler)));
    // SAFETY: `event` reads the sink this thread keeps.
    unsafe { bay_extensions_set_handler(event) };
}

/// One of NNCoreServices's extension calls ("list", "install", "setEnabled", "uninstall", "reload", "configure",
/// "searchEngineList"); `done` gets the JSON answer ({error} on failure, None from the stand-in).
pub fn call(
    method: &str,
    profile: &str,
    args: &serde_json::Value,
    done: impl FnOnce(Option<String>) + 'static,
) {
    let (method, profile, args) = (c(method), c(profile), c(&args.to_string()));
    let (context, reply) = into_string_callback(done);
    // SAFETY: main thread; the strings outlive the call; `reply` takes the context back once.
    unsafe {
        bay_extensions_call(
            method.as_ptr(),
            profile.as_ptr(),
            args.as_ptr(),
            context,
            reply,
        )
    }
}

/// The extension folder selected in the native picker.
pub fn choose_folder() -> Option<String> {
    // SAFETY: the picker returns an owned string, on the main thread.
    owned(unsafe { bay_extensions_choose_folder() })
}

/// An unpacked extension's folder read as the install dialog shows it, as JSON.
pub fn inspect(path: &str) -> Option<String> {
    let path = c(path);
    // SAFETY: main thread; a malloc'd string or NULL comes back.
    owned(unsafe { bay_extensions_inspect(path.as_ptr()) })
}

/// The answer to the engine's install or permission question.
pub fn resolve_prompt(request_id: &str, accepted: bool) {
    let id = c(request_id);
    // SAFETY: main thread; read during the call.
    unsafe { bay_extensions_resolve_prompt(id.as_ptr(), accepted) }
}

/// The tab's action states for these extensions, as JSON `{id: ActionState}`.
pub fn action_states(browser_id: i64, ids: &[String]) -> Option<String> {
    let ids = c(&serde_json::to_string(ids).unwrap_or_default());
    // SAFETY: main thread; a malloc'd string or NULL comes back.
    owned(unsafe { bay_extensions_action_states(browser_id as i32, ids.as_ptr()) })
}

/// The page the extension's side panel shows for the tab.
pub fn side_panel_url(browser_id: i64, extension_id: &str) -> Option<String> {
    let id = c(extension_id);
    // SAFETY: main thread; a malloc'd string or NULL comes back.
    owned(unsafe { bay_extensions_side_panel_url(browser_id as i32, id.as_ptr()) })
        .filter(|url| !url.is_empty())
}

/// Makes a page view Chrome's extension popup ("popup") or side panel ("sidePanel"): before it's in a window.
pub fn set_host(page: &PageView, kind: &str) {
    let kind = c(kind);
    // SAFETY: a live view, main thread; read during the call.
    unsafe { bay_extensions_page_set_host(page.view().as_ptr(), kind.as_ptr()) }
}

/// Runs the extension's action on the page as a click on its button: "none", "popup", "sidePanel", or None
/// without a tab.
pub fn execute_action(page: &PageView, extension_id: &str) -> Option<String> {
    let id = c(extension_id);
    // SAFETY: a live view, main thread; a malloc'd string or NULL comes back.
    owned(unsafe { bay_extensions_page_execute_action(page.view().as_ptr(), id.as_ptr()) })
}
