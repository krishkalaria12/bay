//! The field's drawing: its rows shaped (wrapped in a multi-line field), the selection, the caret, and the scroll that
//! keeps the caret in view.

use std::ops::Range;

use gpui::{
    App, Bounds, ContentMask, ElementId, ElementInputHandler, Entity, GlobalElementId,
    IndentAdjustment, LayoutId, LineFragment, PaintQuad, Pixels, SharedString, Style, TextRun,
    UnderlineStyle, Window, fill, point, prelude::*, px, relative, size,
};

use super::{InputLine, TextInput, display};

/// The caret's width; it stands between two letters, half over each side.
const CARET: Pixels = px(2.);

pub(super) struct TextElement {
    pub(super) input: Entity<TextInput>,
}

pub(super) struct PrepaintState {
    lines: Vec<InputLine>,
    cursor: Option<PaintQuad>,
    selections: Vec<PaintQuad>,
    scroll_x: Pixels,
    scroll_y: Pixels,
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
        let input = self.input.read(cx);
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = input.line_height();
        let placeholder = input.content.is_empty();
        let masked = input.masked && !placeholder;
        let source = if placeholder {
            input.placeholder.clone()
        } else {
            input.content.clone()
        };
        let color = if placeholder {
            input
                .placeholder_color
                .unwrap_or_else(|| style.color.opacity(0.45))
        } else {
            style.color
        };

        let ranges: Vec<Range<usize>> = if input.rows == 1 {
            std::iter::once(0..source.len()).collect()
        } else if masked {
            display::lines(&source)
        } else {
            let mut wrapper = cx.text_system().line_wrapper(style.font(), font_size);
            let width = bounds.size.width.max(px(1.));
            display::lines(&source)
                .into_iter()
                .flat_map(|paragraph| {
                    let fragments = [LineFragment::text(&source[paragraph.clone()])];
                    let breaks: Vec<usize> = wrapper
                        .wrap_line(&fragments, width, IndentAdjustment::NoIndent)
                        .map(|boundary| paragraph.start + boundary.ix)
                        .collect();
                    display::split(paragraph, &breaks)
                })
                .collect()
        };

        let mut lines = Vec::with_capacity(ranges.len());
        for range in ranges {
            let original = &source[range.clone()];
            let text: SharedString = display::text(original, masked).into();
            let run = TextRun {
                len: text.len(),
                font: style.font(),
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let marked = input
                .marked_range
                .as_ref()
                .filter(|m| !placeholder && m.start < range.end && m.end > range.start);
            let runs = match marked {
                Some(marked) => {
                    let from = display::to_display(
                        original,
                        marked.start.saturating_sub(range.start),
                        masked,
                    );
                    let to = display::to_display(
                        original,
                        marked.end.min(range.end) - range.start,
                        masked,
                    );
                    [
                        TextRun {
                            len: from,
                            ..run.clone()
                        },
                        TextRun {
                            len: to.saturating_sub(from),
                            underline: Some(UnderlineStyle {
                                color: Some(color),
                                thickness: px(1.),
                                wavy: false,
                            }),
                            ..run.clone()
                        },
                        TextRun {
                            len: text.len().saturating_sub(to),
                            ..run
                        },
                    ]
                    .into_iter()
                    .filter(|r| r.len > 0)
                    .collect()
                }
                None => vec![run],
            };
            let mut line = window
                .text_system()
                .shape_line(text, font_size, &runs, None);
            if input.rows == 1 && input.tracking != 0. {
                track_line(&mut line, input.tracking);
            }
            lines.push(InputLine {
                range: if placeholder { 0..0 } else { range },
                line,
            });
        }

        let cursor = input.cursor_offset();
        let cursor_row = if placeholder {
            0
        } else {
            display::row_of(lines.iter().map(|l| &l.range), cursor)
        };
        let cursor_x = lines
            .get(cursor_row)
            .map_or(px(0.), |line| input.x_in(line, cursor));

        // Scroll so the caret shows, unless the person scrolled away from it.
        let mut scroll_x = input.scroll_x;
        let mut scroll_y = input.scroll_y;
        if input.rows == 1 {
            let width = lines.first().map_or(px(0.), |line| line.line.width);
            let room = bounds.size.width - CARET;
            if input.reveal_cursor {
                if cursor_x < scroll_x {
                    scroll_x = cursor_x;
                }
                if cursor_x - scroll_x > room {
                    scroll_x = cursor_x - room;
                }
            }
            scroll_x = scroll_x.min((width - room).max(px(0.))).max(px(0.));
            scroll_y = px(0.);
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
            let most = (line_height * lines.len() as f32 - height).max(px(0.));
            scroll_y = scroll_y.min(most).max(px(0.));
            scroll_x = px(0.);
        }
        let origin = point(bounds.left() - scroll_x, bounds.top() - scroll_y);

        let (caret, selection) = input.ink.unwrap_or_else(|| {
            let accent = crate::tooltip::own_accent(window)
                .unwrap_or_else(|| bay_theme::design::accent(false));
            (crate::ui::ink(accent).into(), crate::ui::selection(accent))
        });
        let selected = &input.selected_range;
        let mut selections = Vec::new();
        // A field nobody is typing in shows neither its selection nor its caret.
        if !selected.is_empty() && input.focus_handle.is_focused(window) {
            for (row, line) in lines.iter().enumerate() {
                let r = &line.range;
                let from = selected.start.max(r.start);
                let to = selected.end.min(r.end);
                let covers_break = selected.start <= r.end && selected.end > r.end;
                if from >= to && !covers_break {
                    continue;
                }
                let left = input.x_in(line, from.min(r.end));
                let mut right = input.x_in(line, to.max(r.start));
                if covers_break {
                    right += px(5.);
                }
                let top = origin.y + line_height * row as f32;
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
        PrepaintState {
            lines,
            cursor,
            selections,
            scroll_x,
            scroll_y,
        }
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
        let input = self.input.read(cx);
        let (focus, line_height, laid_out, placeholder_offset) = (
            input.focus_handle.clone(),
            input.line_height(),
            input.content.clone(),
            if input.content.is_empty() {
                input.placeholder_offset_y
            } else {
                0.
            },
        );
        window.handle_input(
            &focus,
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
            for (row, line) in prepaint.lines.iter().enumerate() {
                let top = origin.y + line_height * row as f32;
                if top + line_height < bounds.top() || top > bounds.bottom() {
                    continue;
                }
                let _ = line.line.paint(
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
        self.input.update(cx, |input, cx| {
            let before = input.viewport_height();
            input.layout = std::mem::take(&mut prepaint.lines);
            input.laid_out = laid_out;
            input.last_bounds = Some(bounds);
            input.scroll_x = prepaint.scroll_x;
            input.scroll_y = prepaint.scroll_y;
            input.reveal_cursor = false;
            if before != input.viewport_height() {
                cx.notify();
            }
        });
    }
}

/// Keeps the text system's cached layout intact while spacing this field's glyphs and caret positions.
fn track_line(line: &mut gpui::ShapedLine, tracking: f32) {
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
