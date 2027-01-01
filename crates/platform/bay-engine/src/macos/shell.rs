//! The app's windows and page views (src/macos/shell.mm): Chrome-hosted windows GPUI draws in, and NNCoreWebView
//! pages it places. Main thread except file icons. Their events come to one handler each; a handler mustn't call back into the
//! window or page that reported (an engine call can report synchronously), so the app queues what it hears.

use std::cell::RefCell;
use std::ffi::{CString, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::{self, NonNull};

use super::{c, text};
use crate::host::decode_window_event;
pub use crate::host::{
    FileAction, LoginItem, PageEvent, WindowEvent, WindowEventKind, WindowFrame, WindowSize,
};

type Done = unsafe extern "C" fn(*mut c_void, *const c_char);
type WindowHandler = unsafe extern "C" fn(*const c_char, *const c_char, f64, f64, f64, f64);
type PageHandler = unsafe extern "C" fn(u64, *const c_char, *const c_char);

#[cfg(not(bay_engine_stub))]
unsafe extern "C" {
    fn bay_shell_set_window_handler(handler: Option<WindowHandler>);
    fn bay_shell_choose_files() -> *mut c_char;
    fn bay_shell_choose_folder() -> *mut c_char;
    fn bay_shell_engine_info() -> *mut c_char;
    fn bay_shell_components(context: *mut c_void, done: Done);
    fn bay_shell_is_default_browser() -> bool;
    fn bay_shell_set_default_browser(context: *mut c_void, done: Done);
    fn bay_shell_login_item_status() -> i32;
    fn bay_shell_set_login_item(enabled: bool) -> bool;
    fn bay_shell_confirm_destructive(
        title: *const c_char,
        message: *const c_char,
        confirm: *const c_char,
    ) -> bool;
    fn bay_shell_prompt(
        title: *const c_char,
        message: *const c_char,
        placeholder: *const c_char,
        confirm: *const c_char,
    ) -> *mut c_char;
    fn bay_shell_file_action(action: *const c_char, path: *const c_char) -> bool;
    fn bay_shell_clear_browsing_data(
        profile: *const c_char,
        types: *const c_char,
        since_ms: f64,
        context: *mut c_void,
        done: Done,
    );
    fn bay_shell_ordinary_file(path: *const c_char) -> bool;
    fn bay_shell_file_icon(
        path: *const c_char,
        size: f64,
        by_type: bool,
        length: *mut usize,
    ) -> *mut u8;
    fn bay_shell_about_panel();
    fn bay_shell_info_string(key: *const c_char) -> *mut c_char;
    fn bay_shell_confirm(
        title: *const c_char,
        message: *const c_char,
        confirm: *const c_char,
        suppression: *const c_char,
        suppressed: *mut bool,
    ) -> bool;
    fn bay_shell_window_make(
        id: *const c_char,
        profile: *const c_char,
        incognito: bool,
        small: bool,
    ) -> *mut c_void;
    fn bay_shell_window_root(window: *mut c_void) -> *mut c_void;
    fn bay_shell_window_place(
        window: *mut c_void,
        has_frame: bool,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        small: bool,
        small_width: f64,
        small_height: f64,
    );
    fn bay_shell_window_show(window: *mut c_void, focus: bool);
    fn bay_shell_window_grow_picture(
        window: *mut c_void,
        from: *const f64,
        bytes: *const u8,
        length: usize,
    ) -> bool;
    fn bay_shell_window_focus(window: *mut c_void);
    fn bay_shell_window_set_title(window: *mut c_void, title: *const c_char);
    fn bay_shell_window_set_profile(
        window: *mut c_void,
        profile: *const c_char,
        neighbours: *const *const c_char,
        count: i32,
    );
    fn bay_shell_window_set_lights_center(window: *mut c_void, has_center: bool, x: f64, y: f64);
    fn bay_shell_window_simulate_swipe(window: *mut c_void, x: f64, y: f64, steps: *const c_char);
    fn bay_shell_window_simulate_mouse(window: *mut c_void, steps: *const c_char);
    fn bay_shell_window_simulate_keys(window: *mut c_void, steps: *const c_char);
    fn bay_shell_simulated_keys() -> *mut c_char;
    fn bay_shell_menu_keys() -> *mut c_char;
    fn bay_shell_window_set_alpha(window: *mut c_void, alpha: f64);
    fn bay_shell_window_frame(window: *mut c_void, out: *mut f64);
    fn bay_shell_window_set_lights_mode(
        window: *mut c_void,
        mode: i32,
        r: f64,
        g: f64,
        b: f64,
        a: f64,
        opacity: f64,
    );
    fn bay_shell_window_is_fullscreen(window: *mut c_void) -> bool;
    fn bay_shell_window_toggle_fullscreen(window: *mut c_void);
    fn bay_shell_window_close(window: *mut c_void);
    fn bay_shell_window_toggle_on_top(window: *mut c_void) -> bool;
    fn bay_shell_window_on_top(window: *mut c_void) -> bool;
    fn bay_shell_set_appearance(mode: *const c_char);
    fn bay_shell_haptic(pattern: *const c_char);

    fn bay_shell_set_page_handler(handler: Option<PageHandler>);
    fn bay_shell_page_new(
        token: u64,
        webkit: bool,
        profile: *const c_char,
        url: *const c_char,
        adopt_id: *const c_char,
        transfer_key: *const c_char,
        peek_links: bool,
    ) -> *mut c_void;
    fn bay_shell_page_set_swipe(page: *mut c_void, back: bool, forward: bool, vertical: bool);
    fn bay_shell_page_prepare_embed(page: *mut c_void);
    fn bay_shell_page_set_visible(page: *mut c_void, visible: bool);
    fn bay_shell_page_set_warm(page: *mut c_void, warm: bool);
    fn bay_shell_page_set_peek_links(page: *mut c_void, peek_links: bool);
    fn bay_shell_page_set_muted(page: *mut c_void, muted: bool);
    fn bay_shell_page_load(page: *mut c_void, url: *const c_char, user_initiated: bool);
    fn bay_shell_page_command(page: *mut c_void, command: *const c_char);
    fn bay_shell_page_zoom(page: *mut c_void, direction: i32);
    fn bay_shell_page_find(page: *mut c_void, text: *const c_char, forward: bool, find_next: bool);
    fn bay_shell_page_stop_finding(page: *mut c_void, clear_selection: bool);
    fn bay_shell_page_go_to_offset(page: *mut c_void, offset: i32);
    fn bay_shell_page_run_command(page: *mut c_void, name: *const c_char);
    fn bay_shell_page_dev_tools(page: *mut c_void, panel: *const c_char);
    fn bay_shell_page_set_zoom(page: *mut c_void, factor: f64);
    fn bay_shell_page_resolve_unresponsive(page: *mut c_void, terminate: bool);
    fn bay_shell_page_set_frozen(page: *mut c_void, frozen: bool);
    fn bay_shell_page_discard(page: *mut c_void, unload: bool);
    fn bay_shell_page_is_discarded(page: *mut c_void) -> bool;
    fn bay_shell_page_evaluate(
        page: *mut c_void,
        code: *const c_char,
        context: *mut c_void,
        done: Done,
    );
    fn bay_shell_page_history(page: *mut c_void, context: *mut c_void, done: Done);
    fn bay_shell_page_security_info(page: *mut c_void, context: *mut c_void, done: Done);
    fn bay_shell_page_clear_site_data(page: *mut c_void, context: *mut c_void, done: Done);
    fn bay_shell_page_clear_site_cache(page: *mut c_void, context: *mut c_void, done: Done);
    fn bay_shell_page_capture_picture(
        page: *mut c_void,
        scale: f64,
        context: *mut c_void,
        done: Done,
    );
    fn bay_shell_fetch(url: *const c_char, context: *mut c_void, done: Done);
    fn bay_shell_request(json: *const c_char, context: *mut c_void, done: Done);
    fn bay_shell_request_cancellable(json: *const c_char, context: *mut c_void, done: Done) -> u64;
    fn bay_shell_cancel_request(token: u64);
    fn bay_shell_allow_blocked_page(
        host: *const c_char,
        allowed: bool,
        remember: bool,
        context: *mut c_void,
        done: Done,
    );
    fn bay_shell_content_blocker(
        command: *const c_char,
        args: *const c_char,
        context: *mut c_void,
        done: Done,
    );
    fn bay_shell_export_passwords(profile: *const c_char, context: *mut c_void, done: Done);
    fn bay_shell_page_prepare_transfer(key: *const c_char);
    fn bay_shell_page_release_transfer(key: *const c_char);
    fn bay_shell_release(object: *mut c_void);
}

#[cfg(bay_engine_stub)]
use stub::*;

/// Without the engine framework nothing opens (src/macos/mod.rs's stub says so at launch).
#[cfg(bay_engine_stub)]
#[allow(clippy::too_many_arguments)]
mod stub {
    use super::{PageHandler, WindowHandler};
    use std::ffi::{c_char, c_void};
    use std::ptr;

    pub(super) unsafe fn bay_shell_set_window_handler(_: Option<WindowHandler>) {}
    pub(super) unsafe fn bay_shell_about_panel() {}
    pub(super) unsafe fn bay_shell_info_string(_: *const c_char) -> *mut c_char {
        ptr::null_mut()
    }
    pub(super) unsafe fn bay_shell_choose_files() -> *mut c_char {
        ptr::null_mut()
    }
    pub(super) unsafe fn bay_shell_choose_folder() -> *mut c_char {
        ptr::null_mut()
    }
    pub(super) unsafe fn bay_shell_engine_info() -> *mut c_char {
        ptr::null_mut()
    }
    pub(super) unsafe fn bay_shell_components(context: *mut c_void, done: super::Done) {
        // SAFETY: the context is the reply the caller boxed; answering takes it back.
        unsafe { done(context, ptr::null()) }
    }
    pub(super) unsafe fn bay_shell_is_default_browser() -> bool {
        false
    }
    pub(super) unsafe fn bay_shell_set_default_browser(context: *mut c_void, done: super::Done) {
        // SAFETY: the context is the reply the caller boxed; answering takes it back.
        unsafe { done(context, ptr::null()) }
    }
    pub(super) unsafe fn bay_shell_login_item_status() -> i32 {
        3
    }
    pub(super) unsafe fn bay_shell_set_login_item(_: bool) -> bool {
        false
    }
    pub(super) unsafe fn bay_shell_confirm_destructive(
        _: *const c_char,
        _: *const c_char,
        _: *const c_char,
    ) -> bool {
        false
    }
    pub(super) unsafe fn bay_shell_prompt(
        _: *const c_char,
        _: *const c_char,
        _: *const c_char,
        _: *const c_char,
    ) -> *mut c_char {
        ptr::null_mut()
    }
    pub(super) unsafe fn bay_shell_file_action(_: *const c_char, _: *const c_char) -> bool {
        false
    }
    pub(super) unsafe fn bay_shell_clear_browsing_data(
        _: *const c_char,
        _: *const c_char,
        _: f64,
        context: *mut c_void,
        done: super::Done,
    ) {
        // SAFETY: the context is the reply the caller boxed; answering takes it back.
        unsafe { done(context, ptr::null()) }
    }
    pub(super) unsafe fn bay_shell_ordinary_file(_: *const c_char) -> bool {
        false
    }
    pub(super) unsafe fn bay_shell_file_icon(
        _: *const c_char,
        _: f64,
        _: bool,
        _: *mut usize,
    ) -> *mut u8 {
        ptr::null_mut()
    }
    pub(super) unsafe fn bay_shell_confirm(
        _: *const c_char,
        _: *const c_char,
        _: *const c_char,
        _: *const c_char,
        _: *mut bool,
    ) -> bool {
        true
    }
    pub(super) unsafe fn bay_shell_window_make(
        _: *const c_char,
        _: *const c_char,
        _: bool,
        _: bool,
    ) -> *mut c_void {
        ptr::null_mut()
    }
    pub(super) unsafe fn bay_shell_window_root(_: *mut c_void) -> *mut c_void {
        ptr::null_mut()
    }
    pub(super) unsafe fn bay_shell_window_place(
        _: *mut c_void,
        _: bool,
        _: f64,
        _: f64,
        _: f64,
        _: f64,
        _: bool,
        _: f64,
        _: f64,
    ) {
    }
    pub(super) unsafe fn bay_shell_window_show(_: *mut c_void, _: bool) {}
    pub(super) unsafe fn bay_shell_window_grow_picture(
        _: *mut c_void,
        _: *const f64,
        _: *const u8,
        _: usize,
    ) -> bool {
        false
    }
    pub(super) unsafe fn bay_shell_window_focus(_: *mut c_void) {}
    pub(super) unsafe fn bay_shell_window_set_title(_: *mut c_void, _: *const c_char) {}
    pub(super) unsafe fn bay_shell_window_set_profile(
        _: *mut c_void,
        _: *const c_char,
        _: *const *const c_char,
        _: i32,
    ) {
    }
    pub(super) unsafe fn bay_shell_window_set_lights_center(
        _: *mut c_void,
        _: bool,
        _: f64,
        _: f64,
    ) {
    }
    pub(super) unsafe fn bay_shell_window_simulate_swipe(
        _: *mut c_void,
        _: f64,
        _: f64,
        _: *const c_char,
    ) {
    }
    pub(super) unsafe fn bay_shell_window_simulate_mouse(_: *mut c_void, _: *const c_char) {}
    pub(super) unsafe fn bay_shell_window_simulate_keys(_: *mut c_void, _: *const c_char) {}
    pub(super) unsafe fn bay_shell_simulated_keys() -> *mut c_char {
        std::ptr::null_mut()
    }
    pub(super) unsafe fn bay_shell_menu_keys() -> *mut c_char {
        std::ptr::null_mut()
    }
    pub(super) unsafe fn bay_shell_window_set_alpha(_: *mut c_void, _: f64) {}
    pub(super) unsafe fn bay_shell_window_frame(_: *mut c_void, _: *mut f64) {}
    pub(super) unsafe fn bay_shell_window_set_lights_mode(
        _: *mut c_void,
        _: i32,
        _: f64,
        _: f64,
        _: f64,
        _: f64,
        _: f64,
    ) {
    }
    pub(super) unsafe fn bay_shell_window_is_fullscreen(_: *mut c_void) -> bool {
        false
    }
    pub(super) unsafe fn bay_shell_window_toggle_fullscreen(_: *mut c_void) {}
    pub(super) unsafe fn bay_shell_window_close(_: *mut c_void) {}
    pub(super) unsafe fn bay_shell_window_toggle_on_top(_: *mut c_void) -> bool {
        false
    }
    pub(super) unsafe fn bay_shell_window_on_top(_: *mut c_void) -> bool {
        false
    }
    pub(super) unsafe fn bay_shell_set_appearance(_: *const c_char) {}
    pub(super) unsafe fn bay_shell_haptic(_: *const c_char) {}
    pub(super) unsafe fn bay_shell_set_page_handler(_: Option<PageHandler>) {}
    pub(super) unsafe fn bay_shell_page_new(
        _: u64,
        _: bool,
        _: *const c_char,
        _: *const c_char,
        _: *const c_char,
        _: *const c_char,
        _: bool,
    ) -> *mut c_void {
        ptr::null_mut()
    }
    pub(super) unsafe fn bay_shell_page_set_swipe(_: *mut c_void, _: bool, _: bool, _: bool) {}
    pub(super) unsafe fn bay_shell_page_prepare_embed(_: *mut c_void) {}
    pub(super) unsafe fn bay_shell_page_set_visible(_: *mut c_void, _: bool) {}
    pub(super) unsafe fn bay_shell_page_set_warm(_: *mut c_void, _: bool) {}
    pub(super) unsafe fn bay_shell_page_set_peek_links(_: *mut c_void, _: bool) {}
    pub(super) unsafe fn bay_shell_page_set_muted(_: *mut c_void, _: bool) {}
    pub(super) unsafe fn bay_shell_page_load(_: *mut c_void, _: *const c_char, _: bool) {}
    pub(super) unsafe fn bay_shell_page_command(_: *mut c_void, _: *const c_char) {}
    pub(super) unsafe fn bay_shell_page_zoom(_: *mut c_void, _: i32) {}
    pub(super) unsafe fn bay_shell_page_find(_: *mut c_void, _: *const c_char, _: bool, _: bool) {}
    pub(super) unsafe fn bay_shell_page_stop_finding(_: *mut c_void, _: bool) {}
    pub(super) unsafe fn bay_shell_page_go_to_offset(_: *mut c_void, _: i32) {}
    pub(super) unsafe fn bay_shell_page_run_command(_: *mut c_void, _: *const c_char) {}
    pub(super) unsafe fn bay_shell_page_dev_tools(_: *mut c_void, _: *const c_char) {}
    pub(super) unsafe fn bay_shell_page_set_zoom(_: *mut c_void, _: f64) {}
    pub(super) unsafe fn bay_shell_page_resolve_unresponsive(_: *mut c_void, _: bool) {}
    pub(super) unsafe fn bay_shell_page_set_frozen(_: *mut c_void, _: bool) {}
    pub(super) unsafe fn bay_shell_page_discard(_: *mut c_void, _: bool) {}
    pub(super) unsafe fn bay_shell_page_is_discarded(_: *mut c_void) -> bool {
        false
    }
    pub(super) unsafe fn bay_shell_page_evaluate(
        _: *mut c_void,
        _: *const c_char,
        context: *mut c_void,
        done: super::Done,
    ) {
        // SAFETY: the context `done` takes back, answered as a failure.
        unsafe { done(context, std::ptr::null()) }
    }
    pub(super) unsafe fn bay_shell_page_capture_picture(
        _: *mut c_void,
        _: f64,
        context: *mut c_void,
        done: super::Done,
    ) {
        // SAFETY: as evaluate.
        unsafe { done(context, std::ptr::null()) }
    }
    pub(super) unsafe fn bay_shell_page_security_info(
        _: *mut c_void,
        context: *mut c_void,
        done: super::Done,
    ) {
        // SAFETY: as evaluate.
        unsafe { done(context, std::ptr::null()) }
    }
    pub(super) unsafe fn bay_shell_page_clear_site_data(
        _: *mut c_void,
        context: *mut c_void,
        done: super::Done,
    ) {
        // SAFETY: as evaluate.
        unsafe { done(context, std::ptr::null()) }
    }
    pub(super) unsafe fn bay_shell_page_clear_site_cache(
        _: *mut c_void,
        context: *mut c_void,
        done: super::Done,
    ) {
        // SAFETY: as evaluate.
        unsafe { done(context, std::ptr::null()) }
    }
    pub(super) unsafe fn bay_shell_page_history(
        _: *mut c_void,
        context: *mut c_void,
        done: super::Done,
    ) {
        // SAFETY: as evaluate.
        unsafe { done(context, std::ptr::null()) }
    }
    pub(super) unsafe fn bay_shell_fetch(
        _: *const c_char,
        context: *mut c_void,
        done: super::Done,
    ) {
        // SAFETY: as evaluate.
        unsafe { done(context, std::ptr::null()) }
    }
    pub(super) unsafe fn bay_shell_request(
        _: *const c_char,
        context: *mut c_void,
        done: super::Done,
    ) {
        // SAFETY: as evaluate.
        unsafe { done(context, std::ptr::null()) }
    }
    pub(super) unsafe fn bay_shell_request_cancellable(
        _: *const c_char,
        context: *mut c_void,
        done: super::Done,
    ) -> u64 {
        // SAFETY: as evaluate.
        unsafe { done(context, std::ptr::null()) };
        0
    }
    pub(super) unsafe fn bay_shell_cancel_request(_: u64) {}
    pub(super) unsafe fn bay_shell_allow_blocked_page(
        _: *const c_char,
        _: bool,
        _: bool,
        context: *mut c_void,
        done: super::Done,
    ) {
        // SAFETY: as evaluate.
        unsafe { done(context, std::ptr::null()) }
    }
    pub(super) unsafe fn bay_shell_content_blocker(
        _: *const c_char,
        _: *const c_char,
        context: *mut c_void,
        done: super::Done,
    ) {
        // SAFETY: as evaluate.
        unsafe { done(context, std::ptr::null()) }
    }
    pub(super) unsafe fn bay_shell_export_passwords(
        _: *const c_char,
        context: *mut c_void,
        done: super::Done,
    ) {
        // SAFETY: as evaluate.
        unsafe { done(context, std::ptr::null()) }
    }
    pub(super) unsafe fn bay_shell_page_prepare_transfer(_: *const c_char) {}
    pub(super) unsafe fn bay_shell_page_release_transfer(_: *const c_char) {}
    pub(super) unsafe fn bay_shell_release(_: *mut c_void) {}
}

// MARK: Windows

/// Where the traffic lights show (Windows.swift's modes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LightsMode {
    Shown = 0,
    /// Only while the pointer is over the window's top.
    Hover = 1,
    Hidden = 2,
}

type WindowSink = Box<dyn Fn(WindowEvent)>;
type PageSink = Box<dyn Fn(u64, &str, &str)>;

thread_local! {
    static WINDOW_SINK: RefCell<Option<WindowSink>> = const { RefCell::new(None) };
    static PAGE_SINK: RefCell<Option<PageSink>> = const { RefCell::new(None) };
}

unsafe extern "C" fn window_event(
    id: *const c_char,
    kind: *const c_char,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
) {
    let Some(event) = decode_window_event(text(id), &text(kind), [x, y, w, h]) else {
        return;
    };
    WINDOW_SINK.with(|sink| {
        if let Ok(sink) = sink.try_borrow()
            && let Some(sink) = sink.as_ref()
        {
            let _ = catch_unwind(AssertUnwindSafe(|| sink(event)));
        }
    });
}

/// Asks a question with a confirming answer and Cancel; `suppression` adds "Don't ask me again". (confirmed, suppressed)
pub fn confirm(
    title: &str,
    message: &str,
    confirm: &str,
    suppression: Option<&str>,
) -> (bool, bool) {
    let (title, message, confirm) = (c(title), c(message), c(confirm));
    let suppression = suppression.map(c);
    let mut suppressed = false;
    let pointer = suppression.as_ref().map_or(ptr::null(), |s| s.as_ptr());
    // SAFETY: main thread; the strings outlive the call.
    let ok = unsafe {
        bay_shell_confirm(
            title.as_ptr(),
            message.as_ptr(),
            confirm.as_ptr(),
            pointer,
            &mut suppressed,
        )
    };
    (ok, suppressed)
}

/// The app's About panel.
pub fn about_panel() {
    // SAFETY: main thread.
    unsafe { bay_shell_about_panel() }
}

/// A string the app's Info.plist holds under `key`.
pub fn info_string(key: &str) -> Option<String> {
    let key = c(key);
    // SAFETY: main thread; a strdup'd string or null comes back, freed here.
    let raw = unsafe { bay_shell_info_string(key.as_ptr()) };
    if raw.is_null() {
        return None;
    }
    let value = text(raw);
    // SAFETY: the string bay_shell_info_string allocated with strdup.
    unsafe { libc_free(raw.cast()) };
    Some(value)
}

/// Development: what took each key press the last `simulate_keys` sent, once they've all run (JSON; "null" before).
pub fn simulated_keys() -> String {
    // SAFETY: main thread; a strdup'd string or null comes back, freed here.
    let raw = unsafe { bay_shell_simulated_keys() };
    if raw.is_null() {
        return "null".to_owned();
    }
    let value = text(raw);
    // SAFETY: the string bay_shell_simulated_keys allocated with strdup.
    unsafe { libc_free(raw.cast()) };
    value
}

/// Development: the main menu's items with key equivalents (JSON; "null" without the engine).
pub fn menu_keys() -> String {
    // SAFETY: main thread; a strdup'd string or null comes back, freed here.
    let raw = unsafe { bay_shell_menu_keys() };
    if raw.is_null() {
        return "null".to_owned();
    }
    let value = text(raw);
    // SAFETY: the string bay_shell_menu_keys allocated with strdup.
    unsafe { libc_free(raw.cast()) };
    value
}

/// The engine's facts (its Chromium version, …), as NNCoreHost reports them.
pub fn engine_info() -> Option<serde_json::Value> {
    // SAFETY: main thread; a malloc'd string or null comes back, freed here.
    let raw = unsafe { bay_shell_engine_info() };
    if raw.is_null() {
        return None;
    }
    let json = text(raw);
    // SAFETY: the string bay_shell_engine_info allocated with strdup.
    unsafe { libc_free(raw.cast()) };
    serde_json::from_str(&json).ok()
}

/// The engine's components (Widevine, …), each `{id, name, version}`; `done` gets them, or None.
pub fn components(done: impl FnOnce(Option<serde_json::Value>) + 'static) {
    let done: Reply = Box::new(move |json| done(json.and_then(|j| serde_json::from_str(&j).ok())));
    let context = Box::into_raw(Box::new(done)) as *mut c_void;
    // SAFETY: main thread; `reply` takes the context back once.
    unsafe { bay_shell_components(context, reply) }
}

/// A content blocker command from Settings (NNCoreContentBlocker: "state", "setEnabled", "setList", "setAllowed",
/// "isAllowed", "setPageAllowed", "addList", "removeList", "userFilters", "setUserFilters"); `done` gets its JSON answer, with
/// "error" when it failed.
pub fn content_blocker(
    command: &str,
    args: serde_json::Value,
    done: impl FnOnce(serde_json::Value) + 'static,
) {
    let (command, args) = (c(command), c(&args.to_string()));
    let done: Reply = Box::new(move |json| {
        done(
            json.and_then(|j| serde_json::from_str(&j).ok())
                .unwrap_or_else(|| serde_json::json!({ "error": "no engine" })),
        )
    });
    let context = Box::into_raw(Box::new(done)) as *mut c_void;
    // SAFETY: main thread; the strings live through the call; `reply` takes the context back once.
    unsafe { bay_shell_content_blocker(command.as_ptr(), args.as_ptr(), context, reply) }
}

/// Export Passwords for a profile: a save panel, Touch ID, then Chrome's CSV; `done` gets `{status, path?}`.
pub fn export_passwords(profile: &str, done: impl FnOnce(serde_json::Value) + 'static) {
    let profile = c(profile);
    let done: Reply = Box::new(move |json| {
        done(
            json.and_then(|j| serde_json::from_str(&j).ok())
                .unwrap_or_else(|| serde_json::json!({ "status": "writeFailed" })),
        )
    });
    let context = Box::into_raw(Box::new(done)) as *mut c_void;
    // SAFETY: main thread; the string lives through the call; `reply` takes the context back once.
    unsafe { bay_shell_export_passwords(profile.as_ptr(), context, reply) }
}

/// Whether this app opens web links.
pub fn is_default_browser() -> bool {
    // SAFETY: main thread.
    unsafe { bay_shell_is_default_browser() }
}

/// Asks macOS to make this app the browser (macOS asks the person); `done` hears whether it is now.
pub fn set_default_browser(done: impl FnOnce(bool) + 'static) {
    let done: Reply = Box::new(move |answer| done(answer.as_deref() == Some("1")));
    let context = Box::into_raw(Box::new(done)) as *mut c_void;
    // SAFETY: main thread; `reply` takes the context back once.
    unsafe { bay_shell_set_default_browser(context, reply) }
}

pub fn login_item() -> LoginItem {
    // SAFETY: main thread.
    match unsafe { bay_shell_login_item_status() } {
        1 => LoginItem::On,
        2 => LoginItem::NeedsApproval,
        3 => LoginItem::NotFound,
        _ => LoginItem::Off,
    }
}

/// Opens the app at login, or stops; whether it worked.
pub fn set_login_item(enabled: bool) -> bool {
    // SAFETY: main thread.
    unsafe { bay_shell_set_login_item(enabled) }
}

/// Asks before something that can't be undone; the confirming button is marked destructive. Whether it was chosen.
pub fn confirm_destructive(title: &str, message: &str, confirm: &str) -> bool {
    let (title, message, confirm) = (c(title), c(message), c(confirm));
    // SAFETY: main thread; the strings outlive the call.
    unsafe { bay_shell_confirm_destructive(title.as_ptr(), message.as_ptr(), confirm.as_ptr()) }
}

/// Asks for a line of text (a name for a new folder): what was typed, or None when cancelled or left empty.
pub fn prompt(title: &str, message: &str, placeholder: &str, confirm: &str) -> Option<String> {
    let (title, message, placeholder, confirm) = (c(title), c(message), c(placeholder), c(confirm));
    // SAFETY: main thread; a malloc'd string or null comes back, freed here.
    let raw = unsafe {
        bay_shell_prompt(
            title.as_ptr(),
            message.as_ptr(),
            placeholder.as_ptr(),
            confirm.as_ptr(),
        )
    };
    if raw.is_null() {
        return None;
    }
    let value = text(raw);
    // SAFETY: the string bay_shell_prompt allocated with strdup.
    unsafe { libc_free(raw.cast()) };
    Some(value)
}

/// Keep in a Shared Folder…'s folder picker: the chosen folder's path, or None when cancelled.
pub fn choose_folder() -> Option<String> {
    // SAFETY: main thread; a strdup'd string or null comes back, freed here.
    let raw = unsafe { bay_shell_choose_folder() };
    if raw.is_null() {
        return None;
    }
    let path = text(raw);
    // SAFETY: the string bay_shell_choose_folder allocated with strdup.
    unsafe { libc_free(raw.cast()) };
    Some(path)
}

pub fn choose_files() -> Vec<String> {
    // SAFETY: main thread; a malloc'd string or null comes back, freed here.
    let raw = unsafe { bay_shell_choose_files() };
    if raw.is_null() {
        return Vec::new();
    }
    let json = text(raw);
    // SAFETY: the string bay_shell_choose_files allocated with strdup.
    unsafe { libc_free(raw.cast()) };
    serde_json::from_str(&json).unwrap_or_default()
}

/// Does it to the file at `path`; whether it was done (for `Exists`, whether the file is there).
pub fn file_action(action: FileAction, path: &str) -> bool {
    let name = action.host_name();
    let (name, path) = (c(name), c(path));
    // SAFETY: main thread; the strings outlive the call.
    unsafe { bay_shell_file_action(name.as_ptr(), path.as_ptr()) }
}

/// Whether Finder's icon can be shared by extension. May block on filesystem metadata.
pub fn ordinary_file(path: &str) -> bool {
    // SAFETY: reads the path only during the call.
    unsafe { bay_shell_ordinary_file(c(path).as_ptr()) }
}

/// The Finder's icon for the file (or its kind) as PNG bytes, drawn for `size` points.
pub fn file_icon(path: &str, size: f64) -> Option<Vec<u8>> {
    finder_icon(path, size, false)
}

pub fn finder_icon(path: &str, size: f64, by_type: bool) -> Option<Vec<u8>> {
    let path = c(path);
    let mut length = 0usize;
    // SAFETY: drawing uses a thread-local context. Copy and free the returned malloc buffer here.
    unsafe {
        let raw = bay_shell_file_icon(path.as_ptr(), size, by_type, &mut length);
        if raw.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(raw, length).to_vec();
        libc_free(raw.cast());
        Some(bytes)
    }
}

unsafe extern "C" {
    #[link_name = "free"]
    fn libc_free(pointer: *mut c_void);
}

/// Every window's events go to `handler` from now on.
pub fn on_window_event(handler: impl Fn(WindowEvent) + 'static) {
    WINDOW_SINK.with_borrow_mut(|sink| *sink = Some(Box::new(handler)));
    // SAFETY: `window_event` reads the sink this thread keeps.
    unsafe { bay_shell_set_window_handler(Some(window_event)) };
}

/// A Chrome-hosted window (packages/chromium/macos NNChromeWindowHost) with the root view GPUI draws in.
pub struct ChromeWindow(NonNull<c_void>);

impl ChromeWindow {
    /// A window for the store's window `id`, showing `profile`'s pages. Not on screen until `show`.
    pub fn make(id: &str, profile: &str, incognito: bool, small: bool) -> Option<Self> {
        let (id, profile) = (c(id), c(profile));
        // SAFETY: main thread; the bridge returns a retained window or null.
        NonNull::new(unsafe {
            bay_shell_window_make(id.as_ptr(), profile.as_ptr(), incognito, small)
        })
        .map(Self)
    }

    /// The NSWindow.
    pub fn ns_window(&self) -> NonNull<c_void> {
        self.0
    }

    /// The root view GPUI draws in: it fills the window, over Chrome's own views.
    pub fn root_view(&self) -> Option<NonNull<c_void>> {
        // SAFETY: a live window this side made.
        NonNull::new(unsafe { bay_shell_window_root(self.0.as_ptr()) })
    }

    /// At `frame` (AppKit's), else cascaded from the frontmost main window; Little Bay centred at `small`'s size.
    pub fn place(&self, frame: Option<WindowFrame>, small: Option<Option<WindowSize>>) {
        let [x, y, w, h] = frame.unwrap_or_default();
        let [sw, sh] = small.flatten().unwrap_or_default();
        // SAFETY: a live window, main thread.
        unsafe {
            bay_shell_window_place(
                self.0.as_ptr(),
                frame.is_some(),
                x,
                y,
                w,
                h,
                small.is_some(),
                sw,
                sh,
            )
        }
    }

    /// On screen, and key when `focus`; otherwise behind the key window. Its events start.
    pub fn show(&self, focus: bool) {
        // SAFETY: a live window, main thread.
        unsafe { bay_shell_window_show(self.0.as_ptr(), focus) }
    }

    /// Grows a temporary picture over this window, then reveals it at its unchanged frame.
    pub fn grow_picture(&self, from: WindowFrame, png: &[u8]) -> bool {
        // SAFETY: the bridge copies the image and frame before returning; this window is live on the main thread.
        unsafe {
            bay_shell_window_grow_picture(self.0.as_ptr(), from.as_ptr(), png.as_ptr(), png.len())
        }
    }

    /// Development: a two-finger swipe replayed in the window at `x`, `y` (from its content's top-left); `steps` is a
    /// JSON array of {phase, dx, dy}.
    pub fn simulate_swipe(&self, x: f64, y: f64, steps: &str) {
        let steps = c(steps);
        // SAFETY: a live window, main thread; read during the call.
        unsafe { bay_shell_window_simulate_swipe(self.0.as_ptr(), x, y, steps.as_ptr()) }
    }

    /// Development: mouse events sent to this window alone, a frame apart; `steps` is a JSON array of
    /// {type: "down" | "drag" | "up", x, y} from its content's top-left.
    pub fn simulate_mouse(&self, steps: &str) {
        let steps = c(steps);
        // SAFETY: a live window, main thread; read during the call.
        unsafe { bay_shell_window_simulate_mouse(self.0.as_ptr(), steps.as_ptr()) }
    }

    /// Development: key presses sent to this window alone, through AppKit's order (its key equivalents, the main
    /// menu's, then key down); `steps` is a JSON array of {key, modifiers}. `simulated_keys` reads what took each.
    pub fn simulate_keys(&self, steps: &str) {
        let steps = c(steps);
        // SAFETY: a live window, main thread; read during the call.
        unsafe { bay_shell_window_simulate_keys(self.0.as_ptr(), steps.as_ptr()) }
    }

    /// The window's frame on screen (points from the bottom-left): x, y, width, height.
    pub fn frame(&self) -> WindowFrame {
        let mut out = [0.; 4];
        // SAFETY: a live window, main thread; the bridge writes four values.
        unsafe { bay_shell_window_frame(self.0.as_ptr(), out.as_mut_ptr()) };
        out
    }

    pub fn set_alpha(&self, alpha: f64) {
        // SAFETY: a live window, main thread.
        unsafe { bay_shell_window_set_alpha(self.0.as_ptr(), alpha) }
    }

    pub fn focus(&self) {
        // SAFETY: a live window, main thread.
        unsafe { bay_shell_window_focus(self.0.as_ptr()) }
    }

    pub fn set_title(&self, title: &str) {
        let title = c(title);
        // SAFETY: a live window; the bridge copies the string.
        unsafe { bay_shell_window_set_title(self.0.as_ptr(), title.as_ptr()) }
    }

    /// The window shows `profile`'s pages; `neighbours`' Browsers are made ready for a swipe.
    pub fn set_profile(&self, profile: &str, neighbours: &[String]) {
        let profile = c(profile);
        let names: Vec<CString> = neighbours.iter().map(|n| c(n)).collect();
        let pointers: Vec<*const c_char> = names.iter().map(|n| n.as_ptr()).collect();
        // SAFETY: a live window; the strings outlive the call, which copies them.
        unsafe {
            bay_shell_window_set_profile(
                self.0.as_ptr(),
                profile.as_ptr(),
                pointers.as_ptr(),
                pointers.len() as i32,
            )
        }
    }

    /// Where the traffic lights' centre is, in the window from its top-left; none for their usual place.
    pub fn set_lights_center(&self, center: Option<(f64, f64)>) {
        let (x, y) = center.unwrap_or_default();
        // SAFETY: a live window, main thread.
        unsafe { bay_shell_window_set_lights_center(self.0.as_ptr(), center.is_some(), x, y) }
    }

    /// The traffic lights shown, shown while the pointer is over the window's top (a strip of `color`, sRGB, behind
    /// them then), or hidden.
    pub fn set_lights_mode(&self, mode: LightsMode, color: [f32; 4], opacity: f32) {
        let [r, g, b, a] = color.map(f64::from);
        // SAFETY: a live window, main thread.
        unsafe {
            bay_shell_window_set_lights_mode(
                self.0.as_ptr(),
                mode as i32,
                r,
                g,
                b,
                a,
                opacity.into(),
            )
        }
    }

    pub fn is_fullscreen(&self) -> bool {
        // SAFETY: a live window, main thread.
        unsafe { bay_shell_window_is_fullscreen(self.0.as_ptr()) }
    }

    pub fn toggle_fullscreen(&self) {
        // SAFETY: a live window, main thread.
        unsafe { bay_shell_window_toggle_fullscreen(self.0.as_ptr()) }
    }

    /// Keep Window on Top, toggled; whether it floats now.
    pub fn toggle_on_top(&self) -> bool {
        // SAFETY: a live window, main thread.
        unsafe { bay_shell_window_toggle_on_top(self.0.as_ptr()) }
    }

    pub fn is_on_top(&self) -> bool {
        // SAFETY: a live window, main thread.
        unsafe { bay_shell_window_on_top(self.0.as_ptr()) }
    }

    /// Closes it: off screen at once, its tabs' pages handed off first by the caller. No close event follows.
    pub fn close(self) {
        // SAFETY: a live window, main thread; dropping self releases it after.
        unsafe { bay_shell_window_close(self.0.as_ptr()) }
    }
}

impl Drop for ChromeWindow {
    fn drop(&mut self) {
        // SAFETY: the retain bay_shell_window_make gave.
        unsafe { bay_shell_release(self.0.as_ptr()) }
    }
}

// MARK: Pages

unsafe extern "C" fn page_event(token: u64, name: *const c_char, json: *const c_char) {
    let event = PageEvent {
        token,
        name: text(name),
        json: text(json),
    };
    PAGE_SINK.with(|sink| {
        if let Ok(sink) = sink.try_borrow()
            && let Some(sink) = sink.as_ref()
        {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                sink(event.token, &event.name, &event.json)
            }));
        }
    });
}

/// Every page view's events go to `handler` from now on: the view's token, the event's name and its JSON payload.
pub fn on_page_event(handler: impl Fn(u64, &str, &str) + 'static) {
    PAGE_SINK.with_borrow_mut(|sink| *sink = Some(Box::new(handler)));
    // SAFETY: `page_event` reads the sink this thread keeps.
    unsafe { bay_shell_set_page_handler(Some(page_event)) };
}

/// A tab's page view: Chromium's (NNCoreWebView) or WebKit's (swift/WebKitPage.swift), used alike. It makes its tab once
/// it's in a window; the app places it with GPUI's native view element.
pub struct PageView(NonNull<c_void>);

impl PageView {
    /// `token` names the view in its events; `transfer_key` (the tab's id) lets it take a page handed off.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        token: u64,
        webkit: bool,
        profile: &str,
        url: Option<&str>,
        adopt_id: Option<&str>,
        transfer_key: &str,
        peek_links: bool,
    ) -> Option<Self> {
        let profile = c(profile);
        let url = url.map(c);
        let adopt = adopt_id.map(c);
        let key = c(transfer_key);
        let or_null = |s: &Option<CString>| s.as_ref().map_or(ptr::null(), |s| s.as_ptr());
        // SAFETY: main thread; the strings outlive the call, which copies them; a retained view or null comes back.
        NonNull::new(unsafe {
            bay_shell_page_new(
                token,
                webkit,
                profile.as_ptr(),
                or_null(&url),
                or_null(&adopt),
                key.as_ptr(),
                peek_links,
            )
        })
        .map(Self)
    }

    /// The NSView, for GPUI's native view element.
    pub fn view(&self) -> NonNull<c_void> {
        self.0
    }

    /// Which ways two fingers across the page go: Back, Forward; `vertical` while a held swipe's list takes up and
    /// down. Its swipes come as "swipe" events.
    pub fn set_swipe(&self, back: bool, forward: bool, vertical: bool) {
        // SAFETY: a live view, main thread.
        unsafe { bay_shell_page_set_swipe(self.0.as_ptr(), back, forward, vertical) }
    }

    /// Configure a standalone Chromium frame before it joins a window.
    pub fn prepare_embed(&self) {
        // SAFETY: self retains the page on the main thread. The adapter checks its class.
        unsafe { bay_shell_page_prepare_embed(self.0.as_ptr()) }
    }

    /// Shown to the user (it paints, plays, takes focus); hidden pages are told so, and may stop painting.
    pub fn set_visible(&self, visible: bool) {
        // SAFETY: a live view, main thread.
        unsafe { bay_shell_page_set_visible(self.0.as_ptr(), visible) }
    }

    /// Keeps painting while hidden (a neighbour space's tab, for a swipe).
    pub fn set_warm(&self, warm: bool) {
        // SAFETY: a live view, main thread.
        unsafe { bay_shell_page_set_warm(self.0.as_ptr(), warm) }
    }

    pub fn set_peek_links(&self, peek_links: bool) {
        // SAFETY: a live view, main thread.
        unsafe { bay_shell_page_set_peek_links(self.0.as_ptr(), peek_links) }
    }

    pub fn set_muted(&self, muted: bool) {
        // SAFETY: a live view, main thread.
        unsafe { bay_shell_page_set_muted(self.0.as_ptr(), muted) }
    }

    pub fn load(&self, url: &str, user_initiated: bool) {
        let url = c(url);
        // SAFETY: a live view; the bridge copies the string.
        unsafe { bay_shell_page_load(self.0.as_ptr(), url.as_ptr(), user_initiated) }
    }

    /// "back", "forward", "reload", "reloadIgnoringCache", "stop", "focus", "print", "devTools" or "close".
    pub fn command(&self, command: &str) {
        let command = c(command);
        // SAFETY: a live view; the bridge reads the string during the call.
        unsafe { bay_shell_page_command(self.0.as_ptr(), command.as_ptr()) }
    }

    /// In (1), out (-1) or back to the default (0).
    pub fn zoom(&self, direction: i32) {
        // SAFETY: a live view, main thread.
        unsafe { bay_shell_page_zoom(self.0.as_ptr(), direction) }
    }

    pub fn find(&self, text: &str, forward: bool, find_next: bool) {
        let text = c(text);
        // SAFETY: a live view; the bridge copies the string.
        unsafe { bay_shell_page_find(self.0.as_ptr(), text.as_ptr(), forward, find_next) }
    }

    pub fn stop_finding(&self, clear_selection: bool) {
        // SAFETY: a live view, main thread.
        unsafe { bay_shell_page_stop_finding(self.0.as_ptr(), clear_selection) }
    }

    /// Goes `offset` entries back (negative) or forward in the page's history.
    pub fn go_to_offset(&self, offset: i32) {
        // SAFETY: a live view, main thread.
        unsafe { bay_shell_page_go_to_offset(self.0.as_ptr(), offset) }
    }

    /// One of the page's own commands: "savePage", "systemPrint", "caretBrowsing"…
    pub fn run_page_command(&self, name: &str) {
        let name = c(name);
        // SAFETY: a live view; read during the call.
        unsafe { bay_shell_page_run_command(self.0.as_ptr(), name.as_ptr()) }
    }

    /// DevTools, at `panel` ("console", "inspect", "toggle") or where it was.
    pub fn dev_tools(&self, panel: Option<&str>) {
        let panel = panel.map(c);
        let pointer = panel.as_ref().map_or(ptr::null(), |p| p.as_ptr());
        // SAFETY: a live view; read during the call.
        unsafe { bay_shell_page_dev_tools(self.0.as_ptr(), pointer) }
    }

    pub fn set_zoom(&self, factor: f64) {
        // SAFETY: a live view, main thread.
        unsafe { bay_shell_page_set_zoom(self.0.as_ptr(), factor) }
    }

    /// The answer to "Page Unresponsive": wait, or end the page (`terminate`).
    pub fn resolve_unresponsive(&self, terminate: bool) {
        // SAFETY: a live view, main thread.
        unsafe { bay_shell_page_resolve_unresponsive(self.0.as_ptr(), terminate) }
    }

    /// A frozen page runs no script and paints nothing (a tab asleep in the background).
    pub fn set_frozen(&self, frozen: bool) {
        // SAFETY: a live view, main thread.
        unsafe { bay_shell_page_set_frozen(self.0.as_ptr(), frozen) }
    }

    /// Frees the page's memory, keeping its tab and history; it reloads when shown.
    pub fn discard(&self, unload: bool) {
        // SAFETY: a live view, main thread.
        unsafe { bay_shell_page_discard(self.0.as_ptr(), unload) }
    }

    pub fn is_discarded(&self) -> bool {
        // SAFETY: a live view, main thread.
        unsafe { bay_shell_page_is_discarded(self.0.as_ptr()) }
    }

    /// Runs `code` in the page; `done` gets its JSON result (None when it failed), once, on the main thread.
    pub fn evaluate(&self, code: &str, done: impl FnOnce(Option<String>) + 'static) {
        let code = c(code);
        let context = Box::into_raw(Box::new(Box::new(done) as Reply)) as *mut c_void;
        // SAFETY: a live view; `reply` takes the context back exactly once.
        unsafe { bay_shell_page_evaluate(self.0.as_ptr(), code.as_ptr(), context, reply) }
    }

    /// The page as painted, a JPEG at `scale`: JSON `{data, frame}` (base64, and its rectangle in the window from the
    /// top-left), or None when it's hidden, unpainted or hung.
    pub fn capture_picture(&self, scale: f64, done: impl FnOnce(Option<String>) + 'static) {
        let context = Box::into_raw(Box::new(Box::new(done) as Reply)) as *mut c_void;
        // SAFETY: as evaluate.
        unsafe { bay_shell_page_capture_picture(self.0.as_ptr(), scale, context, reply) }
    }

    /// The page's connection (securityInfo), as JSON: its level, certificate and protocol.
    pub fn security_info(&self, done: impl FnOnce(Option<String>) + 'static) {
        let context = Box::into_raw(Box::new(Box::new(done) as Reply)) as *mut c_void;
        // SAFETY: as evaluate.
        unsafe { bay_shell_page_security_info(self.0.as_ptr(), context, reply) }
    }

    /// Clears the cookies and site data the page's engine holds for its site: JSON `{cookies, storage}`.
    pub fn clear_site_data(&self, done: impl FnOnce(Option<String>) + 'static) {
        let context = Box::into_raw(Box::new(Box::new(done) as Reply)) as *mut c_void;
        // SAFETY: as evaluate.
        unsafe { bay_shell_page_clear_site_data(self.0.as_ptr(), context, reply) }
    }

    /// Clears site data and the actual page profile's cache, including in a private window.
    pub fn clear_site_data_and_cache(&self, done: impl FnOnce(Option<String>) + 'static) {
        let context = Box::into_raw(Box::new(Box::new(done) as Reply)) as *mut c_void;
        // SAFETY: as evaluate.
        unsafe { bay_shell_page_clear_site_cache(self.0.as_ptr(), context, reply) }
    }

    /// The page's back and forward list, as JSON.
    pub fn history(&self, done: impl FnOnce(Option<String>) + 'static) {
        let context = Box::into_raw(Box::new(Box::new(done) as Reply)) as *mut c_void;
        // SAFETY: as evaluate.
        unsafe { bay_shell_page_history(self.0.as_ptr(), context, reply) }
    }
}

type Reply = Box<dyn FnOnce(Option<String>)>;

unsafe extern "C" fn reply(context: *mut c_void, json: *const c_char) {
    // SAFETY: the context `evaluate` or `history` boxed, given back once.
    let done = unsafe { Box::from_raw(context as *mut Reply) };
    let answer = (!json.is_null()).then(|| text(json));
    let _ = catch_unwind(AssertUnwindSafe(move || done(answer)));
}

impl Drop for PageView {
    fn drop(&mut self) {
        // SAFETY: the retain bay_shell_page_new gave.
        unsafe { bay_shell_release(self.0.as_ptr()) }
    }
}

/// GETs `url` with no cookies or cache kept; `done` gets the body, or None when it failed or didn't answer 2xx. Main
/// thread in and out.
pub fn fetch(url: &str, done: impl FnOnce(Option<String>) + 'static) {
    let url = c(url);
    let context = Box::into_raw(Box::new(Box::new(done) as Reply)) as *mut c_void;
    // SAFETY: main thread; `reply` takes the context back once.
    unsafe { bay_shell_fetch(url.as_ptr(), context, reply) }
}

/// Sends a request described as JSON ({url, method, headers: [[name, value]…], body}) with no cookies or cache kept;
/// `done` gets {status, headers, body} as JSON, or {error} (None from the stand-in). Main thread in and out. A body
/// that isn't text goes as `bodyBase64`; with `binary: true` the answer has `bodyBase64` in place of `body`.
/// `anonymous: true` also disables credential and cookie storage on its session.
pub fn request(json: &str, done: impl FnOnce(Option<String>) + 'static) {
    let json = c(json);
    let context = Box::into_raw(Box::new(Box::new(done) as Reply)) as *mut c_void;
    // SAFETY: main thread; `reply` takes the context back once.
    unsafe { bay_shell_request(json.as_ptr(), context, reply) }
}

/// A request `request_cancellable` sent, to cancel while it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RequestToken(u64);

/// [`request`] that can be cancelled: a cancelled one answers `{"error": "cancelled"}`. Main thread in and out.
pub fn request_cancellable(
    json: &str,
    done: impl FnOnce(Option<String>) + 'static,
) -> RequestToken {
    let json = c(json);
    let context = Box::into_raw(Box::new(Box::new(done) as Reply)) as *mut c_void;
    // SAFETY: main thread; `reply` takes the context back once, a cancelled request included.
    RequestToken(unsafe { bay_shell_request_cancellable(json.as_ptr(), context, reply) })
}

/// Cancels a request that may still run; one that finished is left alone. Main thread.
pub fn cancel_request(token: RequestToken) {
    // SAFETY: main thread; the glue ignores a token it no longer has.
    unsafe { bay_shell_cancel_request(token.0) }
}

/// Clears the profile's data of these kinds ("history", "siteData", "cache") since `since` (ms; None: all time), in
/// both engines; `done` runs once they're done, with the kinds Chromium couldn't clear. Main thread in and out.
pub fn clear_browsing_data(
    profile: &str,
    types: &[&str],
    since: Option<f64>,
    done: impl FnOnce(Vec<String>) + 'static,
) {
    let (owner, kinds) = (profile.to_owned(), serde_json::json!(types));
    clear_chromium_data(profile, types, since, move |failed| {
        super::webkit::clear_browsing_data(&owner, kinds, since, move || done(failed))
    });
}

fn clear_chromium_data(
    profile: &str,
    types: &[&str],
    since: Option<f64>,
    done: impl FnOnce(Vec<String>) + 'static,
) {
    let all: Vec<String> = types.iter().map(|kind| (*kind).to_owned()).collect();
    let (profile, types) = (
        c(profile),
        c(&serde_json::to_string(types).unwrap_or_default()),
    );
    let done: Reply = Box::new(move |answer| {
        done(
            answer
                .and_then(|failed| serde_json::from_str(&failed).ok())
                .unwrap_or(all),
        )
    });
    let context = Box::into_raw(Box::new(done)) as *mut c_void;
    // SAFETY: main thread; `reply` takes the context back once.
    unsafe {
        bay_shell_clear_browsing_data(
            profile.as_ptr(),
            types.as_ptr(),
            since.unwrap_or(0.),
            context,
            reply,
        )
    }
}

/// Development: mouse events replayed in the window holding this NSView (a plain GPUI window's), as
/// `ChromeWindow::simulate_mouse` does in a browser window.
///
/// # Safety
/// `view` is a live NSView; main thread.
pub unsafe fn simulate_mouse_in_view(view: *mut c_void, steps: &str) {
    let steps = c(steps);
    // SAFETY: the caller's view is live; read during the call.
    unsafe { bay_shell_window_simulate_mouse(view, steps.as_ptr()) }
}

/// A trackpad tap (NNSwipe performHaptic): "alignment", "levelChange", else generic.
pub fn haptic(pattern: &str) {
    let pattern = c(pattern);
    // SAFETY: a C string the bridge reads at once; main thread.
    unsafe { bay_shell_haptic(pattern.as_ptr()) }
}

pub fn set_appearance(mode: &str) {
    let mode = c(mode);
    // SAFETY: main thread; read during the call.
    unsafe { bay_shell_set_appearance(mode.as_ptr()) }
}

/// Visit Anyway on a page the content blocker stopped on `host`: for this run, or kept. `done` gets an error, if any.
pub fn allow_blocked_page(host: &str, remember: bool, done: impl FnOnce(Option<String>) + 'static) {
    let host = c(host);
    let context = Box::into_raw(Box::new(Box::new(done) as Reply)) as *mut c_void;
    // SAFETY: main thread; `reply` takes the context back once.
    unsafe { bay_shell_allow_blocked_page(host.as_ptr(), true, remember, context, reply) }
}

/// The tab's page outlives its current view: parked under its id until the tab's next view takes it.
pub fn prepare_transfer(tab_id: &str) {
    let key = c(tab_id);
    // SAFETY: main thread; the bridge copies the string.
    unsafe { bay_shell_page_prepare_transfer(key.as_ptr()) }
}

/// The tab no longer wants the page it handed off: the parked page closes.
pub fn release_transfer(tab_id: &str) {
    let key = c(tab_id);
    // SAFETY: main thread; the bridge copies the string.
    unsafe { bay_shell_page_release_transfer(key.as_ptr()) }
}
