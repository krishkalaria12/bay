//! The keyboard in a page's list. The whole list is one stop for Tab; the arrows move through its rows, Return opens
//! the one they're on, and Tab again goes on to that row's own buttons.

use gpui::{App, FocusHandle, KeyDownEvent, Modifiers, ScrollHandle, Window, point, px};

/// What a key in the list asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ask {
    /// Another row, or the same at an end; with ⇧, what's between them too.
    Moved {
        extend: bool,
    },
    Open(Modifiers),
    Pick,
    Remove,
    All,
}

/// The row the arrows are on, by what it stands for, so rows that come and go don't move it.
#[derive(Default)]
struct Cursor {
    current: Option<String>,
    /// Where it was, for when that row goes.
    at: usize,
}

impl Cursor {
    fn at(&self, ids: &[String]) -> Option<usize> {
        let last = ids.len().checked_sub(1)?;
        // Asked on every frame, and it has rarely moved.
        if self.current.is_some() && ids.get(self.at) == self.current.as_ref() {
            return Some(self.at);
        }
        let same = self
            .current
            .as_ref()
            .and_then(|id| ids.iter().position(|i| i == id));
        Some(same.unwrap_or(self.at.min(last)))
    }

    fn put(&mut self, at: usize, ids: &[String]) {
        self.at = at;
        self.current = ids.get(at).cloned();
    }

    fn key(&mut self, key: &str, command: bool, ids: &[String]) -> bool {
        const PAGE: usize = 10;
        let (Some(at), Some(last)) = (self.at(ids), ids.len().checked_sub(1)) else {
            return false;
        };
        let to = match key {
            "down" if command => last,
            "up" if command => 0,
            "down" => (at + 1).min(last),
            "up" => at.saturating_sub(1),
            "home" => 0,
            "end" => last,
            "pagedown" => (at + PAGE).min(last),
            "pageup" => at.saturating_sub(PAGE),
            _ => return false,
        };
        self.put(to, ids);
        true
    }
}

pub struct ListKeys {
    focus: FocusHandle,
    cursor: Cursor,
    /// It moved since the list was last drawn.
    moved: bool,
}

impl ListKeys {
    pub fn new(cx: &mut App) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            cursor: Cursor::default(),
            moved: false,
        }
    }

    pub fn focus(&self) -> &FocusHandle {
        &self.focus
    }

    /// The row it's on: the same one as before, else the one now in its place.
    pub fn at(&self, ids: &[String]) -> Option<usize> {
        self.cursor.at(ids)
    }

    /// Puts it on a row that was clicked.
    pub fn put(&mut self, id: &str, ids: &[String]) {
        if let Some(at) = ids.iter().position(|i| i == id) {
            self.cursor.put(at, ids);
        }
    }

    /// The row to outline: the one it's on, while the keyboard is in the list and was used last.
    pub fn current(&mut self, ids: &[String], window: &Window, cx: &App) -> Option<usize> {
        let at = self.at(ids)?;
        self.cursor.put(at, ids);
        let using = window.last_input_was_keyboard() && self.focus.contains_focused(window, cx);
        using.then_some(at)
    }

    /// What the key asks for. Return and Space on a row's own button are that button's; an arrow there goes back to the
    /// rows.
    pub fn key(
        &mut self,
        event: &KeyDownEvent,
        ids: &[String],
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Ask> {
        let modifiers = event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        let command = modifiers.secondary(cx);
        if ids.is_empty() || (!self.focus.is_focused(window) && matches!(key, "enter" | "space")) {
            return None;
        }
        match key {
            "enter" => Some(Ask::Open(modifiers)),
            "space" => Some(Ask::Pick),
            "backspace" | "delete" => Some(Ask::Remove),
            "a" if command => Some(Ask::All),
            _ if self.cursor.key(key, command, ids) => {
                self.moved = true;
                window.focus(&self.focus, cx);
                Some(Ask::Moved {
                    extend: modifiers.shift,
                })
            }
            _ => None,
        }
    }

    /// Scrolls just far enough to show the row it moved to, with some of the next. `band` is a row's top and height.
    pub fn reveal(&mut self, scroll: &ScrollHandle, band: impl Fn(usize) -> (f32, f32)) {
        if !std::mem::take(&mut self.moved) {
            return;
        }
        let (top, height) = band(self.cursor.at);
        let view = f32::from(scroll.bounds().size.height);
        let now = -f32::from(scroll.offset().y);
        let (above, below) = (top - height, top + 2. * height - view);
        let to = if now > above {
            above.max(0.)
        } else {
            now.max(below)
        };
        scroll.set_offset(point(px(0.), px(-to)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arrows_keep_to_their_row_as_others_come_and_go() {
        let ids = |ids: &[&str]| -> Vec<String> { ids.iter().map(|i| (*i).to_owned()).collect() };
        let mut cursor = Cursor::default();
        let three = ids(&["a", "b", "c"]);
        assert!(cursor.key("down", false, &three));
        assert_eq!(cursor.at(&three), Some(1));
        assert_eq!(cursor.at(&ids(&["new", "a", "b", "c"])), Some(2));
        assert_eq!(cursor.at(&ids(&["a", "c"])), Some(1), "b went: c is there");
        assert!(cursor.key("down", true, &three));
        assert!(cursor.key("down", false, &three));
        assert_eq!(cursor.at(&three), Some(2), "it stops at the end");
        assert!(!cursor.key("x", false, &three));
        assert!(!cursor.key("down", false, &[]));
        assert_eq!(cursor.at(&[]), None);
    }
}
