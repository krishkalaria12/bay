//! A text field with IME support, taken from GPUI's own example (gpui's examples/input.rs,
//! Apache-2.0): marked text (IME), selection, the clipboard and the usual editing keys. It can be multi-line (a
//! TextInput with `multiline`: wrapped rows, ↩ for a new line, ⌘↩ submits) or masked (`secureTextEntry`: bullets,
//! no copying).

use std::ops::Range;

mod display;
mod element;

pub use element::shifted_runs;

use gpui::{
    App, Bounds, Context, CursorStyle, EntityInputHandler, FocusHandle, Focusable, KeyBinding,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollEvent,
    ShapedLine, SharedString, UTF16Selection, Window, actions, div, point, prelude::*, px,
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

/// One drawn row: the text's bytes it shows (empty for the placeholder) and its shape.
struct InputLine {
    range: Range<usize>,
    line: ShapedLine,
}

#[derive(Clone, Copy)]
enum MoveUnit {
    Grapheme,
    Word,
    Line,
    Vertical,
}

#[derive(Clone, Copy)]
enum MoveDir {
    Backward,
    Forward,
}

macro_rules! set_if_changed {
    ($field:expr, $val:expr, $cx:expr $(; $($extra:stmt);* $(;)?)?) => {{
        let val = $val;
        if $field != val {
            $field = val;
            $($($extra)*)*
            $cx.notify();
        }
    }};
}

macro_rules! bind_moves {
    ($el:expr, $cx:expr; $($action:ty => ($unit:ident, $dir:ident, $sel:expr)),* $(,)?) => {
        $el $(.on_action($cx.listener(|this, _: &$action, window, cx| {
            this.move_cursor(MoveUnit::$unit, MoveDir::$dir, $sel, window, cx);
        })))*
    };
}

pub struct TextInput {
    focus_handle: FocusHandle,
    content: SharedString,
    placeholder: SharedString,
    accessibility_label: Option<SharedString>,
    placeholder_color: Option<gpui::Hsla>,
    placeholder_offset_y: f32,
    selection_color: Option<gpui::Hsla>,
    caret_color: Option<gpui::Hsla>,
    tab_navigation: bool,
    text_size: f32,
    metrics: Option<(f32, f32)>,
    tracking: f32,
    height_bounds: Option<(f32, f32)>,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    /// The rows last drawn, and the text they were drawn for.
    layout: Vec<InputLine>,
    laid_out: SharedString,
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
    undo_stack: Vec<(SharedString, Range<usize>)>,
    redo_stack: Vec<(SharedString, Range<usize>)>,
    restoring_history: bool,
}

impl TextInput {
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            content: SharedString::default(),
            placeholder: placeholder.into(),
            accessibility_label: None,
            placeholder_color: None,
            placeholder_offset_y: 0.,
            selection_color: None,
            caret_color: None,
            tab_navigation: false,
            text_size: 15.,
            metrics: None,
            tracking: 0.,
            height_bounds: None,
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            layout: Vec::new(),
            laid_out: SharedString::default(),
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
            restoring_history: false,
        }
    }

    /// The caret's and the selection's colours (a TextInput's caretColor and selectionColor).
    pub fn set_ink(&mut self, caret: gpui::Hsla, selection: gpui::Hsla, cx: &mut Context<Self>) {
        set_if_changed!(self.ink, Some((caret, selection)), cx);
    }

    pub fn text(&self) -> &str {
        &self.content
    }

    /// Shows bullets for what's typed, and keeps it off the clipboard (a password).
    pub fn set_masked(&mut self, masked: bool, cx: &mut Context<Self>) {
        set_if_changed!(self.masked, masked, cx; self.reveal_cursor = true);
    }

    pub fn is_multiline(&self) -> bool {
        self.rows > 1
    }

    /// Makes the field `rows` rows tall (at least 2), its text wrapped: ↩ adds a line and ⌘↩ emits TextSubmitted.
    pub fn set_multiline(&mut self, rows: usize, cx: &mut Context<Self>) {
        set_if_changed!(self.rows, rows.max(2), cx; self.reveal_cursor = true);
    }

    fn line_height(&self) -> Pixels {
        px(self
            .metrics
            .map_or_else(|| (self.text_size * 1.45).round(), |m| m.0))
    }

    /// Overrides this field's line height and inset, without changing other fields.
    pub fn set_metrics(&mut self, line_height: f32, padding: f32, cx: &mut Context<Self>) {
        let metrics = (line_height.max(1.), padding.max(0.));
        set_if_changed!(self.metrics, Some(metrics), cx; self.reveal_cursor = true);
    }

    /// Adds spacing after each grapheme in a one-line field.
    pub fn set_tracking(&mut self, points: f32, cx: &mut Context<Self>) {
        set_if_changed!(self.tracking, points, cx; self.reveal_cursor = true);
    }

    /// Grows a multiline field with its wrapped rows, then scrolls within these content heights.
    pub fn set_multiline_height(&mut self, min: f32, max: f32, cx: &mut Context<Self>) {
        let min = min.max(1.);
        set_if_changed!(
            self.height_bounds,
            Some((min, max.max(min))),
            cx;
            self.rows = self.rows.max(2);
            self.reveal_cursor = true;
        );
    }

    /// The visible text area, before this field's inset.
    pub fn viewport_height(&self) -> Pixels {
        let line = f32::from(self.line_height());
        px(self
            .height_bounds
            .map_or(line * self.rows as f32, |(min, max)| {
                (line * self.layout.len() as f32).clamp(min, max)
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
        set_if_changed!(self.text_size, text_size, cx);
    }

    /// The selected text's fill (TextInput selectionColor), leaving the caret's color unchanged.
    pub fn set_selection_color(&mut self, color: gpui::Hsla, cx: &mut Context<Self>) {
        set_if_changed!(self.selection_color, Some(color), cx);
    }

    /// The caret's color (an AppKit field's insertion point takes the text's color), blue when unset.
    pub fn set_caret_color(&mut self, color: gpui::Hsla, cx: &mut Context<Self>) {
        set_if_changed!(self.caret_color, Some(color), cx);
    }

    /// The insertion point's color (TextInput cursorColor).
    pub fn set_cursor_color(&mut self, color: gpui::Hsla, cx: &mut Context<Self>) {
        self.set_caret_color(color, cx);
    }

    pub fn set_placeholder_color(&mut self, color: gpui::Hsla, cx: &mut Context<Self>) {
        set_if_changed!(self.placeholder_color, Some(color), cx);
    }

    /// The native placeholder can sit above the editor's baseline without moving its caret.
    pub fn set_placeholder_offset(&mut self, offset_y: f32, cx: &mut Context<Self>) {
        set_if_changed!(self.placeholder_offset_y, offset_y, cx);
    }

    /// Names a field independently of its editable contents and placeholder.
    pub fn set_accessibility_label(
        &mut self,
        label: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        set_if_changed!(self.accessibility_label, Some(label.into()), cx);
    }

    pub fn set_tab_navigation(&mut self, enabled: bool, cx: &mut Context<Self>) {
        set_if_changed!(
            self.tab_navigation,
            enabled,
            cx;
            self.focus_handle = self.focus_handle.clone().tab_stop(enabled);
        );
    }

    pub fn set_placeholder(
        &mut self,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        set_if_changed!(self.placeholder, placeholder.into(), cx);
    }

    /// The caret moved to the end, nothing selected.
    pub fn move_to_end(&mut self, cx: &mut Context<Self>) {
        let end = self.content.len();
        self.selected_range = end..end;
        self.reveal_cursor = true;
        cx.notify();
    }

    /// Replaces the text with `range` of it selected (byte offsets): a completion filled in after what was typed.
    pub fn set_text_selected(
        &mut self,
        text: impl Into<SharedString>,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) {
        self.content = text.into();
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
        let text = text.into();
        let end = text.len();
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.set_text_selected(text, 0..end, cx);
    }

    /// Whether an input method is composing (marked text shows underlined).
    pub fn is_composing(&self) -> bool {
        self.marked_range.is_some()
    }

    /// Unified caret/selection movement across grapheme, word, line, and vertical units.
    fn move_cursor(
        &mut self,
        unit: MoveUnit,
        dir: MoveDir,
        select: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let forward = matches!(dir, MoveDir::Forward);
        let (to, goal_x) = match unit {
            MoveUnit::Vertical => self.vertical(forward),
            MoveUnit::Line => (
                if forward {
                    self.line_end()
                } else {
                    self.line_start()
                },
                None,
            ),
            MoveUnit::Grapheme | MoveUnit::Word => {
                let to = if !select && !self.selected_range.is_empty() {
                    if forward {
                        self.selected_range.end
                    } else {
                        self.selected_range.start
                    }
                } else {
                    let at = self.cursor_offset();
                    match (unit, forward) {
                        (MoveUnit::Grapheme, false) => self.previous_boundary(at),
                        (MoveUnit::Grapheme, true) => self.next_boundary(at),
                        (MoveUnit::Word, false) => self.word_start(at),
                        (MoveUnit::Word, true) => self.word_end(at),
                        _ => unreachable!(),
                    }
                };
                (to, None)
            }
        };
        if select {
            self.select_to(to, window, cx);
        } else {
            self.move_to(to, window, cx);
        }
        self.goal_x = goal_x;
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

    /// Where ↑ or ↓ takes the caret, and the column it aims for: the drawn rows' (wrapped ones too) once laid out.
    fn vertical(&self, down: bool) -> (usize, Option<Pixels>) {
        let cursor = self.cursor_offset();
        if self.laid_out != self.content || self.layout.is_empty() || self.content.is_empty() {
            return (display::vertical(&self.content, cursor, down), None);
        }
        let row = display::row_of(self.layout.iter().map(|l| &l.range), cursor);
        let x = self
            .goal_x
            .unwrap_or_else(|| self.x_in(&self.layout[row], cursor));
        let target = match (down, row) {
            (false, 0) => return (0, Some(x)),
            (true, row) if row + 1 == self.layout.len() => return (self.content.len(), Some(x)),
            (true, row) => row + 1,
            (false, row) => row - 1,
        };
        (self.index_in(&self.layout[target], x), Some(x))
    }

    /// A multi-line field scrolls its rows; when they all fit, the scroll goes to what holds the field.
    fn scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let line_height = self.line_height();
        let most = (line_height * self.layout.len() as f32 - self.viewport_height()).max(px(0.));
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

    fn delete_to(&mut self, target: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(target, window, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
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
        let index = self.index_for_mouse_position(event.position);
        if event.modifiers.shift {
            self.select_to(index, window, cx);
        } else {
            self.move_to(index, window, cx);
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
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        }
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let text = text.replace("\r\n", "\n").replace('\r', "\n");
            let text = if self.rows == 1 {
                text.replace('\n', " ")
            } else {
                text
            };
            self.replace_text_in_range(None, &text, window, cx);
        }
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
        if self.restoring_history {
            return;
        }
        const MAX_UNDO: usize = 128;
        let state = (self.content.clone(), self.selected_range.clone());
        if self.undo_stack.last() == Some(&state) {
            return;
        }
        if self.undo_stack.len() >= MAX_UNDO {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(state);
        self.redo_stack.clear();
    }

    fn step_history(&mut self, undo: bool, window: &mut Window, cx: &mut Context<Self>) {
        let current = (self.content.clone(), self.selected_range.clone());
        let popped = if undo {
            self.undo_stack.pop()
        } else {
            self.redo_stack.pop()
        };
        let Some((content, selection)) = popped else {
            return;
        };
        if undo {
            self.redo_stack.push(current);
        } else {
            self.undo_stack.push(current);
        }
        self.restoring_history = true;
        let end = content.len();
        self.content = content;
        self.selected_range = selection.start.min(end)..selection.end.min(end);
        self.selection_reversed = false;
        self.marked_range = None;
        self.reveal_cursor = true;
        self.goal_x = None;
        self.restoring_history = false;
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(TextChanged);
        cx.notify();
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

    /// Where `offset` sits across its drawn row.
    fn x_in(&self, line: &InputLine, offset: usize) -> Pixels {
        let start = line.range.start;
        let at = offset.clamp(start, line.range.end) - start;
        line.line.x_for_index(display::to_display(
            &self.content[line.range.clone()],
            at,
            self.masked,
        ))
    }

    /// The offset nearest `x` on a drawn row; a wrapped row's end stays on that row.
    fn index_in(&self, line: &InputLine, x: Pixels) -> usize {
        let value = &self.content[line.range.clone()];
        let at = line.range.start
            + display::from_display(value, line.line.closest_index_for_x(x), self.masked);
        if at == line.range.end && display::wraps_after(&self.content, &line.range) {
            self.previous_boundary(at).max(line.range.start)
        } else {
            at
        }
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.content.is_empty() || self.laid_out != self.content {
            return 0;
        }
        let Some(bounds) = self.last_bounds.as_ref() else {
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
        let row = ((position.y - bounds.top() + self.scroll_y) / self.line_height())
            .floor()
            .max(0.) as usize;
        let Some(line) = self
            .layout
            .get(row.min(self.layout.len().saturating_sub(1)))
        else {
            return 0;
        };
        self.index_in(line, position.x - bounds.left() + self.scroll_x)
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

    fn resolve_range(&self, range_utf16: Option<Range<usize>>) -> Range<usize> {
        range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone())
    }

    fn splice_content(&mut self, range: &Range<usize>, new_text: &str) {
        if self.marked_range.is_none() {
            self.record_undo();
        }
        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
    }

    fn convert_offset(&self, to_utf16: bool, target: usize) -> usize {
        let (mut utf8, mut utf16) = (0, 0);
        for ch in self.content.chars() {
            if (if to_utf16 { utf8 } else { utf16 }) >= target {
                break;
            }
            utf8 += ch.len_utf8();
            utf16 += ch.len_utf16();
        }
        if to_utf16 { utf16 } else { utf8 }
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        self.convert_offset(false, offset)
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        self.convert_offset(true, offset)
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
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
        Some(self.content.encode_utf16().count())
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
        let range = self.resolve_range(range_utf16);
        self.splice_content(&range, new_text);
        let cursor = range.start + new_text.len();
        self.selected_range = cursor..cursor;
        self.selection_reversed = false;
        self.marked_range = None;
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
        let range = self.resolve_range(range_utf16);
        self.splice_content(&range, new_text);
        self.marked_range =
            (!new_text.is_empty()).then_some(range.start..range.start + new_text.len());
        let start_utf16 = self.offset_to_utf16(range.start);
        let len_utf16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|sel| {
                self.range_from_utf16(
                    &(start_utf16 + sel.start.min(len_utf16)..start_utf16 + sel.end.min(len_utf16)),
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
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if self.laid_out != self.content {
            return None;
        }
        let range = self.range_from_utf16(&range_utf16);
        let row = display::row_of(self.layout.iter().map(|l| &l.range), range.start);
        let line = self.layout.get(row)?;
        let line_height = self.line_height();
        let left = bounds.left() - self.scroll_x;
        let top = bounds.top() - self.scroll_y + line_height * row as f32;
        Some(Bounds::from_corners(
            point(left + self.x_in(line, range.start), top),
            point(left + self.x_in(line, range.end), top + line_height),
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
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.last_bounds?.localize(&point)?;
        if self.laid_out != self.content {
            return None;
        }
        Some(self.offset_to_utf16(self.index_for_mouse_position(point)))
    }
}

impl gpui::EventEmitter<TextChanged> for TextInput {}
impl gpui::EventEmitter<CompositionCommitted> for TextInput {}
impl gpui::EventEmitter<TextSubmitted> for TextInput {}

impl Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let line = f32::from(self.line_height());
        let padding = self.metrics.map_or(4., |m| m.1);
        let root = div()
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
                display::text(&self.content, true)
            } else {
                self.content.to_string()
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
            }));
        bind_moves!(root, cx;
            Left => (Grapheme, Backward, false),
            Right => (Grapheme, Forward, false),
            SelectLeft => (Grapheme, Backward, true),
            SelectRight => (Grapheme, Forward, true),
            WordLeft => (Word, Backward, false),
            WordRight => (Word, Forward, false),
            SelectWordLeft => (Word, Backward, true),
            SelectWordRight => (Word, Forward, true),
            Home => (Line, Backward, false),
            End => (Line, Forward, false),
            SelectHome => (Line, Backward, true),
            SelectEnd => (Line, Forward, true),
            Up => (Vertical, Backward, false),
            Down => (Vertical, Forward, false),
            SelectUp => (Vertical, Backward, true),
            SelectDown => (Vertical, Forward, true),
        )
        .on_action(cx.listener(Self::backspace))
        .on_action(cx.listener(Self::delete))
        .on_action(cx.listener(|this, _: &SelectAll, window, cx| {
            this.move_to(0, window, cx);
            this.select_to(this.content.len(), window, cx);
        }))
        .on_action(cx.listener(|_, _: &ShowCharacterPalette, window, _| {
            window.show_character_palette();
        }))
        .on_action(cx.listener(Self::paste))
        .on_action(cx.listener(Self::cut))
        .on_action(cx.listener(Self::copy))
        .on_action(cx.listener(|this, _: &Undo, w, cx| this.step_history(true, w, cx)))
        .on_action(cx.listener(|this, _: &Redo, w, cx| this.step_history(false, w, cx)))
        .on_action(cx.listener(|this, _: &DeleteWordBack, w, cx| {
            this.delete_to(this.word_start(this.cursor_offset()), w, cx);
        }))
        .on_action(cx.listener(|this, _: &DeleteToStart, w, cx| {
            this.delete_to(this.line_start(), w, cx);
        }))
        .on_action(cx.listener(|this, _: &Newline, w, cx| {
            this.replace_text_in_range(None, "\n", w, cx);
        }))
        .on_action(cx.listener(|this, _: &Submit, _, cx| {
            if !this.is_composing() {
                cx.emit(TextSubmitted);
            }
        }))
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
    crate::bay_key_bindings!(macos, "TextInput": [
        context("MultilineTextInput") {
            "enter" | "shift-enter" | "alt-enter" => Newline,
            "up" => Up,
            "down" => Down,
            "shift-up" => SelectUp,
            "shift-down" => SelectDown,
            "primary-enter" => Submit,
        },
        "backspace" => Backspace,
        "delete" => Delete,
        "left" => Left,
        "right" => Right,
        "shift-left" => SelectLeft,
        "shift-right" => SelectRight,
        "home" => Home,
        "end" => End,
        "primary-a" => SelectAll,
        "primary-v" => Paste,
        "primary-c" => Copy,
        "primary-x" => Cut,
        "primary-z" => Undo,
        "shift-primary-z" => Redo,
        "word-left" => WordLeft,
        "word-right" => WordRight,
        "shift-word-left" => SelectWordLeft,
        "shift-word-right" => SelectWordRight,
        "word-backspace" => DeleteWordBack,
        mac "cmd-left" => Home,
        mac "cmd-right" => End,
        mac "shift-cmd-left" => SelectHome,
        mac "shift-cmd-right" => SelectEnd,
        mac "cmd-backspace" => DeleteToStart,
        mac "ctrl-cmd-space" => ShowCharacterPalette,
        desktop "ctrl-y" => Redo,
        desktop "shift-home" => SelectHome,
        desktop "shift-end" => SelectEnd,
    ])
}
