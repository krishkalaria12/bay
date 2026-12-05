//! Capture's pictures (src/macos/capture.mm): the page's, taken by the engine over CDP (NNCoreWebView captureImage),
//! and what Capture.swift and QuoteCard.swift do with them: the clipboard, Portrait's frame, Mark Up's marks, quote
//! cards. Pictures come back as `{path, width, height}` JSON, written to the temporary folder's Bay Captures. Main
//! thread only.

use std::ffi::{CStr, CString, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};

use super::shell::PageView;

type Answer = unsafe extern "C" fn(*mut c_void, *const c_char);

#[cfg(not(bay_engine_stub))]
unsafe extern "C" {
    fn bay_capture_page_image(
        page: *mut c_void,
        options: *const c_char,
        context: *mut c_void,
        done: Answer,
    );
    fn bay_capture_page_screenshot(page: *mut c_void, context: *mut c_void, done: Answer);
    fn bay_capture_backing_scale(page: *mut c_void) -> f64;
    fn bay_capture_copy_image(path: *const c_char) -> bool;
    fn bay_capture_copy_png(base64: *const c_char) -> bool;
    fn bay_capture_portrait(path: *const c_char, colors: *const c_char, dark: bool) -> *mut c_char;
    fn bay_capture_markup(
        path: *const c_char,
        marks: *const c_char,
        pixels_per_point: f64,
    ) -> *mut c_char;
    fn bay_capture_preview_from_baseline(
        source: *const u8,
        length: usize,
        source_width: u32,
        source_height: u32,
        width: u32,
        height: u32,
    ) -> *mut c_void;
    fn bay_capture_preview_prepare(
        source: *const u8,
        length: usize,
        source_width: u32,
        source_height: u32,
        width: u32,
        height: u32,
        out: *mut u8,
        out_length: usize,
    ) -> bool;
    fn bay_capture_preview_draw(
        preview: *mut c_void,
        marks: *const c_char,
        pixels_per_point: f64,
        out: *mut u8,
        length: usize,
    ) -> bool;
    fn bay_capture_preview_drop(preview: *mut c_void);
    fn bay_capture_quote_card(
        text: *const c_char,
        title: *const c_char,
        url: *const c_char,
        colors: *const c_char,
        dark: bool,
    ) -> *mut c_char;
    fn bay_capture_copy_quote(path: *const c_char, url: *const c_char) -> bool;
    fn free(pointer: *mut c_void);
}

#[cfg(bay_engine_stub)]
use stub::*;

/// Without the engine framework nothing is captured.
#[cfg(bay_engine_stub)]
mod stub {
    use std::ffi::{c_char, c_void};
    use std::ptr;

    pub(super) unsafe fn bay_capture_preview_from_baseline(
        _: *const u8,
        _: usize,
        _: u32,
        _: u32,
        _: u32,
        _: u32,
    ) -> *mut c_void {
        ptr::null_mut()
    }
    #[expect(clippy::too_many_arguments, reason = "matches the native capture FFI")]
    pub(super) unsafe fn bay_capture_preview_prepare(
        _: *const u8,
        _: usize,
        _: u32,
        _: u32,
        _: u32,
        _: u32,
        _: *mut u8,
        _: usize,
    ) -> bool {
        false
    }
    pub(super) unsafe fn bay_capture_preview_draw(
        _: *mut c_void,
        _: *const c_char,
        _: f64,
        _: *mut u8,
        _: usize,
    ) -> bool {
        false
    }
    pub(super) unsafe fn bay_capture_preview_drop(_: *mut c_void) {}

    pub(super) unsafe fn bay_capture_page_image(
        _: *mut c_void,
        _: *const c_char,
        context: *mut c_void,
        done: super::Answer,
    ) {
        // SAFETY: the context is the reply the caller boxed; answering takes it back.
        unsafe { done(context, ptr::null()) }
    }
    pub(super) unsafe fn bay_capture_page_screenshot(
        _: *mut c_void,
        context: *mut c_void,
        done: super::Answer,
    ) {
        // SAFETY: as above.
        unsafe { done(context, ptr::null()) }
    }
    pub(super) unsafe fn bay_capture_backing_scale(_: *mut c_void) -> f64 {
        2.
    }
    pub(super) unsafe fn bay_capture_copy_image(_: *const c_char) -> bool {
        false
    }
    pub(super) unsafe fn bay_capture_copy_png(_: *const c_char) -> bool {
        false
    }
    pub(super) unsafe fn bay_capture_portrait(
        _: *const c_char,
        _: *const c_char,
        _: bool,
    ) -> *mut c_char {
        ptr::null_mut()
    }
    pub(super) unsafe fn bay_capture_markup(
        _: *const c_char,
        _: *const c_char,
        _: f64,
    ) -> *mut c_char {
        ptr::null_mut()
    }
    pub(super) unsafe fn bay_capture_quote_card(
        _: *const c_char,
        _: *const c_char,
        _: *const c_char,
        _: *const c_char,
        _: bool,
    ) -> *mut c_char {
        ptr::null_mut()
    }
    pub(super) unsafe fn bay_capture_copy_quote(_: *const c_char, _: *const c_char) -> bool {
        false
    }
    pub(super) unsafe fn free(_: *mut c_void) {}
}

type Reply = Box<dyn FnOnce(Option<String>)>;

unsafe extern "C" fn answered(context: *mut c_void, text: *const c_char) {
    // SAFETY: the context `boxed` made, given back once.
    let done = unsafe { Box::from_raw(context as *mut Reply) };
    let answer = (!text.is_null()).then(|| {
        // SAFETY: a NUL-terminated string the glue keeps alive through the call.
        unsafe { CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned()
    });
    let _ = catch_unwind(AssertUnwindSafe(move || done(answer)));
}

fn boxed(done: impl FnOnce(Option<String>) + 'static) -> *mut c_void {
    Box::into_raw(Box::new(Box::new(done) as Reply)) as *mut c_void
}

fn c(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

fn owned(raw: *mut c_char) -> Option<String> {
    if raw.is_null() {
        return None;
    }
    // SAFETY: a strdup'd NUL-terminated string from capture.mm, freed once here.
    let text = unsafe { CStr::from_ptr(raw) }
        .to_string_lossy()
        .into_owned();
    // SAFETY: as above.
    unsafe { free(raw.cast()) };
    Some(text)
}

fn json(raw: *mut c_char) -> Option<serde_json::Value> {
    owned(raw).and_then(|t| serde_json::from_str(&t).ok())
}

/// The page's picture (captureImage): `options` are `{clip?, beyond?, fullPage?, pixelRatio}`; `done` gets
/// `{path, width, height}`, or None when the page didn't paint in time (20 s).
pub fn page_image(
    page: &PageView,
    options: &serde_json::Value,
    done: impl FnOnce(Option<serde_json::Value>) + 'static,
) {
    let options = c(&options.to_string());
    let context = boxed(move |text| done(text.and_then(|t| serde_json::from_str(&t).ok())));
    // SAFETY: a live view, main thread; `answered` takes the context back once.
    unsafe { bay_capture_page_image(page.view().as_ptr(), options.as_ptr(), context, answered) }
}

/// The page as it's shown, a PNG at the screen's scale, as base64 (captureScreenshot); None after 3 s.
pub fn page_screenshot(page: &PageView, done: impl FnOnce(Option<String>) + 'static) {
    // SAFETY: as page_image.
    unsafe { bay_capture_page_screenshot(page.view().as_ptr(), boxed(done), answered) }
}

/// The page's pixels per point: its screen's scale.
pub fn backing_scale(page: &PageView) -> f64 {
    // SAFETY: a live view, main thread.
    unsafe { bay_capture_backing_scale(page.view().as_ptr()) }
}

/// The picture at `path` on the clipboard, as PNG and TIFF.
pub fn copy_image(path: &str) -> bool {
    let path = c(path);
    // SAFETY: main thread; the string lives through the call.
    unsafe { bay_capture_copy_image(path.as_ptr()) }
}

/// A base64 PNG on the clipboard (the developer's screenshot).
pub fn copy_png(base64: &str) -> bool {
    let base64 = c(base64);
    // SAFETY: as copy_image.
    unsafe { bay_capture_copy_png(base64.as_ptr()) }
}

/// Portrait's framed picture of `path` on a gradient of `colors` (hex): `{path, width, height}`.
pub fn portrait(path: &str, colors: &[String], dark: bool) -> Option<serde_json::Value> {
    let (path, colors) = (
        c(path),
        c(&serde_json::to_string(colors).unwrap_or_default()),
    );
    // SAFETY: main thread; the strings live through the call; a malloc'd string or null comes back.
    json(unsafe { bay_capture_portrait(path.as_ptr(), colors.as_ptr(), dark) })
}

/// The picture with Mark Up's `marks` (bay-runtime capture::markup JSON) drawn on at full size: `{path, width,
/// height}`.
pub fn markup(path: &str, marks: &str, pixels_per_point: f64) -> Option<serde_json::Value> {
    let (path, marks) = (c(path), c(marks));
    // SAFETY: as portrait.
    json(unsafe { bay_capture_markup(path.as_ptr(), marks.as_ptr(), pixels_per_point) })
}

/// Owned premultiplied viewport pixels prepared off the UI thread; no source pointer is retained.
pub struct PreparedMarkupPreview {
    bytes: Vec<u8>,
    source_size: (u32, u32),
    size: (u32, u32),
}

impl PreparedMarkupPreview {
    pub fn new(source: &[u8], source_size: (u32, u32), size: (u32, u32)) -> Option<Self> {
        if size.0 == 0
            || size.1 == 0
            || size.0 > 2048
            || size.1 > 2048
            || u64::from(size.0) * u64::from(size.1) > 2_097_152
        {
            return None;
        }
        let mut bytes = vec![0; size.0 as usize * size.1 as usize * 4];
        // SAFETY: Core Graphics only, confined to this call. Source/output slices live throughout and are not retained.
        let ok = unsafe {
            bay_capture_preview_prepare(
                source.as_ptr(),
                source.len(),
                source_size.0,
                source_size.1,
                size.0,
                size.1,
                bytes.as_mut_ptr(),
                bytes.len(),
            )
        };
        ok.then_some(Self {
            bytes,
            source_size,
            size,
        })
    }
}

/// A main-thread, display-sized Mark Up surface sharing the export compositor, without PNG or file work per frame.
pub struct MarkupPreview {
    raw: std::ptr::NonNull<c_void>,
    size: (u32, u32),
    _main: std::marker::PhantomData<std::rc::Rc<()>>,
}

impl MarkupPreview {
    pub fn new(prepared: PreparedMarkupPreview) -> Option<Self> {
        let PreparedMarkupPreview {
            bytes,
            source_size,
            size,
        } = prepared;
        // SAFETY: main thread; copies owned viewport bytes and returns null for unsupported sizes. No pointer is retained.
        let raw = std::ptr::NonNull::new(unsafe {
            bay_capture_preview_from_baseline(
                bytes.as_ptr(),
                bytes.len(),
                source_size.0,
                source_size.1,
                size.0,
                size.1,
            )
        })?;
        Some(Self {
            raw,
            size,
            _main: std::marker::PhantomData,
        })
    }

    /// Straight-alpha BGRA pixels in the same order as the exported image.
    pub fn draw(&mut self, marks: &str, pixels_per_point: f64) -> Option<Vec<u8>> {
        let mut bytes = vec![0; self.size.0 as usize * self.size.1 as usize * 4];
        let marks = c(marks);
        // SAFETY: the live surface's dimensions set exactly this output buffer's length; no pointer is retained.
        unsafe {
            bay_capture_preview_draw(
                self.raw.as_ptr(),
                marks.as_ptr(),
                pixels_per_point,
                bytes.as_mut_ptr(),
                bytes.len(),
            )
        }
        .then_some(bytes)
    }
}

impl Drop for MarkupPreview {
    fn drop(&mut self) {
        // SAFETY: this uniquely owned main-thread handle is dropped once.
        unsafe { bay_capture_preview_drop(self.raw.as_ptr()) }
    }
}

/// A quote card rendered at 2×: `{path, width, height}`, or None when the text can't go on one.
pub fn quote_card(
    text: &str,
    title: &str,
    url: &str,
    colors: &[String],
    dark: bool,
) -> Option<serde_json::Value> {
    let (text, title, url) = (c(text), c(title), c(url));
    let colors = c(&serde_json::to_string(colors).unwrap_or_default());
    // SAFETY: as portrait.
    json(unsafe {
        bay_capture_quote_card(
            text.as_ptr(),
            title.as_ptr(),
            url.as_ptr(),
            colors.as_ptr(),
            dark,
        )
    })
}

/// A quote card's picture and its link to the passage on the clipboard, as one item.
pub fn copy_quote(path: &str, url: &str) -> bool {
    let (path, url) = (c(path), c(url));
    // SAFETY: as copy_image.
    unsafe { bay_capture_copy_quote(path.as_ptr(), url.as_ptr()) }
}
