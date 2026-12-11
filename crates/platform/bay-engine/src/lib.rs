//! The desktop app's engine: Chromium (NNCore on macOS) started, its windows and tabs, and the routing that lets the
//! UI hear a window's input before the page does. docs/gpui-desktop-plan.html, decision D4.
//!
//! Portable host values and event decoding live in [`host`]. NNCore's windows and tabs come through its Objective-C
//! API and the app's host glue (`macos`); its services, the versioned C interface `bay_engine_api` describes, through
//! the glue's engine bridge (`macos::NativeEngine`).

pub use bay_engine_api as api;

pub mod host;

#[cfg(target_os = "macos")]
pub mod macos;

#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    feature = "chromium-host-tests"
))]
pub mod chromium;
