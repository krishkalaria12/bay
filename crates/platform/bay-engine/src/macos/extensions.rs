//! Extensions (src/macos/extensions.mm), as packages/chromium/macos ExtensionsModule.swift and ChromeUIModule.swift give
//! them to the React Native app: NNCoreServices's calls and reports, the install prompt, a tab's action states and
//! side panel, an action run on a page, and a page view made as an extension's popup or side panel. Main thread only.

use std::cell::RefCell;
use std::ffi::{CStr, CString, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};

use super::shell::PageView;

type Handler = unsafe extern "C" fn(*const c_char, *const c_char);
type Done = unsafe extern "C" fn(*mut c_void, *const c_char);

#[cfg(not(bay_engine_stub))]
unsafe extern "C" {
    fn bay_extensions_set_handler(handler: Handler);
    fn bay_extensions_call(
        method: *const c_char,
        profile: *const c_char,
        args: *const c_char,
        context: *mut c_void,
        done: Done,
    );
    fn bay_extensions_inspect(path: *const c_char) -> *mut c_char;
    fn bay_extensions_choose_folder() -> *mut c_char;
    fn bay_extensions_resolve_prompt(request_id: *const c_char, accepted: bool);
    fn bay_extensions_action_states(browser_id: i32, ids: *const c_char) -> *mut c_char;
    fn bay_extensions_side_panel_url(browser_id: i32, extension_id: *const c_char) -> *mut c_char;
    fn bay_extensions_page_set_host(page: *mut c_void, kind: *const c_char);
    fn bay_extensions_page_execute_action(
        page: *mut c_void,
        extension_id: *const c_char,
    ) -> *mut c_char;
    fn free(pointer: *mut c_void);
}

#[cfg(bay_engine_stub)]
use stub::*;

/// Without the engine framework there are no extensions.
#[cfg(bay_engine_stub)]
mod stub {
    use std::ffi::{c_char, c_void};
    use std::ptr;

    pub(super) unsafe fn bay_extensions_set_handler(_: super::Handler) {}
    pub(super) unsafe fn bay_extensions_call(
        _: *const c_char,
        _: *const c_char,
        _: *const c_char,
        context: *mut c_void,
        done: super::Done,
    ) {
        // SAFETY: the context is the reply the caller boxed; answering takes it back.
        unsafe { done(context, ptr::null()) }
    }
    pub(super) unsafe fn bay_extensions_inspect(_: *const c_char) -> *mut c_char {
        ptr::null_mut()
    }
    pub(super) unsafe fn bay_extensions_resolve_prompt(_: *const c_char, _: bool) {}
    pub(super) unsafe fn bay_extensions_action_states(_: i32, _: *const c_char) -> *mut c_char {
        ptr::null_mut()
    }
    pub(super) unsafe fn bay_extensions_side_panel_url(_: i32, _: *const c_char) -> *mut c_char {
        ptr::null_mut()
    }
    pub(super) unsafe fn bay_extensions_page_set_host(_: *mut c_void, _: *const c_char) {}
    pub(super) unsafe fn bay_extensions_page_execute_action(
        _: *mut c_void,
        _: *const c_char,
    ) -> *mut c_char {
        ptr::null_mut()
    }
    pub(super) unsafe fn bay_extensions_choose_folder() -> *mut c_char {
        ptr::null_mut()
    }
    pub(super) unsafe fn free(_: *mut c_void) {}
}

type Sink = Box<dyn Fn(&str, &str)>;

thread_local! {
    static SINK: RefCell<Option<Sink>> = const { RefCell::new(None) };
}

fn c(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

fn text(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    // SAFETY: the bridge passes NUL-terminated UTF-8 valid for the call.
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

/// A string the bridge malloc'd, taken and freed.
fn owned(raw: *mut c_char) -> Option<String> {
    if raw.is_null() {
        return None;
    }
    let out = text(raw);
    // SAFETY: strdup'd by the bridge, freed once.
    unsafe { free(raw.cast()) };
    Some(out)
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

type Reply = Box<dyn FnOnce(Option<String>)>;

unsafe extern "C" fn reply(context: *mut c_void, json: *const c_char) {
    // SAFETY: the context `call` boxed, given back once.
    let done = unsafe { Box::from_raw(context as *mut Reply) };
    let answer = (!json.is_null()).then(|| text(json));
    let _ = catch_unwind(AssertUnwindSafe(move || done(answer)));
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
    let context = Box::into_raw(Box::new(Box::new(done) as Reply)) as *mut c_void;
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
