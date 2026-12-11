//! A standalone page cropped to an Easel capture's source rectangle.

use std::ffi::{CString, c_char, c_void};
use std::ptr::NonNull;

#[cfg(not(bay_engine_stub))]
unsafe extern "C" {
    fn bay_easel_live_new(spec: *const c_char) -> *mut c_void;
    fn bay_easel_live_release(view: *mut c_void);
}

#[cfg(bay_engine_stub)]
unsafe fn bay_easel_live_new(_: *const c_char) -> *mut c_void {
    std::ptr::null_mut()
}
#[cfg(bay_engine_stub)]
unsafe fn bay_easel_live_release(_: *mut c_void) {}

pub struct LiveClip(NonNull<c_void>);

impl LiveClip {
    pub fn new(spec: &serde_json::Value) -> Option<Self> {
        let spec = CString::new(spec.to_string()).ok()?;
        // SAFETY: main thread; the native container copies the spec and returns a retained view.
        NonNull::new(unsafe { bay_easel_live_new(spec.as_ptr()) }).map(Self)
    }

    pub fn view(&self) -> NonNull<c_void> {
        self.0
    }
}

impl Drop for LiveClip {
    fn drop(&mut self) {
        // SAFETY: balances the retained container; GPUI holds its own reference while attached.
        unsafe { bay_easel_live_release(self.0.as_ptr()) }
    }
}
