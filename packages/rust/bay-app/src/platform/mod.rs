//! Host operations used by the shared app orchestration.
//!
//! Keep native handles, GPUI attachment and OS services in the selected adapter. There is no
//! fallback host: Windows/Linux must implement these operations before enabling the app there.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(crate) use macos::*;
