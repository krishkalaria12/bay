//! Plugin contributions to the browser window. The host supplies live browser surfaces and mutations.
mod artwork;
mod service;
pub use service::*;
pub mod native;
pub mod panel;
pub mod settings;
pub mod toolbar;
