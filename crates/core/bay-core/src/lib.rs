//! Bay mobile's shared core. The Swift (iOS) and Kotlin (Android) apps call it through UniFFI's generated bindings:
//! it owns everything that runs without a device (the browser store, persistence, sync, address input), and the apps
//! own the views, the page engines and the operating system.

uniffi::setup_scaffolding!("bay_core");

// The content blocker's C functions (crates/core/bay-adblock/include/bay_adblock.h) go out in this library on iOS.
#[cfg(feature = "adblock")]
pub use bay_adblock::ffi::*;

pub mod browser;
pub mod crashes;
pub mod disk;
pub mod excerpts;
pub mod i18n;
pub mod imports;
pub mod input;
pub mod js;
pub mod lifecycle;
pub mod logins;
pub mod onboarding;
pub mod portable_space;
pub mod reading;
pub mod settings;
pub mod shared_collection;
pub mod space_copy;
pub mod store;
pub mod sync;
pub mod tab_trail;
pub mod telemetry;
pub mod tidy_downloads;
pub mod translation;
pub mod unread;
pub mod wallpaper;

/// The core's version, as the apps show it in Settings › About and send with crash reports.
#[uniffi::export]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}
