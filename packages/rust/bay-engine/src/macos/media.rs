//! Media's engine side (src/macos/media.mm): a page's media commands, Picture in Picture and screen-share answers, the
//! screen-share picker's switch, and Chrome's cast dialog, cast routes and tab capture. Main thread only.

use std::cell::RefCell;
use std::ffi::{CStr, CString, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};

use super::shell::PageView;

type EventHandler = unsafe extern "C" fn(*const c_char, *const c_char);
type Answer = unsafe extern "C" fn(*mut c_void, *const c_char);
type Done = unsafe extern "C" fn(*mut c_void, bool);

#[cfg(not(bay_engine_stub))]
unsafe extern "C" {
    fn bay_media_set_chrome_ui_handler(handler: EventHandler);
    fn bay_media_page_command(page: *mut c_void, action: *const c_char, seconds: f64);
    fn bay_media_page_request_pip(page: *mut c_void, context: *mut c_void, done: Done);
    fn bay_media_page_exit_pip(page: *mut c_void);
    fn bay_media_page_run_script(page: *mut c_void, code: *const c_char);
    fn bay_media_page_set_auto_pip(page: *mut c_void, on: bool);
    fn bay_media_page_resolve_display_media(
        page: *mut c_void,
        request_id: *const c_char,
        source_id: *const c_char,
    );
    fn bay_media_page_capture_source_id(page: *mut c_void) -> *mut c_char;
    fn bay_media_page_download_image(
        page: *mut c_void,
        url: *const c_char,
        max_pixels: i32,
        context: *mut c_void,
        done: Answer,
    );
    fn bay_media_set_display_media_picker(enabled: bool);
    fn bay_media_set_auto_pip_enabled(enabled: bool);
    fn bay_media_display_sources() -> *mut c_char;
    fn bay_media_cast_show(browser_id: i32) -> bool;
    fn bay_media_cast_start(dialog_id: i32, sink: *const c_char, mode: i32);
    fn bay_media_cast_stop(dialog_id: i32, route: *const c_char);
    fn bay_media_cast_close(dialog_id: i32);
    fn bay_media_cast_watch_routes(profile: *const c_char);
    fn bay_media_cast_terminate_route(route: *const c_char);
    fn bay_media_app_path(pid: i32) -> *mut c_char;
    fn bay_media_share_tab_instead(capturer: i32, target: i32) -> bool;
    fn bay_media_stop_capture(browser_id: i32) -> bool;
    fn free(pointer: *mut c_void);
}

#[cfg(bay_engine_stub)]
use stub::*;

/// Without the engine framework there is no media.
#[cfg(bay_engine_stub)]
mod stub {
    use std::ffi::{c_char, c_void};
    use std::ptr;

    pub(super) unsafe fn bay_media_set_chrome_ui_handler(_: super::EventHandler) {}
    pub(super) unsafe fn bay_media_page_command(_: *mut c_void, _: *const c_char, _: f64) {}
    pub(super) unsafe fn bay_media_page_request_pip(
        _: *mut c_void,
        context: *mut c_void,
        done: super::Done,
    ) {
        // SAFETY: the context the caller boxed; answering takes it back.
        unsafe { done(context, false) }
    }
    pub(super) unsafe fn bay_media_page_exit_pip(_: *mut c_void) {}
    pub(super) unsafe fn bay_media_page_run_script(_: *mut c_void, _: *const c_char) {}
    pub(super) unsafe fn bay_media_page_set_auto_pip(_: *mut c_void, _: bool) {}
    pub(super) unsafe fn bay_media_page_resolve_display_media(
        _: *mut c_void,
        _: *const c_char,
        _: *const c_char,
    ) {
    }
    pub(super) unsafe fn bay_media_page_capture_source_id(_: *mut c_void) -> *mut c_char {
        ptr::null_mut()
    }
    pub(super) unsafe fn bay_media_page_download_image(
        _: *mut c_void,
        _: *const c_char,
        _: i32,
        context: *mut c_void,
        done: super::Answer,
    ) {
        // SAFETY: as above.
        unsafe { done(context, ptr::null()) }
    }
    pub(super) unsafe fn bay_media_set_display_media_picker(_: bool) {}
    pub(super) unsafe fn bay_media_set_auto_pip_enabled(_: bool) {}
    pub(super) unsafe fn bay_media_display_sources() -> *mut c_char {
        ptr::null_mut()
    }
    pub(super) unsafe fn bay_media_cast_show(_: i32) -> bool {
        false
    }
    pub(super) unsafe fn bay_media_cast_start(_: i32, _: *const c_char, _: i32) {}
    pub(super) unsafe fn bay_media_cast_stop(_: i32, _: *const c_char) {}
    pub(super) unsafe fn bay_media_cast_close(_: i32) {}
    pub(super) unsafe fn bay_media_cast_watch_routes(_: *const c_char) {}
    pub(super) unsafe fn bay_media_cast_terminate_route(_: *const c_char) {}
    pub(super) unsafe fn bay_media_app_path(_: i32) -> *mut c_char {
        ptr::null_mut()
    }
    pub(super) unsafe fn bay_media_share_tab_instead(_: i32, _: i32) -> bool {
        false
    }
    pub(super) unsafe fn bay_media_stop_capture(_: i32) -> bool {
        false
    }
    pub(super) unsafe fn free(_: *mut c_void) {}
}

type EventSink = Box<dyn Fn(&str, &str)>;

thread_local! {
    static CHROME_UI_SINK: RefCell<Option<EventSink>> = const { RefCell::new(None) };
}

fn c(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

fn text(raw: *const c_char) -> String {
    if raw.is_null() {
        return String::new();
    }
    // SAFETY: a NUL-terminated string the glue keeps alive through the call.
    unsafe { CStr::from_ptr(raw) }
        .to_string_lossy()
        .into_owned()
}

fn owned(raw: *mut c_char) -> Option<String> {
    if raw.is_null() {
        return None;
    }
    let value = text(raw);
    // SAFETY: a strdup'd string from media.mm, freed once here.
    unsafe { free(raw.cast()) };
    Some(value)
}

fn id(value: i64) -> i32 {
    i32::try_from(value).unwrap_or(0)
}

unsafe extern "C" fn chrome_ui_event(name: *const c_char, json: *const c_char) {
    let (name, json) = (text(name), text(json));
    CHROME_UI_SINK.with(|sink| {
        if let Ok(sink) = sink.try_borrow()
            && let Some(sink) = sink.as_ref()
        {
            let _ = catch_unwind(AssertUnwindSafe(|| sink(&name, &json)));
        }
    });
}

/// Chrome's cast dialogs ("castDialog") and each profile's routes ("castRoutes") go to `handler` as JSON.
pub fn on_cast_event(handler: impl Fn(&str, &str) + 'static) {
    CHROME_UI_SINK.with_borrow_mut(|sink| *sink = Some(Box::new(handler)));
    // SAFETY: `chrome_ui_event` reads the sink this thread keeps.
    unsafe { bay_media_set_chrome_ui_handler(chrome_ui_event) };
}

/// Play, pause, a skip or a seek ("seekTo" with `seconds`) for the page's media session.
pub fn command(page: &PageView, action: &str, seconds: f64) {
    let action = c(action);
    // SAFETY: a live view, main thread; the string lives through the call.
    unsafe { bay_media_page_command(page.view().as_ptr(), action.as_ptr(), seconds) }
}

type PipReply = Box<dyn FnOnce(bool)>;

unsafe extern "C" fn pip_answered(context: *mut c_void, ok: bool) {
    // SAFETY: the context request_pip boxed, given back once.
    let done = unsafe { Box::from_raw(context as *mut PipReply) };
    let _ = catch_unwind(AssertUnwindSafe(move || done(ok)));
}

/// Asks the page to put its main video in Picture in Picture; `done` hears whether it did.
pub fn request_pip(page: &PageView, done: impl FnOnce(bool) + 'static) {
    let context = Box::into_raw(Box::new(Box::new(done) as PipReply)) as *mut c_void;
    // SAFETY: a live view, main thread; `pip_answered` takes the context back once.
    unsafe { bay_media_page_request_pip(page.view().as_ptr(), context, pip_answered) }
}

/// Takes the page's video back from Picture in Picture.
pub fn exit_pip(page: &PageView) {
    // SAFETY: a live view, main thread.
    unsafe { bay_media_page_exit_pip(page.view().as_ptr()) }
}

/// Runs a script in the page, its answer unheard.
pub fn run_script(page: &PageView, code: &str) {
    let code = c(code);
    // SAFETY: as command.
    unsafe { bay_media_page_run_script(page.view().as_ptr(), code.as_ptr()) }
}

/// Whether the page's video floats out when the user leaves it (NNCoreWebView autoPictureInPicture).
pub fn set_auto_pip(page: &PageView, on: bool) {
    // SAFETY: a live view, main thread.
    unsafe { bay_media_page_set_auto_pip(page.view().as_ptr(), on) }
}

/// Answers the page's request to share a screen: a source, or none.
pub fn resolve_display_media(page: &PageView, request_id: &str, source_id: Option<&str>) {
    let request_id = c(request_id);
    let source_id = source_id.map(c);
    // SAFETY: as command; a null source is none.
    unsafe {
        bay_media_page_resolve_display_media(
            page.view().as_ptr(),
            request_id.as_ptr(),
            source_id.as_ref().map_or(std::ptr::null(), |s| s.as_ptr()),
        )
    }
}

/// The page's capture id, for sharing its tab.
pub fn capture_source_id(page: &PageView) -> Option<String> {
    // SAFETY: a live view, main thread; a malloc'd string or null comes back.
    owned(unsafe { bay_media_page_capture_source_id(page.view().as_ptr()) })
}

type ImageReply = Box<dyn FnOnce(Option<String>)>;

unsafe extern "C" fn image_answered(context: *mut c_void, json: *const c_char) {
    // SAFETY: the context download_image boxed, given back once.
    let done = unsafe { Box::from_raw(context as *mut ImageReply) };
    let answer = (!json.is_null()).then(|| text(json));
    let _ = catch_unwind(AssertUnwindSafe(move || done(answer)));
}

/// An artwork fetched by the page's profile (a private one's stays in memory): JSON `{uri, width, height}`.
pub fn download_image(
    page: &PageView,
    url: &str,
    max_pixels: i32,
    done: impl FnOnce(Option<String>) + 'static,
) {
    let url = c(url);
    let context = Box::into_raw(Box::new(Box::new(done) as ImageReply)) as *mut c_void;
    // SAFETY: as command; `image_answered` takes the context back once.
    unsafe {
        bay_media_page_download_image(
            page.view().as_ptr(),
            url.as_ptr(),
            max_pixels,
            context,
            image_answered,
        )
    }
}

/// Pages' getDisplayMedia goes to the app's picker.
pub fn set_display_media_picker(enabled: bool) {
    // SAFETY: main thread.
    unsafe { bay_media_set_display_media_picker(enabled) }
}

/// Chrome's own automatic Picture in Picture (a call's window on a tab switch) follows the app's setting.
pub fn set_auto_pip_enabled(enabled: bool) {
    // SAFETY: main thread.
    unsafe { bay_media_set_auto_pip_enabled(enabled) }
}

/// The screens and windows a share can offer, as JSON (ScreenCaptureKit's: it may ask for Screen Recording).
pub fn display_sources() -> Option<String> {
    // SAFETY: main thread; a malloc'd string or null comes back.
    owned(unsafe { bay_media_display_sources() })
}

/// Opens Chrome's cast dialog for the tab of `browser_id`; false when the media router is off.
pub fn cast_show(browser_id: i64) -> bool {
    // SAFETY: main thread.
    unsafe { bay_media_cast_show(id(browser_id)) }
}

pub fn cast_start(dialog_id: i64, sink: &str, mode: u32) {
    let sink = c(sink);
    // SAFETY: main thread; the string lives through the call.
    unsafe { bay_media_cast_start(id(dialog_id), sink.as_ptr(), mode as i32) }
}

pub fn cast_stop(dialog_id: i64, route: &str) {
    let route = c(route);
    // SAFETY: as cast_start.
    unsafe { bay_media_cast_stop(id(dialog_id), route.as_ptr()) }
}

pub fn cast_close(dialog_id: i64) {
    // SAFETY: main thread.
    unsafe { bay_media_cast_close(id(dialog_id)) }
}

/// The engine reports the profile's cast routes from now on.
pub fn cast_watch_routes(profile: &str) {
    let profile = c(profile);
    // SAFETY: as cast_start.
    unsafe { bay_media_cast_watch_routes(profile.as_ptr()) }
}

/// Ends a route a profile casts on.
pub fn terminate_cast_route(route: &str) {
    let route = c(route);
    // SAFETY: as cast_start.
    unsafe { bay_media_cast_terminate_route(route.as_ptr()) }
}

/// The bundle of the running app with this process id.
pub fn app_path(pid: i64) -> Option<String> {
    // SAFETY: main thread; a malloc'd string or null comes back.
    owned(unsafe { bay_media_app_path(id(pid)) })
}

/// Moves the capturer's tab share to the tab of `target`; true when it did.
pub fn share_tab_instead(capturer: i64, target: i64) -> bool {
    // SAFETY: main thread.
    unsafe { bay_media_share_tab_instead(id(capturer), id(target)) }
}

/// Ends the capture of the tab of `browser_id`.
pub fn stop_capture(browser_id: i64) -> bool {
    // SAFETY: main thread.
    unsafe { bay_media_stop_capture(id(browser_id)) }
}
