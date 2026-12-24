//! The action list the command bar and the downloads panel share.

use crate::text_input::TextInput;
use bay_runtime::palette_menu::{PaletteAction, by_hint, matching, step};
use gpui::{App, Entity};

/// A palette menu's actions, the one picked, and the search field that narrows them (the command bar's and the
/// downloads panel's).
pub struct MenuList {
    pub actions: Vec<PaletteAction>,
    pub selected: usize,
    pub field: Entity<TextInput>,
}

impl MenuList {
    pub fn new(actions: Vec<PaletteAction>, field: Entity<TextInput>) -> Self {
        Self {
            actions,
            selected: 0,
            field,
        }
    }

    /// The actions the search leaves.
    pub fn shown(&self, cx: &App) -> Vec<PaletteAction> {
        matching(&self.actions, self.field.read(cx).text())
            .into_iter()
            .cloned()
            .collect()
    }

    pub fn step(&mut self, delta: isize, cx: &App) {
        self.selected = step(self.selected, self.shown(cx).len(), delta);
    }

    /// The action ↩ runs.
    pub fn current(&self, cx: &App) -> Option<PaletteAction> {
        let shown = self.shown(cx);
        shown
            .get(self.selected.min(shown.len().saturating_sub(1)))
            .cloned()
    }

    /// The action a key's hint names, and the search it was pressed with.
    pub fn hinted(&self, hint: &str, cx: &App) -> (Option<PaletteAction>, bool) {
        let query = self.field.read(cx).text();
        (
            by_hint(&self.actions, hint, query).cloned(),
            query.is_empty(),
        )
    }
}
