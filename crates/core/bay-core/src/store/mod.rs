//! The browser store: the browsing state, every change to it, and reading it back from disk.

pub mod bookmarks;
mod cards;
mod clear;
mod close;
mod edit;
mod feeds;
mod grid;
mod pairs;
pub use cards::{CardTitle, TabGridPlacement, card_titles, tab_grid_columns, tab_grid_placement};
pub use clear::{ClearChoice, ClearKind, ClearRange, EngineClear, clear_choice};
pub use close::TabClose;
pub use edit::TabEdit;
pub mod handle;
pub mod importing;
pub mod model;
pub mod parse;
mod pins;
pub mod portable;
mod private;
pub(crate) mod removal;
mod revisions;
mod space_copy;
mod spaces;
mod start;
pub mod types;

pub use model::{Action, reduce};
pub use private::{PRIVATE_SPACE_ID, PrivateSide};
pub use removal::{ListedKind, ListedRemoval};
pub use revisions::StoreRevisions;
pub use space_copy::SpaceCopyUndo;
pub use spaces::{SpaceSummary, space_letter};
pub use start::{DevicePages, PageOffer, device_pages};
pub use types::*;

#[cfg(test)]
pub(crate) fn test_store() -> (tempfile::TempDir, std::sync::Arc<handle::BrowserStore>) {
    let dir = tempfile::tempdir().unwrap();
    let store = handle::BrowserStore::open(dir.path().to_string_lossy().into(), "first".into(), 0);
    (dir, store)
}

#[cfg(test)]
fn start_store() -> (tempfile::TempDir, std::sync::Arc<handle::BrowserStore>) {
    let dir = tempfile::tempdir().unwrap();
    let store = handle::BrowserStore::open(dir.path().to_str().unwrap().into(), "start".into(), 1);
    (dir, store)
}
