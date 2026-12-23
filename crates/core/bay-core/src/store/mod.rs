//! The browser store: the browsing state, every change to it, and reading it back from disk.

pub mod bookmarks;
mod close;
mod edit;
mod feeds;
mod grid;
mod pairs;
pub use close::TabClose;
pub use edit::TabEdit;
pub mod handle;
pub mod importing;
pub mod model;
pub mod parse;
mod pins;
pub mod portable;
pub mod types;

pub use model::{Action, reduce};
pub use types::*;
