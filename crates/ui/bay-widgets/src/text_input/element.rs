//! The field's drawing: its visible rows shaped (wrapped in a multi-line field), the selection, the caret, and the
//! scroll that keeps the caret in view.

use gpui::{
    App, Bounds, ContentMask, ElementId, ElementInputHandler, Entity, FocusHandle, GlobalElementId,
    LayoutId, PaintQuad, Pixels, ShapedLine, Style, Window, fill, point, prelude::*, px, relative,
    size,
};

use super::TextInput;
use super::layout::{OVERSCAN, ShapeKey, WrapKey};

/// The caret's width; it stands between two letters, half over each side.
const CARET: Pixels = px(2.);

pub(super) struct TextElement {
    pub(super) input: Entity<TextInput>,
}

pub(super) struct PrepaintState {
    visible_lines: Vec<(usize, ShapedLine)>,
    cursor: Option<PaintQuad>,
    selections: Vec<PaintQuad>,
    scroll_x: Pixels,
    scroll_y: Pixels,
    focus_handle: FocusHandle,
    line_height: Pixels,
    placeholder_offset_y: f32,
    viewport_height_changed: bool,
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let input = self.input.read(cx);
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = input.viewport_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> PrepaintState {
        let style = window.text_style();
        let font = style.font();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let text_system = window.text_system().clone();

        self.input.update(cx, |input, _cx| {
            let before_viewport = input.viewport_height();
            let line_height = input.line_height();
            let placeholder = input.content.is_empty();
            let masked = input.masked && !placeholder;
            let multiline = input.rows > 1;
            let source = if placeholder {
                input.placeholder.clone()
            } else {
                input.content.clone()
            };
            let source_rev = if placeholder {
                input.placeholder_rev
            } else {
                input.content_rev
            };
            let color = if placeholder {
                input
                    .placeholder_color
                    .unwrap_or_else(|| style.color.opacity(0.45))
            } else {
                style.color
            };

            let wrap_key = WrapKey::new(
                multiline,
                placeholder,
                masked,
                bounds.size.width.max(px(1.)),
                font_size,
                &font,
            );
            input
                .layout
                .sync_wrap(&source, source_rev, wrap_key, &text_system);

            let shape_key = ShapeKey::new(
                &font,
                font_size,
                color,
                masked,
                placeholder,
                multiline,
                input.tracking,
            );
            input.layout.sync_shape_key(shape_key);

            let cursor = input.cursor_offset();
            let cursor_row = if placeholder {
                0
            } else {
                input.layout.row_of(cursor)
            };

            // Scroll so the caret shows, unless the person scrolled away from it.
            let mut scroll_x = input.scroll_x;
            let mut scroll_y = input.scroll_y;
            let cursor_x = if !multiline {
                let cx_px = input.layout.x_in_row(
                    cursor_row,
                    cursor,
                    &source,
                    &input.content,
                    masked,
                    input.marked_range.as_ref(),
                    &text_system,
                );
                let width = input
                    .layout
                    .ensure_row_shaped(0, &source, input.marked_range.as_ref(), &text_system)
                    .map_or(px(0.), |line| line.width);
                let room = bounds.size.width - CARET;
                if input.reveal_cursor {
                    if cx_px < scroll_x {
                        scroll_x = cx_px;
                    }
                    if cx_px - scroll_x > room {
                        scroll_x = cx_px - room;
                    }
                }
                scroll_x = scroll_x.min((width - room).max(px(0.))).max(px(0.));
                scroll_y = px(0.);
                cx_px
            } else {
                let height = bounds.size.height;
                let top = line_height * cursor_row as f32;
                if input.reveal_cursor {
                    if top < scroll_y {
                        scroll_y = top;
                    }
                    if top + line_height > scroll_y + height {
                        scroll_y = top + line_height - height;
                    }
                }
                let most = (line_height * input.layout.line_count() as f32 - height).max(px(0.));
                scroll_y = scroll_y.min(most).max(px(0.));
                scroll_x = px(0.);
                input.layout.x_in_row(
                    cursor_row,
                    cursor,
                    &source,
                    &input.content,
                    masked,
                    input.marked_range.as_ref(),
                    &text_system,
                )
            };

            let origin = point(bounds.left() - scroll_x, bounds.top() - scroll_y);
            let paint_rows =
                input
                    .layout
                    .visible_row_range(scroll_y, bounds.size.height, line_height);
            let shape_start = paint_rows.start.saturating_sub(OVERSCAN);
            let shape_end = (paint_rows.end + OVERSCAN).min(input.layout.line_count());

            for row in shape_start..shape_end {
                let _ = input.layout.ensure_row_shaped(
                    row,
                    &source,
                    input.marked_range.as_ref(),
                    &text_system,
                );
            }
            if cursor_row < input.layout.line_count()
                && (cursor_row < shape_start || cursor_row >= shape_end)
            {
                let _ = input.layout.ensure_row_shaped(
                    cursor_row,
                    &source,
                    input.marked_range.as_ref(),
                    &text_system,
                );
            }
            input
                .layout
                .prune_shaped(shape_start..shape_end, cursor_row);

            let mut visible_lines = Vec::with_capacity(paint_rows.len());
            for row in paint_rows.clone() {
                let top = origin.y + line_height * row as f32;
                if top + line_height < bounds.top() || top > bounds.bottom() {
                    continue;
                }
                if let Some(line) = input.layout.shaped_line(row) {
                    visible_lines.push((row, line.clone()));
                }
            }

            let (caret, selection) = input.ink.unwrap_or_else(|| {
                let accent = crate::tooltip::own_accent(window)
                    .unwrap_or_else(|| bay_theme::design::accent(false));
                (crate::ui::ink(accent).into(), crate::ui::selection(accent))
            });
            let selected = &input.selected_range;
            let mut selections = Vec::new();
            // A field nobody is typing in shows neither its selection nor its caret.
            if !selected.is_empty() && input.focus_handle.is_focused(window) {
                for row in paint_rows {
                    let top = origin.y + line_height * row as f32;
                    if top + line_height < bounds.top() || top > bounds.bottom() {
                        continue;
                    }
                    let Some(r) = input.layout.content_range(row) else {
                        continue;
                    };
                    let from = selected.start.max(r.start);
                    let to = selected.end.min(r.end);
                    let covers_break = selected.start <= r.end && selected.end > r.end;
                    if from >= to && !covers_break {
                        continue;
                    }
                    let left = input.layout.x_in_row(
                        row,
                        from.min(r.end),
                        &source,
                        &input.content,
                        masked,
                        input.marked_range.as_ref(),
                        &text_system,
                    );
                    let mut right = input.layout.x_in_row(
                        row,
                        to.max(r.start),
                        &source,
                        &input.content,
                        masked,
                        input.marked_range.as_ref(),
                        &text_system,
                    );
                    if covers_break {
                        right += px(5.);
                    }
                    selections.push(fill(
                        Bounds::from_corners(
                            point(origin.x + left, top),
                            point(origin.x + right, top + line_height),
                        ),
                        selection,
                    ));
                }
            }
            let cursor = selected.is_empty().then(|| {
                fill(
                    Bounds::new(
                        point(
                            origin.x + cursor_x - CARET / 2.,
                            origin.y + line_height * cursor_row as f32,
                        ),
                        size(CARET, line_height),
                    ),
                    caret,
                )
            });

            input.last_bounds = Some(bounds);
            input.scroll_x = scroll_x;
            input.scroll_y = scroll_y;
            input.reveal_cursor = false;

            let viewport_height_changed = before_viewport != input.viewport_height();
            let placeholder_offset_y = if placeholder {
                input.placeholder_offset_y
            } else {
                0.
            };

            PrepaintState {
                visible_lines,
                cursor,
                selections,
                scroll_x,
                scroll_y,
                focus_handle: input.focus_handle.clone(),
                line_height,
                placeholder_offset_y,
                viewport_height_changed,
            }
        })
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        prepaint: &mut PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = &prepaint.focus_handle;
        let line_height = prepaint.line_height;
        let placeholder_offset = prepaint.placeholder_offset_y;
        window.handle_input(
            focus,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        let origin = point(
            bounds.left() - prepaint.scroll_x,
            bounds.top() - prepaint.scroll_y,
        );
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for selection in prepaint.selections.drain(..) {
                window.paint_quad(selection);
            }
            for (row, line) in &prepaint.visible_lines {
                let top = origin.y + line_height * *row as f32;
                let _ = line.paint(
                    point(origin.x, top + px(placeholder_offset)),
                    line_height,
                    gpui::TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
        });
        if focus.is_focused(window)
            && let Some(cursor) = prepaint.cursor.take()
        {
            // Before the first letter, half of it is outside the text.
            let bounds = bounds.extend(gpui::Edges {
                left: CARET / 2.,
                ..Default::default()
            });
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                window.paint_quad(cursor);
            });
        }
        if prepaint.viewport_height_changed {
            self.input.update(cx, |_, cx| cx.notify());
        }
    }
}

/// Keeps the text system's cached layout intact while spacing this field's glyphs and caret positions.
pub(super) fn track_line(line: &mut gpui::ShapedLine, tracking: f32) {
    use unicode_segmentation::UnicodeSegmentation;
    let starts: Vec<usize> = line
        .text
        .grapheme_indices(true)
        .map(|(index, _)| index)
        .collect();
    let runs = shifted_runs(&line.runs, |index| {
        px(tracking * starts.partition_point(|start| *start < index) as f32)
    });
    let layout = gpui::LineLayout {
        font_size: line.font_size,
        width: line.width + px(tracking * starts.len() as f32),
        ascent: line.ascent,
        descent: line.descent,
        runs,
        len: line.len,
    };
    let destination: &mut std::sync::Arc<gpui::LineLayout> = line;
    *destination = std::sync::Arc::new(layout);
}

/// The runs with each glyph moved right by `offset` of its byte index, for spacing out a
/// shaped line by hand.
pub fn shifted_runs(
    runs: &[gpui::ShapedRun],
    offset: impl Fn(usize) -> gpui::Pixels,
) -> Vec<gpui::ShapedRun> {
    runs.iter()
        .map(|run| gpui::ShapedRun {
            font_id: run.font_id,
            glyphs: run
                .glyphs
                .iter()
                .map(|glyph| {
                    let mut glyph = glyph.clone();
                    glyph.position.x += offset(glyph.index);
                    glyph
                })
                .collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tracking_keeps_caret_offsets_and_cached_glyphs_consistent() {
        let mut line = gpui::ShapedLine::default();
        line.text = "AéB".into();
        let layout: &mut std::sync::Arc<gpui::LineLayout> = &mut line;
        *layout = std::sync::Arc::new(gpui::LineLayout {
            width: px(30.),
            len: 4,
            runs: vec![gpui::ShapedRun {
                font_id: gpui::FontId(0),
                glyphs: [(0, 0.), (1, 10.), (3, 20.)]
                    .map(|(index, x)| gpui::ShapedGlyph {
                        id: gpui::GlyphId(0),
                        position: point(px(x), px(0.)),
                        index,
                        is_emoji: false,
                    })
                    .into_iter()
                    .collect(),
            }],
            ..Default::default()
        });
        let cached = line.clone();
        track_line(&mut line, 2.);
        assert_eq!(line.x_for_index(3), px(24.));
        assert_eq!(line.closest_index_for_x(px(23.)), 3);
        assert_eq!(line.x_for_index(4), px(36.));
        assert_eq!(cached.width, px(30.));
        assert_eq!(cached.runs[0].glyphs[2].position.x, px(20.));
    }
}
