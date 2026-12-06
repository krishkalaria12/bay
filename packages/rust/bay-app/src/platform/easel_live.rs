//! Live easel clips: a page region shown live inside an easel.

#[cfg(target_os = "macos")]
pub(crate) use bay_engine::macos::easel_live::*;

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) use unsupported::*;

/// Live clips are native page views placed inside the easel; Windows/Linux place pages only through the hosted
/// window's page list, which has no clip yet. The easel shows the clip's still image instead.
#[cfg(any(target_os = "windows", target_os = "linux"))]
mod unsupported {
    use std::ffi::c_void;
    use std::ptr::NonNull;

    pub(crate) enum LiveClip {}

    impl LiveClip {
        pub(crate) fn new(_spec: &serde_json::Value) -> Option<Self> {
            None
        }

        pub(crate) fn view(&self) -> NonNull<c_void> {
            match *self {}
        }
    }
}
