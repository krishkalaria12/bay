//! The desktop app's engine: Chromium (NNCore on macOS) started, its windows and tabs, and the routing that lets the
//! UI hear a window's input before the page does. docs/gpui-desktop-plan.html, decision D4.
//!
//! NNCore's windows and tabs come through its Objective-C API and the app's host glue (`macos`); its services, the
//! versioned C interface `bay_engine_api` describes, through the glue's engine bridge (`macos::NativeEngine`).

pub use bay_engine_api as api;

#[cfg(target_os = "macos")]
pub mod macos;
