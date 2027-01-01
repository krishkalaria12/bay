//! The sheets and panels a browser window shows over its page, as the shell holds them until they close.

use bay_runtime::bookmark_dialog::DialogRequest;

#[derive(Default)]
pub struct Sheets {
    pub space: Option<SpaceEdit>,
    /// The bookmark sheet or panel.
    pub bookmark: Option<DialogRequest>,
}

/// The space panel `window` shows: for `space`, opening `at_look`, or for a new one.
#[derive(Clone)]
pub struct SpaceEdit {
    pub window: String,
    pub space: Option<String>,
    pub at_look: bool,
}

impl SpaceEdit {
    pub fn new_space(window: String) -> Self {
        Self {
            window,
            space: None,
            at_look: false,
        }
    }
}
