//! Host operations used by the shared app orchestration.
//!
//! Keep native handles, GPUI attachment and OS services in the selected adapter. There is no
//! fallback host: Windows/Linux must implement these operations before enabling the app there.
//!
//! `data_dir` selects documents through `DataDir::from_host`. A Chromium adapter must receive
//! `bay::DocumentStore::DefaultDirectory()` after Chromium's user-data path and `BAY_DATA_DIR`
//! handling, then supply that exact root with no further override. On macOS, `BAY_DATA_DIR` names
//! the document folder directly. Rust must not derive a new Windows/Linux profile path.

pub mod hosted;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(crate) use macos::*;
