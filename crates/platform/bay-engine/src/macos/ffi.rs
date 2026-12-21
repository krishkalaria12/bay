//! Shared macOS FFI helpers, callback trampolines, and `extern_or_stub!` declarations.

use std::cell::RefCell;
use std::ffi::{CStr, CString, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::thread::LocalKey;

pub(super) type StrReply = unsafe extern "C" fn(*mut c_void, *const c_char);
pub(super) type BoolReply = unsafe extern "C" fn(*mut c_void, bool);
pub(super) type PairHandler = unsafe extern "C" fn(*const c_char, *const c_char);
pub(super) type SinkSlot<F> = RefCell<Option<Box<F>>>;
pub(super) type TextSink = SinkSlot<dyn Fn(&str, &str)>;

unsafe extern "C" {
    fn free(pointer: *mut c_void);
}

#[cfg(bay_engine_stub)]
pub(super) trait StubDefault {
    fn stub_default() -> Self;
}

#[cfg(bay_engine_stub)]
impl StubDefault for () {
    fn stub_default() {}
}
#[cfg(bay_engine_stub)]
impl StubDefault for bool {
    fn stub_default() -> bool {
        false
    }
}
#[cfg(bay_engine_stub)]
impl StubDefault for i32 {
    fn stub_default() -> i32 {
        0
    }
}
#[cfg(bay_engine_stub)]
impl StubDefault for u64 {
    fn stub_default() -> u64 {
        0
    }
}
#[cfg(bay_engine_stub)]
impl StubDefault for f64 {
    fn stub_default() -> f64 {
        0.0
    }
}
#[cfg(bay_engine_stub)]
impl<T> StubDefault for *mut T {
    fn stub_default() -> *mut T {
        ptr::null_mut()
    }
}
#[cfg(bay_engine_stub)]
impl<T> StubDefault for *const T {
    fn stub_default() -> *const T {
        ptr::null()
    }
}

#[cfg(bay_engine_stub)]
macro_rules! stub_body {
    () => {
        $crate::macos::ffi::StubDefault::stub_default()
    };
    ($body:expr) => {
        $body
    };
}
#[cfg(bay_engine_stub)]
pub(super) use stub_body;

/// Declares native `extern "C"` functions, and generates matching `#[cfg(bay_engine_stub)]` stand-ins
/// returning `StubDefault` (or an explicit `= expr`) when built without the NNCore framework.
macro_rules! extern_or_stub {
    (
        $(
            fn $name:ident ( $($arg:ident : $ty:ty),* $(,)? ) $(-> $ret:ty)? $(= $stub:expr)?;
        )*
    ) => {
        #[cfg(not(bay_engine_stub))]
        unsafe extern "C" {
            $(fn $name($($arg: $ty),*) $(-> $ret)?;)*
        }
        $(
            #[cfg(bay_engine_stub)]
            #[allow(clippy::too_many_arguments, unused_variables)]
            unsafe fn $name($($arg: $ty),*) $(-> $ret)? {
                $crate::macos::ffi::stub_body!($($stub)?)
            }
        )*
    };
}
pub(super) use extern_or_stub;

pub(super) fn c(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

pub(super) fn as_ptr(text: &Option<CString>) -> *const c_char {
    text.as_ref().map_or(ptr::null(), |s| s.as_ptr())
}

pub(super) fn text(raw: *const c_char) -> String {
    if raw.is_null() {
        return String::new();
    }
    // SAFETY: NUL-terminated UTF-8 string valid for the call.
    unsafe { CStr::from_ptr(raw) }
        .to_string_lossy()
        .into_owned()
}

pub(super) fn owned(raw: *mut c_char) -> Option<String> {
    if raw.is_null() {
        return None;
    }
    let value = text(raw);
    // SAFETY: strdup/malloc'd string from the native bridge, freed once here.
    unsafe { free(raw.cast()) };
    Some(value)
}

pub(super) fn owned_json(raw: *mut c_char) -> Option<serde_json::Value> {
    owned(raw).and_then(|s| serde_json::from_str(&s).ok())
}

pub(super) fn owned_bytes(raw: *mut u8, length: usize) -> Option<Vec<u8>> {
    if raw.is_null() {
        return None;
    }
    // SAFETY: malloc'd buffer of `length` bytes from the native bridge, copied and freed once here.
    let bytes = unsafe { std::slice::from_raw_parts(raw, length) }.to_vec();
    unsafe { free(raw.cast()) };
    Some(bytes)
}

type Boxed<T> = Box<dyn FnOnce(T)>;

pub(super) fn box_reply<T: 'static>(done: impl FnOnce(T) + 'static) -> *mut c_void {
    Box::into_raw(Box::new(Box::new(done) as Boxed<T>)).cast()
}

pub(super) unsafe extern "C" fn str_reply(context: *mut c_void, raw: *const c_char) {
    // SAFETY: `context` was created by `box_reply::<Option<String>>` and is invoked once.
    let done = unsafe { Box::from_raw(context.cast::<Boxed<Option<String>>>()) };
    let answer = (!raw.is_null()).then(|| text(raw));
    let _ = catch_unwind(AssertUnwindSafe(move || done(answer)));
}

pub(super) unsafe extern "C" fn json_reply(context: *mut c_void, raw: *const c_char) {
    // SAFETY: `context` was created by `box_reply::<serde_json::Value>` and is invoked once.
    let done = unsafe { Box::from_raw(context.cast::<Boxed<serde_json::Value>>()) };
    let value = (!raw.is_null())
        .then(|| serde_json::from_str(&text(raw)).ok())
        .flatten()
        .unwrap_or(serde_json::Value::Null);
    let _ = catch_unwind(AssertUnwindSafe(move || done(value)));
}

pub(super) unsafe extern "C" fn bool_reply(context: *mut c_void, value: bool) {
    // SAFETY: `context` was created by `box_reply::<bool>` and is invoked once.
    let done = unsafe { Box::from_raw(context.cast::<Boxed<bool>>()) };
    let _ = catch_unwind(AssertUnwindSafe(move || done(value)));
}

pub(super) fn dispatch_sink<F: ?Sized>(
    slot: &'static LocalKey<RefCell<Option<Box<F>>>>,
    call: impl FnOnce(&F),
) {
    slot.with(|sink| {
        if let Ok(sink) = sink.try_borrow()
            && let Some(sink) = sink.as_deref()
        {
            let _ = catch_unwind(AssertUnwindSafe(|| call(sink)));
        }
    });
}
