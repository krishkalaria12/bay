//! The app's windows and page views (src/macos/shell.mm): Chrome-hosted windows GPUI draws in, and NNCoreWebView
//! pages it places. Main thread only. Their events come to one handler each; a handler mustn't call back into the
//! window or page that reported (an engine call can report synchronously), so the app queues what it hears.

use std::cell::RefCell;
use std::ffi::{CString, c_char, c_void};
use std::ptr::NonNull;

use crate::host::decode_window_event;
pub use crate::host::{
    FileAction, LightsMode, LoginItem, PageEvent, RequestToken, WindowEvent, WindowEventKind,
    WindowFrame, WindowSize,
};

use super::ffi::{
    SinkSlot, StrReply, as_ptr, box_reply, c, dispatch_sink, extern_or_stub, owned, owned_bytes,
    owned_json, str_reply, text,
};

type WindowHandler = unsafe extern "C" fn(*const c_char, *const c_char, f64, f64, f64, f64);
type PageHandler = unsafe extern "C" fn(u64, *const c_char, *const c_char);

extern_or_stub! {
    fn bay_shell_set_window_handler(handler: Option<WindowHandler>);
    fn bay_shell_choose_files() -> *mut c_char;
    fn bay_shell_choose_folder() -> *mut c_char;
    fn bay_shell_engine_info() -> *mut c_char;
    fn bay_shell_components(context: *mut c_void, done: StrReply) = unsafe { done(context, std::ptr::null()) };
    fn bay_shell_is_default_browser() -> bool;
    fn bay_shell_set_default_browser(context: *mut c_void, done: StrReply) = unsafe { done(context, std::ptr::null()) };
    fn bay_shell_login_item_status() -> i32 = 3;
    fn bay_shell_set_login_item(enabled: bool) -> bool;
    fn bay_shell_confirm_destructive(title: *const c_char, message: *const c_char, confirm: *const c_char) -> bool;
    fn bay_shell_prompt(title: *const c_char, message: *const c_char, placeholder: *const c_char, confirm: *const c_char) -> *mut c_char;
    fn bay_shell_file_action(action: *const c_char, path: *const c_char) -> bool;
    fn bay_shell_clear_browsing_data(profile: *const c_char, types: *const c_char, since_ms: f64, context: *mut c_void, done: StrReply) =
        unsafe { done(context, std::ptr::null()) };
    fn bay_shell_file_icon(path: *const c_char, size: f64, length: *mut usize) -> *mut u8;
    fn bay_shell_about_panel();
    fn bay_shell_info_string(key: *const c_char) -> *mut c_char;
    fn bay_shell_confirm(title: *const c_char, message: *const c_char, confirm: *const c_char, suppression: *const c_char, suppressed: *mut bool) -> bool = true;
    fn bay_shell_window_make(id: *const c_char, profile: *const c_char, incognito: bool, small: bool) -> *mut c_void;
    fn bay_shell_window_root(window: *mut c_void) -> *mut c_void;
    fn bay_shell_window_place(window: *mut c_void, has_frame: bool, x: f64, y: f64, width: f64, height: f64, small: bool, small_width: f64, small_height: f64);
    fn bay_shell_window_show(window: *mut c_void, focus: bool);
    fn bay_shell_window_grow_picture(window: *mut c_void, from: *const f64, bytes: *const u8, length: usize) -> bool;
    fn bay_shell_window_focus(window: *mut c_void);
    fn bay_shell_window_set_title(window: *mut c_void, title: *const c_char);
    fn bay_shell_window_set_profile(window: *mut c_void, profile: *const c_char, neighbours: *const *const c_char, count: i32);
    fn bay_shell_window_set_lights_center(window: *mut c_void, has_center: bool, x: f64, y: f64);
    fn bay_shell_window_simulate_swipe(window: *mut c_void, x: f64, y: f64, steps: *const c_char);
    fn bay_shell_window_simulate_mouse(window: *mut c_void, steps: *const c_char);
    fn bay_shell_window_simulate_keys(window: *mut c_void, steps: *const c_char);
    fn bay_shell_simulated_keys() -> *mut c_char;
    fn bay_shell_menu_keys() -> *mut c_char;
    fn bay_shell_window_set_alpha(window: *mut c_void, alpha: f64);
    fn bay_shell_window_frame(window: *mut c_void, out: *mut f64);
    fn bay_shell_window_set_lights_mode(window: *mut c_void, mode: i32, r: f64, g: f64, b: f64, a: f64);
    fn bay_shell_window_is_fullscreen(window: *mut c_void) -> bool;
    fn bay_shell_window_toggle_fullscreen(window: *mut c_void);
    fn bay_shell_window_close(window: *mut c_void);
    fn bay_shell_window_toggle_on_top(window: *mut c_void) -> bool;
    fn bay_shell_window_on_top(window: *mut c_void) -> bool;
    fn bay_shell_set_appearance(mode: *const c_char);
    fn bay_shell_haptic(pattern: *const c_char);

    fn bay_shell_set_page_handler(handler: Option<PageHandler>);
    fn bay_shell_page_new(token: u64, webkit: bool, profile: *const c_char, url: *const c_char, adopt_id: *const c_char, transfer_key: *const c_char, peek_links: bool) -> *mut c_void;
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
    fn bay_shell_page_evaluate(page: *mut c_void, code: *const c_char, context: *mut c_void, done: StrReply) =
        unsafe { done(context, std::ptr::null()) };
    fn bay_shell_page_history(page: *mut c_void, context: *mut c_void, done: StrReply) =
        unsafe { done(context, std::ptr::null()) };
    fn bay_shell_page_security_info(page: *mut c_void, context: *mut c_void, done: StrReply) =
        unsafe { done(context, std::ptr::null()) };
    fn bay_shell_page_clear_site_data(page: *mut c_void, context: *mut c_void, done: StrReply) =
        unsafe { done(context, std::ptr::null()) };
    fn bay_shell_page_clear_site_cache(page: *mut c_void, context: *mut c_void, done: StrReply) =
        unsafe { done(context, std::ptr::null()) };
    fn bay_shell_page_capture_picture(page: *mut c_void, scale: f64, context: *mut c_void, done: StrReply) =
        unsafe { done(context, std::ptr::null()) };
    fn bay_shell_fetch(url: *const c_char, context: *mut c_void, done: StrReply) =
        unsafe { done(context, std::ptr::null()) };
    fn bay_shell_request(json: *const c_char, context: *mut c_void, done: StrReply) =
        unsafe { done(context, std::ptr::null()) };
    fn bay_shell_request_cancellable(json: *const c_char, context: *mut c_void, done: StrReply) -> u64 = {
        unsafe { done(context, std::ptr::null()) };
        0
    };
    fn bay_shell_cancel_request(token: u64);
    fn bay_shell_allow_blocked_page(host: *const c_char, allowed: bool, remember: bool, context: *mut c_void, done: StrReply) =
        unsafe { done(context, std::ptr::null()) };
    fn bay_shell_content_blocker(command: *const c_char, args: *const c_char, context: *mut c_void, done: StrReply) =
        unsafe { done(context, std::ptr::null()) };
    fn bay_shell_export_passwords(profile: *const c_char, context: *mut c_void, done: StrReply) =
        unsafe { done(context, std::ptr::null()) };
    fn bay_shell_page_prepare_transfer(key: *const c_char);
    fn bay_shell_page_release_transfer(key: *const c_char);
    fn bay_shell_release(object: *mut c_void);
}

// MARK: Windows

type WindowSink = SinkSlot<dyn Fn(WindowEvent)>;
type PageSink = SinkSlot<dyn Fn(u64, &str, &str)>;

thread_local! {
    static WINDOW_SINK: WindowSink = const { RefCell::new(None) };
    static PAGE_SINK: PageSink = const { RefCell::new(None) };
}

unsafe extern "C" fn window_event(
    id: *const c_char,
    kind: *const c_char,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
) {
    if let Some(event) = decode_window_event(text(id), &text(kind), [x, y, w, h]) {
        dispatch_sink(&WINDOW_SINK, |sink| sink(event));
    }
}

/// Asks a question with a confirming answer and Cancel; `suppression` adds "Don't ask me again". (confirmed, suppressed)
pub fn confirm(
    title: &str,
    message: &str,
    confirm: &str,
    suppression: Option<&str>,
) -> (bool, bool) {
    let (title, message, confirm, suppression) =
        (c(title), c(message), c(confirm), suppression.map(c));
    let mut suppressed = false;
    let ok = unsafe {
        bay_shell_confirm(
            title.as_ptr(),
            message.as_ptr(),
            confirm.as_ptr(),
            as_ptr(&suppression),
            &mut suppressed,
        )
    };
    (ok, suppressed)
}

/// The app's About panel.
pub fn about_panel() {
    unsafe { bay_shell_about_panel() }
}

/// A string the app's Info.plist holds under `key`.
pub fn info_string(key: &str) -> Option<String> {
    let key = c(key);
    owned(unsafe { bay_shell_info_string(key.as_ptr()) })
}

/// Development: what took each key press the last `simulate_keys` sent, once they've all run (JSON; "null" before).
pub fn simulated_keys() -> String {
    owned(unsafe { bay_shell_simulated_keys() }).unwrap_or_else(|| "null".to_owned())
}

/// Development: the main menu's items with key equivalents (JSON; "null" without the engine).
pub fn menu_keys() -> String {
    owned(unsafe { bay_shell_menu_keys() }).unwrap_or_else(|| "null".to_owned())
}

/// The engine's facts (its Chromium version, …), as NNCoreHost reports them.
pub fn engine_info() -> Option<serde_json::Value> {
    owned_json(unsafe { bay_shell_engine_info() })
}

/// The engine's components (Widevine, …), each `{id, name, version}`; `done` gets them, or None.
pub fn components(done: impl FnOnce(Option<serde_json::Value>) + 'static) {
    let ctx = box_reply(move |json: Option<String>| {
        done(json.and_then(|j| serde_json::from_str(&j).ok()))
    });
    unsafe { bay_shell_components(ctx, str_reply) }
}

/// A content blocker command from Settings (NNCoreContentBlocker); `done` gets its JSON answer, with "error" on failure.
pub fn content_blocker(
    command: &str,
    args: serde_json::Value,
    done: impl FnOnce(serde_json::Value) + 'static,
) {
    let (command, args) = (c(command), c(&args.to_string()));
    let ctx = box_reply(move |json: Option<String>| {
        done(
            json.and_then(|j| serde_json::from_str(&j).ok())
                .unwrap_or_else(|| serde_json::json!({ "error": "no engine" })),
        )
    });
    unsafe { bay_shell_content_blocker(command.as_ptr(), args.as_ptr(), ctx, str_reply) }
}

/// Export Passwords for a profile: a save panel, Touch ID, then Chrome's CSV; `done` gets `{status, path?}`.
pub fn export_passwords(profile: &str, done: impl FnOnce(serde_json::Value) + 'static) {
    let profile = c(profile);
    let ctx = box_reply(move |json: Option<String>| {
        done(
            json.and_then(|j| serde_json::from_str(&j).ok())
                .unwrap_or_else(|| serde_json::json!({ "status": "writeFailed" })),
        )
    });
    unsafe { bay_shell_export_passwords(profile.as_ptr(), ctx, str_reply) }
}

/// Whether this app opens web links.
pub fn is_default_browser() -> bool {
    unsafe { bay_shell_is_default_browser() }
}

/// Asks macOS to make this app the browser (macOS asks the person); `done` hears whether it is now.
pub fn set_default_browser(done: impl FnOnce(bool) + 'static) {
    let ctx = box_reply(move |answer: Option<String>| done(answer.as_deref() == Some("1")));
    unsafe { bay_shell_set_default_browser(ctx, str_reply) }
}

pub fn login_item() -> LoginItem {
    match unsafe { bay_shell_login_item_status() } {
        1 => LoginItem::On,
        2 => LoginItem::NeedsApproval,
        3 => LoginItem::NotFound,
        _ => LoginItem::Off,
    }
}

/// Opens the app at login, or stops; whether it worked.
pub fn set_login_item(enabled: bool) -> bool {
    unsafe { bay_shell_set_login_item(enabled) }
}

/// Asks before something that can't be undone; the confirming button is marked destructive. Whether it was chosen.
pub fn confirm_destructive(title: &str, message: &str, confirm: &str) -> bool {
    let (title, message, confirm) = (c(title), c(message), c(confirm));
    unsafe { bay_shell_confirm_destructive(title.as_ptr(), message.as_ptr(), confirm.as_ptr()) }
}

/// Asks for a line of text (a name for a new folder): what was typed, or None when cancelled or left empty.
pub fn prompt(title: &str, message: &str, placeholder: &str, confirm: &str) -> Option<String> {
    let (title, message, placeholder, confirm) = (c(title), c(message), c(placeholder), c(confirm));
    owned(unsafe {
        bay_shell_prompt(
            title.as_ptr(),
            message.as_ptr(),
            placeholder.as_ptr(),
            confirm.as_ptr(),
        )
    })
}

/// Keep in a Shared Folder…'s folder picker: the chosen folder's path, or None when cancelled.
pub fn choose_folder() -> Option<String> {
    owned(unsafe { bay_shell_choose_folder() })
}

pub fn choose_files() -> Vec<String> {
    owned(unsafe { bay_shell_choose_files() })
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

/// Does it to the file at `path`; whether it was done (for `Exists`, whether the file is there).
pub fn file_action(action: FileAction, path: &str) -> bool {
    let (name, path) = (c(action.host_name()), c(path));
    unsafe { bay_shell_file_action(name.as_ptr(), path.as_ptr()) }
}

/// The Finder's icon for the file (or its kind) as PNG bytes, drawn for `size` points.
pub fn file_icon(path: &str, size: f64) -> Option<Vec<u8>> {
    let path = c(path);
    let mut length = 0usize;
    let raw = unsafe { bay_shell_file_icon(path.as_ptr(), size, &mut length) };
    owned_bytes(raw, length)
}

/// Every window's events go to `handler` from now on.
pub fn on_window_event(handler: impl Fn(WindowEvent) + 'static) {
    WINDOW_SINK.with_borrow_mut(|sink| *sink = Some(Box::new(handler)));
    unsafe { bay_shell_set_window_handler(Some(window_event)) };
}

/// A Chrome-hosted window (packages/chromium/macos NNChromeWindowHost) with the root view GPUI draws in.
pub struct ChromeWindow(NonNull<c_void>);

impl ChromeWindow {
    /// A window for the store's window `id`, showing `profile`'s pages. Not on screen until `show`.
    pub fn make(id: &str, profile: &str, incognito: bool, small: bool) -> Option<Self> {
        let (id, profile) = (c(id), c(profile));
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
        NonNull::new(unsafe { bay_shell_window_root(self.0.as_ptr()) })
    }

    /// At `frame` (AppKit's), else cascaded from the frontmost main window; Little Bay centred at `small`'s size.
    pub fn place(&self, frame: Option<WindowFrame>, small: Option<Option<WindowSize>>) {
        let [x, y, w, h] = frame.unwrap_or_default();
        let [sw, sh] = small.flatten().unwrap_or_default();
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
        unsafe { bay_shell_window_show(self.0.as_ptr(), focus) }
    }

    /// Grows a temporary picture over this window, then reveals it at its unchanged frame.
    pub fn grow_picture(&self, from: WindowFrame, png: &[u8]) -> bool {
        unsafe {
            bay_shell_window_grow_picture(self.0.as_ptr(), from.as_ptr(), png.as_ptr(), png.len())
        }
    }

    /// Development: a two-finger swipe replayed in the window at `x`, `y` (from its content's top-left).
    pub fn simulate_swipe(&self, x: f64, y: f64, steps: &str) {
        let steps = c(steps);
        unsafe { bay_shell_window_simulate_swipe(self.0.as_ptr(), x, y, steps.as_ptr()) }
    }

    /// Development: mouse events sent to this window alone, a frame apart.
    pub fn simulate_mouse(&self, steps: &str) {
        let steps = c(steps);
        unsafe { bay_shell_window_simulate_mouse(self.0.as_ptr(), steps.as_ptr()) }
    }

    /// Development: key presses sent to this window alone, through AppKit's order.
    pub fn simulate_keys(&self, steps: &str) {
        let steps = c(steps);
        unsafe { bay_shell_window_simulate_keys(self.0.as_ptr(), steps.as_ptr()) }
    }

    /// The window's frame on screen (points from the bottom-left): x, y, width, height.
    pub fn frame(&self) -> WindowFrame {
        let mut out = [0.; 4];
        unsafe { bay_shell_window_frame(self.0.as_ptr(), out.as_mut_ptr()) };
        out
    }

    pub fn set_alpha(&self, alpha: f64) {
        unsafe { bay_shell_window_set_alpha(self.0.as_ptr(), alpha) }
    }

    pub fn focus(&self) {
        unsafe { bay_shell_window_focus(self.0.as_ptr()) }
    }

    pub fn set_title(&self, title: &str) {
        let title = c(title);
        unsafe { bay_shell_window_set_title(self.0.as_ptr(), title.as_ptr()) }
    }

    /// The window shows `profile`'s pages; `neighbours`' Browsers are made ready for a swipe.
    pub fn set_profile(&self, profile: &str, neighbours: &[String]) {
        let profile = c(profile);
        let names: Vec<CString> = neighbours.iter().map(|n| c(n)).collect();
        let pointers: Vec<*const c_char> = names.iter().map(|n| n.as_ptr()).collect();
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
        unsafe { bay_shell_window_set_lights_center(self.0.as_ptr(), center.is_some(), x, y) }
    }

    /// The traffic lights shown, shown while the pointer is over the window's top, or hidden.
    pub fn set_lights_mode(&self, mode: LightsMode, color: [f32; 4]) {
        let [r, g, b, a] = color.map(f64::from);
        unsafe { bay_shell_window_set_lights_mode(self.0.as_ptr(), mode as i32, r, g, b, a) }
    }

    pub fn is_fullscreen(&self) -> bool {
        unsafe { bay_shell_window_is_fullscreen(self.0.as_ptr()) }
    }

    pub fn toggle_fullscreen(&self) {
        unsafe { bay_shell_window_toggle_fullscreen(self.0.as_ptr()) }
    }

    /// Keep Window on Top, toggled; whether it floats now.
    pub fn toggle_on_top(&self) -> bool {
        unsafe { bay_shell_window_toggle_on_top(self.0.as_ptr()) }
    }

    pub fn is_on_top(&self) -> bool {
        unsafe { bay_shell_window_on_top(self.0.as_ptr()) }
    }

    /// Closes it: off screen at once, its tabs' pages handed off first by the caller. No close event follows.
    pub fn close(self) {
        unsafe { bay_shell_window_close(self.0.as_ptr()) }
    }
}

impl Drop for ChromeWindow {
    fn drop(&mut self) {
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
    dispatch_sink(&PAGE_SINK, |sink| {
        sink(event.token, &event.name, &event.json)
    });
}

/// Every page view's events go to `handler` from now on: the view's token, the event's name and its JSON payload.
pub fn on_page_event(handler: impl Fn(u64, &str, &str) + 'static) {
    PAGE_SINK.with_borrow_mut(|sink| *sink = Some(Box::new(handler)));
    unsafe { bay_shell_set_page_handler(Some(page_event)) };
}

/// A tab's page view: Chromium's (NNCoreWebView) or WebKit's (swift/WebKitPage.swift), used alike. It makes its tab once
/// it's in a window; the app places it with GPUI's native view element.
pub struct PageView(NonNull<c_void>);

macro_rules! page_forward {
    ($($method:ident($($arg:ident: $ty:ty),*) $(-> $ret:ty)? => $ffi:ident;)*) => {
        $(
            pub fn $method(&self, $($arg: $ty),*) $(-> $ret)? {
                unsafe { $ffi(self.0.as_ptr(), $($arg),*) }
            }
        )*
    };
}

macro_rules! page_reply {
    ($($method:ident => $ffi:ident;)*) => {
        $(
            pub fn $method(&self, done: impl FnOnce(Option<String>) + 'static) {
                unsafe { $ffi(self.0.as_ptr(), box_reply(done), str_reply) }
            }
        )*
    };
}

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
        let (profile, url, adopt, key) = (c(profile), url.map(c), adopt_id.map(c), c(transfer_key));
        NonNull::new(unsafe {
            bay_shell_page_new(
                token,
                webkit,
                profile.as_ptr(),
                as_ptr(&url),
                as_ptr(&adopt),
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

    page_forward! {
        set_swipe(back: bool, forward: bool, vertical: bool) => bay_shell_page_set_swipe;
        prepare_embed() => bay_shell_page_prepare_embed;
        set_visible(visible: bool) => bay_shell_page_set_visible;
        set_warm(warm: bool) => bay_shell_page_set_warm;
        set_peek_links(peek_links: bool) => bay_shell_page_set_peek_links;
        set_muted(muted: bool) => bay_shell_page_set_muted;
        zoom(direction: i32) => bay_shell_page_zoom;
        stop_finding(clear_selection: bool) => bay_shell_page_stop_finding;
        go_to_offset(offset: i32) => bay_shell_page_go_to_offset;
        set_zoom(factor: f64) => bay_shell_page_set_zoom;
        resolve_unresponsive(terminate: bool) => bay_shell_page_resolve_unresponsive;
        set_frozen(frozen: bool) => bay_shell_page_set_frozen;
        discard(unload: bool) => bay_shell_page_discard;
        is_discarded() -> bool => bay_shell_page_is_discarded;
    }

    pub fn load(&self, url: &str, user_initiated: bool) {
        let url = c(url);
        unsafe { bay_shell_page_load(self.0.as_ptr(), url.as_ptr(), user_initiated) }
    }

    /// "back", "forward", "reload", "reloadIgnoringCache", "stop", "focus", "print", "devTools" or "close".
    pub fn command(&self, command: &str) {
        let command = c(command);
        unsafe { bay_shell_page_command(self.0.as_ptr(), command.as_ptr()) }
    }

    pub fn find(&self, text: &str, forward: bool, find_next: bool) {
        let text = c(text);
        unsafe { bay_shell_page_find(self.0.as_ptr(), text.as_ptr(), forward, find_next) }
    }

    /// One of the page's own commands: "savePage", "systemPrint", "caretBrowsing"…
    pub fn run_page_command(&self, name: &str) {
        let name = c(name);
        unsafe { bay_shell_page_run_command(self.0.as_ptr(), name.as_ptr()) }
    }

    /// DevTools, at `panel` ("console", "inspect", "toggle") or where it was.
    pub fn dev_tools(&self, panel: Option<&str>) {
        let panel = panel.map(c);
        unsafe { bay_shell_page_dev_tools(self.0.as_ptr(), as_ptr(&panel)) }
    }

    /// Runs `code` in the page; `done` gets its JSON result (None when it failed), once, on the main thread.
    pub fn evaluate(&self, code: &str, done: impl FnOnce(Option<String>) + 'static) {
        let code = c(code);
        unsafe {
            bay_shell_page_evaluate(self.0.as_ptr(), code.as_ptr(), box_reply(done), str_reply)
        }
    }

    /// The page as painted, a JPEG at `scale`: JSON `{data, frame}`, or None when hidden, unpainted or hung.
    pub fn capture_picture(&self, scale: f64, done: impl FnOnce(Option<String>) + 'static) {
        unsafe {
            bay_shell_page_capture_picture(self.0.as_ptr(), scale, box_reply(done), str_reply)
        }
    }

    page_reply! {
        security_info => bay_shell_page_security_info;
        clear_site_data => bay_shell_page_clear_site_data;
        clear_site_data_and_cache => bay_shell_page_clear_site_cache;
        history => bay_shell_page_history;
    }
}

impl Drop for PageView {
    fn drop(&mut self) {
        unsafe { bay_shell_release(self.0.as_ptr()) }
    }
}

/// GETs `url` with no cookies or cache kept; `done` gets the body, or None when it failed or didn't answer 2xx.
pub fn fetch(url: &str, done: impl FnOnce(Option<String>) + 'static) {
    let url = c(url);
    unsafe { bay_shell_fetch(url.as_ptr(), box_reply(done), str_reply) }
}

/// Sends a request described as JSON with no cookies or cache kept; `done` gets `{status, headers, body}` or `{error}`.
pub fn request(json: &str, done: impl FnOnce(Option<String>) + 'static) {
    let json = c(json);
    unsafe { bay_shell_request(json.as_ptr(), box_reply(done), str_reply) }
}

/// [`request`] that can be cancelled: a cancelled one answers `{"error": "cancelled"}`. Main thread in and out.
pub fn request_cancellable(
    json: &str,
    done: impl FnOnce(Option<String>) + 'static,
) -> RequestToken {
    let json = c(json);
    RequestToken(unsafe {
        bay_shell_request_cancellable(json.as_ptr(), box_reply(done), str_reply)
    })
}

/// Cancels a request that may still run; one that finished is left alone. Main thread.
pub fn cancel_request(token: RequestToken) {
    unsafe { bay_shell_cancel_request(token.0) }
}

/// Clears the profile's data of these kinds ("history", "siteData", "cache") since `since` (ms; None: all time), in
/// both engines; `done` runs once they're done, false when Chromium couldn't clear its own.
pub fn clear_browsing_data(
    profile: &str,
    types: &[&str],
    since: Option<f64>,
    done: impl FnOnce(bool) + 'static,
) {
    let (owner, kinds) = (profile.to_owned(), serde_json::json!(types));
    let (profile, types) = (
        c(profile),
        c(&serde_json::to_string(types).unwrap_or_default()),
    );
    let ctx = box_reply(move |answer: Option<String>| {
        let cleared = answer.is_some();
        super::webkit::clear_browsing_data(&owner, kinds, since, move || done(cleared));
    });
    unsafe {
        bay_shell_clear_browsing_data(
            profile.as_ptr(),
            types.as_ptr(),
            since.unwrap_or(0.),
            ctx,
            str_reply,
        )
    }
}

/// Development: mouse events replayed in the window holding this NSView (a plain GPUI window's).
///
/// # Safety
/// `view` is a live NSView; main thread.
pub unsafe fn simulate_mouse_in_view(view: *mut c_void, steps: &str) {
    let steps = c(steps);
    unsafe { bay_shell_window_simulate_mouse(view, steps.as_ptr()) }
}

/// A trackpad tap (NNSwipe performHaptic): "alignment", "levelChange", else generic.
pub fn haptic(pattern: &str) {
    let pattern = c(pattern);
    unsafe { bay_shell_haptic(pattern.as_ptr()) }
}

/// The app's appearance: "light", "dark", or "auto" (the Mac's).
pub fn set_appearance(mode: &str) {
    let mode = c(mode);
    unsafe { bay_shell_set_appearance(mode.as_ptr()) }
}

/// Visit Anyway on a page the content blocker stopped on `host`: for this run, or kept. `done` gets an error, if any.
pub fn allow_blocked_page(host: &str, remember: bool, done: impl FnOnce(Option<String>) + 'static) {
    let host = c(host);
    unsafe {
        bay_shell_allow_blocked_page(host.as_ptr(), true, remember, box_reply(done), str_reply)
    }
}

/// The tab's page outlives its current view: parked under its id until the tab's next view takes it.
pub fn prepare_transfer(tab_id: &str) {
    let key = c(tab_id);
    unsafe { bay_shell_page_prepare_transfer(key.as_ptr()) }
}

/// The tab no longer wants the page it handed off: the parked page closes.
pub fn release_transfer(tab_id: &str) {
    let key = c(tab_id);
    unsafe { bay_shell_page_release_transfer(key.as_ptr()) }
}
