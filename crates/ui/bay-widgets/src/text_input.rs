//! A text field with IME support, taken from GPUI's own example (gpui's examples/input.rs,
//! Apache-2.0): marked text (IME), selection, the clipboard and the usual editing keys. It can be multi-line (a
//! TextInput with `multiline`: wrapped rows, ↩ for a new line, ⌘↩ submits) or masked (`secureTextEntry`: bullets,
//! no copying).

use std::ops::Range;

mod display;
mod element;
mod layout;

pub use element::shifted_runs;
#[doc(hidden)]
pub use layout::{OVERSCAN as LAYOUT_OVERSCAN, ShapeKey, TextLayout, WrapKey};

use gpui::{
    App, Bounds, Context, CursorStyle, EntityInputHandler, FocusHandle, Focusable, KeyBinding,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollEvent,
    SharedString, UTF16Selection, Window, actions, div, point, prelude::*, px,
};
use unicode_segmentation::*;

actions!(
    text_input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        SelectAll,
        Home,
        End,
        ShowCharacterPalette,
        Paste,
        Cut,
        Copy,
        Undo,
        Redo,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        SelectHome,
        SelectEnd,
        DeleteWordBack,
        DeleteToStart,
        Newline,
        Up,
        Down,
        SelectUp,
        SelectDown,
        Submit,
    ]
);

/// What the field tells its owner: the person changed the text (not `set_text` or `reset`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextChanged;

/// An IME committed its marked text without replacing the field contents.
pub struct CompositionCommitted;

/// A multi-line field's ⌘↩ (its owner saves, as a sheet's default button).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextSubmitted;

pub struct TextInput {
    focus_handle: FocusHandle,
    content: SharedString,
    content_rev: u64,
    content_is_ascii: bool,
    placeholder: SharedString,
    placeholder_rev: u64,
    accessibility_label: Option<SharedString>,
    placeholder_color: Option<gpui::Hsla>,
    placeholder_offset_y: f32,
    tab_navigation: bool,
    text_size: f32,
    metrics: Option<(f32, f32)>,
    tracking: f32,
    height_bounds: Option<(f32, f32)>,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    /// Cached wrapped row ranges and viewport-windowed shaped lines.
    layout: layout::TextLayout,
    last_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
    masked: bool,
    /// Rows shown: 1 for a one-line field.
    rows: usize,
    scroll_x: Pixels,
    scroll_y: Pixels,
    /// The next draw scrolls the caret into view.
    reveal_cursor: bool,
    /// The column ↑ and ↓ keep while they repeat.
    goal_x: Option<Pixels>,
    /// The caret's and the selection's colours, when the field takes the theme's (`set_ink`).
    ink: Option<(gpui::Hsla, gpui::Hsla)>,
    undo_stack: Vec<(SharedString, Range<usize>, bool)>,
    redo_stack: Vec<(SharedString, Range<usize>, bool)>,
}

impl TextInput {
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            content: SharedString::default(),
            content_rev: 0,
            content_is_ascii: true,
            placeholder: placeholder.into(),
            placeholder_rev: 0,
            accessibility_label: None,
            placeholder_color: None,
            placeholder_offset_y: 0.,
            tab_navigation: false,
            text_size: 15.,
            metrics: None,
            tracking: 0.,
            height_bounds: None,
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            layout: layout::TextLayout::new(),
            last_bounds: None,
            is_selecting: false,
            masked: false,
            rows: 1,
            scroll_x: px(0.),
            scroll_y: px(0.),
            reveal_cursor: true,
            goal_x: None,
            ink: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    fn replace_all_content(&mut self, next: SharedString) {
        if self.content != next {
            self.content = next;
            self.content_rev = self.content_rev.wrapping_add(1);
            self.content_is_ascii = self.content.is_ascii();
            self.layout.mark_full_edit();
        }
    }

    fn splice_content(&mut self, range: Range<usize>, new_text: &str) {
        let mut next =
            String::with_capacity(self.content.len() - (range.end - range.start) + new_text.len());
        next.push_str(&self.content[..range.start]);
        next.push_str(new_text);
        next.push_str(&self.content[range.end..]);
        self.content = next.into();
        self.content_rev = self.content_rev.wrapping_add(1);
        self.content_is_ascii = if !new_text.is_ascii() {
            false
        } else if self.content_is_ascii {
            true
        } else if range.is_empty() {
            false
        } else {
            self.content.is_ascii()
        };
        self.layout.record_splice(range, new_text.len());
    }

    /// The caret's and the selection's colours (a TextInput's caretColor and selectionColor).
    pub fn set_ink(&mut self, caret: gpui::Hsla, selection: gpui::Hsla, cx: &mut Context<Self>) {
        if self.ink != Some((caret, selection)) {
            self.ink = Some((caret, selection));
            cx.notify();
        }
    }

    pub fn text(&self) -> &str {
        &self.content
    }

    /// What the field shows: its text, or a bullet for each character of a password.
    pub fn shown_text(&self) -> String {
        if self.masked {
            "\u{2022}".repeat(self.content.chars().count())
        } else {
            self.content.to_string()
        }
    }

    /// Shows bullets for what's typed, and keeps it off the clipboard (a password).
    pub fn set_masked(&mut self, masked: bool, cx: &mut Context<Self>) {
        if self.masked != masked {
            self.masked = masked;
            self.reveal_cursor = true;
            cx.notify();
        }
    }

    pub fn is_multiline(&self) -> bool {
        self.rows > 1
    }

    /// Makes the field `rows` rows tall (at least 2), its text wrapped: ↩ adds a line and ⌘↩ emits TextSubmitted.
    pub fn set_multiline(&mut self, rows: usize, cx: &mut Context<Self>) {
        let rows = rows.max(2);
        if self.rows != rows {
            self.rows = rows;
            self.reveal_cursor = true;
            cx.notify();
        }
    }

    fn line_height(&self) -> Pixels {
        px(self
            .metrics
            .map_or_else(|| (self.text_size * 1.45).round(), |m| m.0))
    }

    /// Overrides this field's line height and inset, without changing other fields.
    pub fn set_metrics(&mut self, line_height: f32, padding: f32, cx: &mut Context<Self>) {
        let metrics = (line_height.max(1.), padding.max(0.));
        if self.metrics != Some(metrics) {
            self.metrics = Some(metrics);
            self.reveal_cursor = true;
            cx.notify();
        }
    }

    /// Adds spacing after each grapheme in a one-line field.
    pub fn set_tracking(&mut self, points: f32, cx: &mut Context<Self>) {
        if self.tracking != points {
            self.tracking = points;
            self.reveal_cursor = true;
            cx.notify();
        }
    }

    /// Grows a multiline field with its wrapped rows, then scrolls within these content heights.
    pub fn set_multiline_height(&mut self, min: f32, max: f32, cx: &mut Context<Self>) {
        let min = min.max(1.);
        let bounds = (min, max.max(min));
        if self.height_bounds != Some(bounds) {
            self.height_bounds = Some(bounds);
            self.rows = self.rows.max(2);
            self.reveal_cursor = true;
            cx.notify();
        }
    }

    /// The visible text area, before this field's inset.
    pub fn viewport_height(&self) -> Pixels {
        let line = f32::from(self.line_height());
        px(self
            .height_bounds
            .map_or(line * self.rows as f32, |(min, max)| {
                (line * self.layout.line_count() as f32).clamp(min, max)
            }))
    }

    /// The placeholder's colour (the theme's), and the text's size in points.
    pub fn style(&mut self, placeholder: gpui::Hsla, text_size: f32, cx: &mut Context<Self>) {
        if self.placeholder_color != Some(placeholder) || self.text_size != text_size {
            self.placeholder_color = Some(placeholder);
            self.text_size = text_size;
            cx.notify();
        }
    }

    /// The text's size in points, the placeholder keeping its colour.
    pub fn set_text_size(&mut self, text_size: f32, cx: &mut Context<Self>) {
        if self.text_size != text_size {
            self.text_size = text_size;
            cx.notify();
        }
    }

    /// The native placeholder can sit above the editor's baseline without moving its caret.
    pub fn set_placeholder_offset(&mut self, offset_y: f32, cx: &mut Context<Self>) {
        if self.placeholder_offset_y != offset_y {
            self.placeholder_offset_y = offset_y;
            cx.notify();
        }
    }

    /// Names a field independently of its editable contents and placeholder.
    pub fn set_accessibility_label(
        &mut self,
        label: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        let label = label.into();
        if self.accessibility_label.as_ref() != Some(&label) {
            self.accessibility_label = Some(label);
            cx.notify();
        }
    }

    pub fn set_tab_navigation(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.tab_navigation != enabled {
            self.tab_navigation = enabled;
            self.focus_handle = self.focus_handle.clone().tab_stop(enabled);
            cx.notify();
        }
    }

    pub fn set_placeholder(
        &mut self,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        let placeholder = placeholder.into();
        if self.placeholder != placeholder {
            self.placeholder = placeholder;
            self.placeholder_rev = self.placeholder_rev.wrapping_add(1);
            if self.content.is_empty() {
                self.layout.mark_full_edit();
            }
            cx.notify();
        }
    }

    /// The caret moved to the end, nothing selected.
    pub fn move_to_end(&mut self, cx: &mut Context<Self>) {
        let end = self.content.len();
        self.selected_range = end..end;
        self.reveal_cursor = true;
        cx.notify();
    }

    pub fn selection(&self) -> (Range<usize>, bool) {
        (self.selected_range.clone(), self.selection_reversed)
    }

    pub fn restore_selection(
        &mut self,
        text: String,
        selection: (Range<usize>, bool),
        cx: &mut Context<Self>,
    ) {
        self.set_text_selected(text, selection.0, cx);
        self.selection_reversed = selection.1;
    }

    /// Replaces the text with `range` of it selected (byte offsets): a completion filled in after what was typed.
    pub fn set_text_selected(
        &mut self,
        text: impl Into<SharedString>,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) {
        self.replace_all_content(text.into());
        let end = self.content.len();
        self.selected_range = range.start.min(end)..range.end.min(end);
        self.selection_reversed = false;
        self.marked_range = None;
        self.reveal_cursor = true;
        cx.notify();
    }

    /// Keep the typed prefix in view even when the selected suffix is wider than the field.
    pub fn set_completion(&mut self, typed: &str, suffix: &str, cx: &mut Context<Self>) {
        let shown = format!("{typed}{suffix}");
        let selected = typed.len()..shown.len();
        self.set_text_selected(shown, selected, cx);
        self.selection_reversed = true;
        self.scroll_x = px(0.);
    }

    /// Replaces the text, all of it selected (a field that opens holding an address).
    pub fn set_text(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.replace_all_content(text.into());
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
        self.marked_range = None;
        self.reveal_cursor = true;
        self.undo_stack.clear();
        self.redo_stack.clear();
        cx.notify();
    }

    /// Whether an input method is composing (marked text shows underlined).
    pub fn is_composing(&self) -> bool {
        self.marked_range.is_some()
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), window, cx);
        } else {
            self.move_to(self.selected_range.start, window, cx)
        }
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), window, cx);
        } else {
            self.move_to(self.selected_range.end, window, cx)
        }
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
        self.select_to(self.content.len(), window, cx)
    }

    /// Where the caret's line starts: its paragraph's in a multi-line field, else the text's.
    fn line_start(&self) -> usize {
        if self.rows == 1 {
            return 0;
        }
        self.content[..self.cursor_offset()]
            .rfind('\n')
            .map_or(0, |at| at + 1)
    }

    fn line_end(&self) -> usize {
        let cursor = self.cursor_offset();
        if self.rows == 1 {
            return self.content.len();
        }
        self.content[cursor..]
            .find('\n')
            .map_or(self.content.len(), |at| cursor + at)
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.line_start(), window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.line_end(), window, cx);
    }

    fn newline(&mut self, _: &Newline, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_text_in_range(None, "\n", window, cx);
    }

    /// Where ↑ or ↓ takes the caret, and the column it aims for: the drawn rows' (wrapped ones too) once laid out.
    fn vertical(&mut self, down: bool, window: &Window) -> (usize, Option<Pixels>) {
        let cursor = self.cursor_offset();
        if !self.layout.is_current(
            self.content_rev,
            self.placeholder_rev,
            self.content.is_empty(),
        ) || self.layout.is_empty()
            || self.content.is_empty()
        {
            return (display::vertical(&self.content, cursor, down), None);
        }
        let row = self.layout.row_of(cursor);
        let text_system = window.text_system();
        let x = self
            .goal_x
            .unwrap_or_else(|| self.x_in_row(row, cursor, text_system));
        let target = match (down, row) {
            (false, 0) => return (0, Some(x)),
            (true, row) if row + 1 == self.layout.line_count() => {
                return (self.content.len(), Some(x));
            }
            (true, row) => row + 1,
            (false, row) => row - 1,
        };
        (self.index_in_row(target, x, text_system), Some(x))
    }

    fn up(&mut self, _: &Up, window: &mut Window, cx: &mut Context<Self>) {
        let (to, x) = self.vertical(false, window);
        self.move_to(to, window, cx);
        self.goal_x = x;
    }

    fn down(&mut self, _: &Down, window: &mut Window, cx: &mut Context<Self>) {
        let (to, x) = self.vertical(true, window);
        self.move_to(to, window, cx);
        self.goal_x = x;
    }

    fn select_up(&mut self, _: &SelectUp, window: &mut Window, cx: &mut Context<Self>) {
        let (to, x) = self.vertical(false, window);
        self.select_to(to, window, cx);
        self.goal_x = x;
    }

    fn select_down(&mut self, _: &SelectDown, window: &mut Window, cx: &mut Context<Self>) {
        let (to, x) = self.vertical(true, window);
        self.select_to(to, window, cx);
        self.goal_x = x;
    }

    fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        if !self.is_composing() {
            cx.emit(TextSubmitted);
        }
    }

    /// A multi-line field scrolls its rows; when they all fit, the scroll goes to what holds the field.
    fn scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let line_height = self.line_height();
        let most =
            (line_height * self.layout.line_count() as f32 - self.viewport_height()).max(px(0.));
        if self.rows == 1 || most <= px(0.) {
            cx.propagate();
            return;
        }
        let delta = event.delta.pixel_delta(line_height);
        self.scroll_y = (self.scroll_y - delta.y).min(most).max(px(0.));
        self.reveal_cursor = false;
        cx.stop_propagation();
        cx.notify();
    }

    /// Where the word before `offset` starts (⌥←): past any spaces, to the word's start.
    fn word_start(&self, offset: usize) -> usize {
        self.content[..offset]
            .split_word_bound_indices()
            .rev()
            .find(|(_, word)| !word.trim().is_empty())
            .map_or(0, |(idx, _)| idx)
    }

    /// Where the word after `offset` ends (⌥→).
    fn word_end(&self, offset: usize) -> usize {
        self.content[offset..]
            .split_word_bound_indices()
            .find(|(_, word)| !word.trim().is_empty())
            .map_or(self.content.len(), |(idx, word)| offset + idx + word.len())
    }

    fn word_left(&mut self, _: &WordLeft, window: &mut Window, cx: &mut Context<Self>) {
        let to = if self.selected_range.is_empty() {
            self.word_start(self.cursor_offset())
        } else {
            self.selected_range.start
        };
        self.move_to(to, window, cx);
    }

    fn word_right(&mut self, _: &WordRight, window: &mut Window, cx: &mut Context<Self>) {
        let to = if self.selected_range.is_empty() {
            self.word_end(self.cursor_offset())
        } else {
            self.selected_range.end
        };
        self.move_to(to, window, cx);
    }

    fn select_word_left(
        &mut self,
        _: &SelectWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_to(self.word_start(self.cursor_offset()), window, cx);
    }

    fn select_word_right(
        &mut self,
        _: &SelectWordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_to(self.word_end(self.cursor_offset()), window, cx);
    }

    fn select_home(&mut self, _: &SelectHome, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.line_start(), window, cx);
    }

    fn select_end(&mut self, _: &SelectEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.line_end(), window, cx);
    }

    fn delete_word_back(
        &mut self,
        _: &DeleteWordBack,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_range.is_empty() {
            self.select_to(self.word_start(self.cursor_offset()), window, cx);
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn delete_to_start(&mut self, _: &DeleteToStart, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.line_start(), window, cx);
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let prev = self.previous_boundary(self.cursor_offset());
            if self.cursor_offset() == prev {
                // Nothing before the caret: the field's owner may use the key (a search scope's chip goes).
                cx.propagate();
                return;
            }
            self.select_to(prev, window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let next = self.next_boundary(self.cursor_offset());
            if self.cursor_offset() == next {
                window.play_system_bell();
                return;
            }
            self.select_to(next, window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.is_selecting = true;
        window.request_virtual_keyboard();

        if event.modifiers.shift {
            let offset = self.index_for_mouse_position(event.position, window);
            self.select_to(offset, window, cx);
        } else {
            let offset = self.index_for_mouse_position(event.position, window);
            self.move_to(offset, window, cx)
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting {
            let offset = self.index_for_mouse_position(event.position, window);
            self.select_to(offset, window, cx);
        }
    }

    fn show_character_palette(
        &mut self,
        _: &ShowCharacterPalette,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.show_character_palette();
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        crate::paste_into(self, window, cx, |this, item, window, cx| {
            let Some(text) = item.text() else { return };
            let text = text.replace("\r\n", "\n").replace('\r', "\n");
            let text = if this.rows == 1 {
                text.replace('\n', " ")
            } else {
                text
            };
            this.replace_text_in_range(None, &text, window, cx);
        });
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.masked && !self.selected_range.is_empty() {
            crate::copy_text(&self.content[self.selected_range.clone()], cx);
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if self.masked {
            window.play_system_bell();
        } else if !self.selected_range.is_empty() {
            crate::copy_text(&self.content[self.selected_range.clone()], cx);
            self.replace_text_in_range(None, "", window, cx)
        }
    }

    fn record_undo(&mut self) {
        const MAX_UNDO: usize = 128;
        let state = (
            self.content.clone(),
            self.selected_range.clone(),
            self.selection_reversed,
        );
        if self.undo_stack.last() == Some(&state) {
            return;
        }
        if self.undo_stack.len() >= MAX_UNDO {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(state);
        self.redo_stack.clear();
    }

    fn restore_snapshot(
        &mut self,
        content: SharedString,
        selection: Range<usize>,
        reversed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let end = content.len();
        self.replace_all_content(content);
        self.selected_range = selection.start.min(end)..selection.end.min(end);
        self.selection_reversed = reversed;
        self.marked_range = None;
        self.reveal_cursor = true;
        self.goal_x = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(TextChanged);
        cx.notify();
    }

    fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        let Some((content, selection, reversed)) = self.undo_stack.pop() else {
            return;
        };
        self.redo_stack.push((
            self.content.clone(),
            self.selected_range.clone(),
            self.selection_reversed,
        ));
        self.restore_snapshot(content, selection, reversed, window, cx);
    }

    fn redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        let Some((content, selection, reversed)) = self.redo_stack.pop() else {
            return;
        };
        self.undo_stack.push((
            self.content.clone(),
            self.selected_range.clone(),
            self.selection_reversed,
        ));
        self.restore_snapshot(content, selection, reversed, window, cx);
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        self.reveal_cursor = true;
        self.goal_x = None;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    /// Where `offset` sits across its drawn row (shaping the row on demand if outside the cached window).
    fn x_in_row(
        &mut self,
        row: usize,
        offset: usize,
        text_system: &gpui::WindowTextSystem,
    ) -> Pixels {
        let placeholder = self.content.is_empty();
        let source = if placeholder {
            &self.placeholder
        } else {
            &self.content
        };
        self.layout.x_in_row(
            row,
            offset,
            source,
            &self.content,
            self.masked && !placeholder,
            self.marked_range.as_ref(),
            text_system,
        )
    }

    /// The offset nearest `x` on a drawn row; a wrapped row's end stays on that row.
    fn index_in_row(
        &mut self,
        row: usize,
        x: Pixels,
        text_system: &gpui::WindowTextSystem,
    ) -> usize {
        let placeholder = self.content.is_empty();
        let source = if placeholder {
            &self.placeholder
        } else {
            &self.content
        };
        self.layout.index_in_row(
            row,
            x,
            source,
            &self.content,
            self.masked && !placeholder,
            self.marked_range.as_ref(),
            text_system,
        )
    }

    fn index_for_mouse_position(&mut self, position: Point<Pixels>, window: &Window) -> usize {
        if self.content.is_empty()
            || !self
                .layout
                .is_current(self.content_rev, self.placeholder_rev, false)
        {
            return 0;
        }
        let Some(bounds) = self.last_bounds else {
            return 0;
        };
        if self.rows == 1 {
            if position.y < bounds.top() {
                return 0;
            }
            if position.y > bounds.bottom() {
                return self.content.len();
            }
        }
        let count = self.layout.line_count();
        if count == 0 {
            return 0;
        }
        let row = ((position.y - bounds.top() + self.scroll_y) / self.line_height())
            .floor()
            .max(0.) as usize;
        let row = row.min(count - 1);
        let x = position.x - bounds.left() + self.scroll_x;
        self.index_in_row(row, x, window.text_system())
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset
        } else {
            self.selected_range.end = offset
        };
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        self.reveal_cursor = true;
        self.goal_x = None;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        if self.content_is_ascii {
            return offset.min(self.content.len());
        }
        let mut utf8_offset = 0;
        let mut utf16_count = 0;

        for ch in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }

        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        if self.content_is_ascii {
            return offset.min(self.content.len());
        }
        let mut utf16_offset = 0;
        let mut utf8_count = 0;

        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }

        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        display::previous_grapheme_boundary(&self.content, offset)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        display::next_grapheme_boundary(&self.content, offset)
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        // A masked field's text stays out of input methods and services, as NSSecureTextField's.
        if self.masked {
            return None;
        }
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        self.selection_reversed = false;
        self.reveal_cursor = true;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(if self.content_is_ascii {
            self.content.len()
        } else {
            self.content.encode_utf16().count()
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.take().is_some() {
            cx.emit(CompositionCommitted);
        }
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        if self.marked_range.is_none() {
            if range.is_empty() && new_text.is_empty() {
                return;
            }
            self.record_undo();
        }
        self.splice_content(range.clone(), new_text);
        self.selected_range = range.start + new_text.len()..range.start + new_text.len();
        self.selection_reversed = false;
        self.marked_range.take();
        self.reveal_cursor = true;
        self.goal_x = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(TextChanged);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        if self.marked_range.is_none() {
            self.record_undo();
        }
        self.splice_content(range.clone(), new_text);
        if !new_text.is_empty() {
            self.marked_range = Some(range.start..range.start + new_text.len());
        } else {
            self.marked_range = None;
        }
        let insertion_start_utf16 = self.offset_to_utf16(range.start);
        let inserted_length_utf16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|selected| {
                self.range_from_utf16(
                    &(insertion_start_utf16 + selected.start.min(inserted_length_utf16)
                        ..insertion_start_utf16 + selected.end.min(inserted_length_utf16)),
                )
            })
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selection_reversed = false;
        self.reveal_cursor = true;

        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(TextChanged);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if !self.layout.is_current(
            self.content_rev,
            self.placeholder_rev,
            self.content.is_empty(),
        ) {
            return None;
        }
        let range = self.range_from_utf16(&range_utf16);
        let row = self.layout.row_of(range.start);
        if row >= self.layout.line_count() {
            return None;
        }
        let text_system = window.text_system();
        let line_height = self.line_height();
        let left = bounds.left() - self.scroll_x;
        let top = bounds.top() - self.scroll_y + line_height * row as f32;
        let start_x = self.x_in_row(row, range.start, text_system);
        let end_x = self.x_in_row(row, range.end, text_system);
        Some(Bounds::from_corners(
            point(left + start_x, top),
            point(left + end_x, top + line_height),
        ))
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        point: gpui::Point<Pixels>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.last_bounds?.localize(&point)?;
        if !self.layout.is_current(
            self.content_rev,
            self.placeholder_rev,
            self.content.is_empty(),
        ) {
            return None;
        }
        let offset = self.index_for_mouse_position(point, window);
        Some(self.offset_to_utf16(offset))
    }
}

impl gpui::EventEmitter<TextChanged> for TextInput {}
impl gpui::EventEmitter<CompositionCommitted> for TextInput {}
impl gpui::EventEmitter<TextSubmitted> for TextInput {}

impl Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let line = f32::from(self.line_height());
        let padding = self.metrics.map_or(4., |m| m.1);
        div()
            .id("text-input")
            .role(if self.masked {
                gpui::Role::PasswordInput
            } else if self.rows > 1 {
                gpui::Role::MultilineTextInput
            } else {
                gpui::Role::TextInput
            })
            .aria_label(
                self.accessibility_label
                    .clone()
                    .unwrap_or_else(|| self.placeholder.clone()),
            )
            .aria_placeholder(self.placeholder.clone())
            .aria_value(if self.masked {
                display::text(&self.content, true).into()
            } else {
                self.content.clone()
            })
            .on_a11y_action(gpui::AccessibleAction::SetValue, {
                let input = cx.entity();
                move |data, window, cx| {
                    if let Some(gpui::accesskit::ActionData::Value(value)) = data {
                        input.update(cx, |this, cx| {
                            let end = this.content.encode_utf16().count();
                            this.replace_text_in_range(Some(0..end), value, window, cx);
                        });
                    }
                }
            })
            .flex()
            .key_context(if self.rows > 1 {
                "TextInput MultilineTextInput"
            } else {
                "TextInput"
            })
            .track_focus(&self.focus_handle(cx))
            .when(self.tab_navigation, |d| d.tab_index(0))
            .cursor(CursorStyle::IBeam)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if this.tab_navigation
                    && this.rows > 1
                    && event.keystroke.key == "tab"
                    && !event.keystroke.modifiers.modified()
                {
                    this.replace_text_in_range(None, "\t", window, cx);
                    cx.stop_propagation();
                }
                if this.is_composing() && matches!(event.keystroke.key.as_str(), "enter" | "escape")
                {
                    cx.stop_propagation();
                } else if this.rows <= 1
                    && event.keystroke.key == "enter"
                    && !event.keystroke.modifiers.modified()
                {
                    // Return that no binding took submits a one-line field (TextInput onSubmitEditing); the
                    // window still hears the key.
                    cx.emit(TextSubmitted);
                }
            }))
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::show_character_palette))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::delete_word_back))
            .on_action(cx.listener(Self::delete_to_start))
            .on_action(cx.listener(Self::newline))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::submit))
            .on_scroll(cx.listener(Self::scroll))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .line_height(px(line))
            .text_size(px(self.text_size))
            .child(
                div()
                    .h(self.viewport_height() + px(padding * 2.))
                    .w_full()
                    .p(px(padding))
                    .child(element::TextElement { input: cx.entity() }),
            )
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// The field's keys. Call once at launch.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys(key_bindings(cfg!(target_os = "macos")));
}

fn key_bindings(macos: bool) -> Vec<KeyBinding> {
    let mut keys = vec![
        KeyBinding::new("enter", Newline, Some("MultilineTextInput")),
        KeyBinding::new("shift-enter", Newline, Some("MultilineTextInput")),
        KeyBinding::new("alt-enter", Newline, Some("MultilineTextInput")),
        KeyBinding::new("up", Up, Some("MultilineTextInput")),
        KeyBinding::new("down", Down, Some("MultilineTextInput")),
        KeyBinding::new("shift-up", SelectUp, Some("MultilineTextInput")),
        KeyBinding::new("shift-down", SelectDown, Some("MultilineTextInput")),
        KeyBinding::new("backspace", Backspace, Some("TextInput")),
        KeyBinding::new("delete", Delete, Some("TextInput")),
        KeyBinding::new("left", Left, Some("TextInput")),
        KeyBinding::new("right", Right, Some("TextInput")),
        KeyBinding::new("shift-left", SelectLeft, Some("TextInput")),
        KeyBinding::new("shift-right", SelectRight, Some("TextInput")),
        KeyBinding::new("home", Home, Some("TextInput")),
        KeyBinding::new("end", End, Some("TextInput")),
    ];
    if macos {
        keys.extend([
            KeyBinding::new("cmd-enter", Submit, Some("MultilineTextInput")),
            KeyBinding::new("cmd-a", SelectAll, Some("TextInput")),
            KeyBinding::new("cmd-v", Paste, Some("TextInput")),
            KeyBinding::new("cmd-c", Copy, Some("TextInput")),
            KeyBinding::new("cmd-x", Cut, Some("TextInput")),
            KeyBinding::new("cmd-z", Undo, Some("TextInput")),
            KeyBinding::new("shift-cmd-z", Redo, Some("TextInput")),
            KeyBinding::new("cmd-left", Home, Some("TextInput")),
            KeyBinding::new("cmd-right", End, Some("TextInput")),
            KeyBinding::new("shift-cmd-left", SelectHome, Some("TextInput")),
            KeyBinding::new("shift-cmd-right", SelectEnd, Some("TextInput")),
            KeyBinding::new("alt-left", WordLeft, Some("TextInput")),
            KeyBinding::new("alt-right", WordRight, Some("TextInput")),
            KeyBinding::new("shift-alt-left", SelectWordLeft, Some("TextInput")),
            KeyBinding::new("shift-alt-right", SelectWordRight, Some("TextInput")),
            KeyBinding::new("alt-backspace", DeleteWordBack, Some("TextInput")),
            KeyBinding::new("cmd-backspace", DeleteToStart, Some("TextInput")),
            KeyBinding::new("ctrl-cmd-space", ShowCharacterPalette, Some("TextInput")),
        ]);
    } else {
        keys.extend([
            KeyBinding::new("ctrl-enter", Submit, Some("MultilineTextInput")),
            KeyBinding::new("ctrl-a", SelectAll, Some("TextInput")),
            KeyBinding::new("ctrl-v", Paste, Some("TextInput")),
            KeyBinding::new("ctrl-c", Copy, Some("TextInput")),
            KeyBinding::new("ctrl-x", Cut, Some("TextInput")),
            KeyBinding::new("ctrl-z", Undo, Some("TextInput")),
            KeyBinding::new("shift-ctrl-z", Redo, Some("TextInput")),
            KeyBinding::new("ctrl-y", Redo, Some("TextInput")),
            KeyBinding::new("shift-home", SelectHome, Some("TextInput")),
            KeyBinding::new("shift-end", SelectEnd, Some("TextInput")),
            KeyBinding::new("ctrl-left", WordLeft, Some("TextInput")),
            KeyBinding::new("ctrl-right", WordRight, Some("TextInput")),
            KeyBinding::new("shift-ctrl-left", SelectWordLeft, Some("TextInput")),
            KeyBinding::new("shift-ctrl-right", SelectWordRight, Some("TextInput")),
            KeyBinding::new("ctrl-backspace", DeleteWordBack, Some("TextInput")),
        ]);
    }
    keys
}
