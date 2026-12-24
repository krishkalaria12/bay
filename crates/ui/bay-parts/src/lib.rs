//! What more than one of Bay's screens draws or does. A screen's crate uses these, bay-widgets, bay-host and
//! bay-platform, and never another screen's (`cargo xtask layers`).

pub mod downloads;
pub mod drawing;
pub mod file_presence;
pub mod image_drag;
pub mod import;
pub mod page;
pub mod share;
pub mod tidy_name;
