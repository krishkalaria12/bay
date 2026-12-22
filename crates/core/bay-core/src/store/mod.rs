//! The browser store: the browsing state, every change to it, and reading it back from disk.

pub mod bookmarks;
mod close;
mod edit;
mod grid;
pub use close::TabClose;
pub use edit::TabEdit;
pub mod handle;
pub mod importing;
pub mod model;
pub mod parse;
mod pins;
pub mod types;

pub use model::{Action, reduce};
pub use types::*;
