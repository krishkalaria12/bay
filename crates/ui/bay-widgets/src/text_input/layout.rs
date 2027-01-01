//! Cached paragraph wrapping and viewport-windowed line shaping for [`super::TextInput`].
//!
//! Keeps exact wrapped-row byte ranges for the entire document (updated incrementally for single-edit
//! typing) while shaping only rows intersecting the visible viewport (plus overscan and on-demand
//! single-row lookups for cursor/IME/hit-testing).

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use gpui::{
    Font, Hsla, IndentAdjustment, LineFragment, LineWrapperHandle, Pixels, ShapedLine,
    SharedString, TextRun, TextSystem, UnderlineStyle, WindowTextSystem, px,
};
use smallvec::SmallVec;

use super::display;

/// Extra rows shaped above and below the visible viewport to absorb small scroll ticks smoothly.
pub const OVERSCAN: usize = 4;

/// Margin around the visible window retained when pruning the shaped-line cache.
const KEEP_MARGIN: usize = 64;

/// Maximum cached `ShapedLine`s retained before pruning entries outside the keep window.
const MAX_SHAPED_CACHE: usize = 256;

/// Parameters that determine wrapped row byte ranges (`ranges`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WrapKey {
    pub multiline: bool,
    pub placeholder: bool,
    pub masked: bool,
    /// Wrap width bits when `multiline && !masked`; 0 otherwise.
    pub wrap_width_bits: u32,
    /// Font size bits when `multiline && !masked`; 0 otherwise.
    pub font_size_bits: u32,
    /// Font when `multiline && !masked`; `None` otherwise.
    pub font: Option<Font>,
}

impl WrapKey {
    pub fn new(
        multiline: bool,
        placeholder: bool,
        masked: bool,
        wrap_width: Pixels,
        font_size: Pixels,
        font: &Font,
    ) -> Self {
        let wraps = multiline && !masked;
        Self {
            multiline,
            placeholder,
            masked,
            wrap_width_bits: if wraps {
                f32::from(wrap_width.max(px(1.))).to_bits()
            } else {
                0
            },
            font_size_bits: if wraps {
                f32::from(font_size).to_bits()
            } else {
                0
            },
            font: wraps.then(|| font.clone()),
        }
    }
}

/// Parameters that determine glyph shaping for a row given its byte range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShapeKey {
    pub font: Font,
    pub font_size_bits: u32,
    pub color_bits: [u32; 4],
    pub masked: bool,
    pub placeholder: bool,
    pub multiline: bool,
    /// Grapheme tracking bits when `!multiline`; 0.0 bits otherwise.
    pub tracking_bits: u32,
}

impl ShapeKey {
    pub fn new(
        font: &Font,
        font_size: Pixels,
        color: Hsla,
        masked: bool,
        placeholder: bool,
        multiline: bool,
        tracking: f32,
    ) -> Self {
        Self {
            font: font.clone(),
            font_size_bits: f32::from(font_size).to_bits(),
            color_bits: [
                color.h.to_bits(),
                color.s.to_bits(),
                color.l.to_bits(),
                color.a.to_bits(),
            ],
            masked,
            placeholder,
            multiline,
            tracking_bits: if !multiline {
                tracking.to_bits()
            } else {
                0.0f32.to_bits()
            },
        }
    }

    fn font_size(&self) -> Pixels {
        px(f32::from_bits(self.font_size_bits))
    }

    fn color(&self) -> Hsla {
        Hsla {
            h: f32::from_bits(self.color_bits[0]),
            s: f32::from_bits(self.color_bits[1]),
            l: f32::from_bits(self.color_bits[2]),
            a: f32::from_bits(self.color_bits[3]),
        }
    }

    fn tracking(&self) -> f32 {
        f32::from_bits(self.tracking_bits)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ParagraphSpan {
    /// Byte range of this paragraph in `source` (excluding any `\n`).
    bytes: Range<usize>,
    /// Index range in `TextLayout::ranges` of the wrapped rows belonging to this paragraph.
    rows: Range<usize>,
}

#[derive(Clone, Debug, Default)]
enum PendingEdit {
    #[default]
    None,
    Splice {
        old_range: Range<usize>,
        new_len: usize,
    },
    Full,
}

#[derive(Clone)]
struct CachedShapedLine {
    /// Local byte range within the row underlined for IME composition (`None` when unmarked).
    marked_local: Option<Range<usize>>,
    line: ShapedLine,
}

/// Cached wrapped row ranges and sparse viewport-windowed `ShapedLine` store for a [`super::TextInput`].
#[derive(Default)]
pub struct TextLayout {
    wrap_key: Option<WrapKey>,
    shape_key: Option<ShapeKey>,
    /// Revision of the laid-out `source` (`content_rev` when non-empty, `placeholder_rev` when empty).
    laid_out_rev: u64,
    pending_edit: PendingEdit,
    /// Byte ranges in `source` for every wrapped visual row.
    ranges: Vec<Range<usize>>,
    /// Paragraph-to-row index mapping for incremental single-paragraph re-wrapping (multiline unmasked).
    paragraphs: Vec<ParagraphSpan>,
    /// Sparse cache of shaped rows (viewport + overscan + cursor + recent lookups), bounded on prepaint.
    shaped: HashMap<usize, CachedShapedLine>,
}

impl TextLayout {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn line_count(&self) -> usize {
        self.ranges.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    pub fn is_placeholder(&self) -> bool {
        self.wrap_key.as_ref().is_some_and(|k| k.placeholder)
    }

    /// Number of currently cached shaped rows (useful for diagnostics & tests).
    pub fn cached_shaped_count(&self) -> usize {
        self.shaped.len()
    }

    /// Whether the cached wrapped ranges match the current content (or placeholder when empty).
    pub fn is_current(&self, content_rev: u64, placeholder_rev: u64, content_empty: bool) -> bool {
        let Some(key) = self.wrap_key.as_ref() else {
            return false;
        };
        if !matches!(self.pending_edit, PendingEdit::None) {
            return false;
        }
        if content_empty {
            key.placeholder && self.laid_out_rev == placeholder_rev
        } else {
            !key.placeholder && self.laid_out_rev == content_rev
        }
    }

    /// Marks the entire wrapped layout dirty (e.g. `set_text`, undo/redo).
    pub fn mark_full_edit(&mut self) {
        self.pending_edit = PendingEdit::Full;
    }

    /// Records a single byte-range replacement for incremental paragraph re-wrapping on next sync.
    pub fn record_splice(&mut self, old_range: Range<usize>, new_len: usize) {
        if matches!(self.pending_edit, PendingEdit::None)
            && self
                .wrap_key
                .as_ref()
                .is_some_and(|k| k.multiline && !k.placeholder && !k.masked)
            && !self.paragraphs.is_empty()
        {
            self.pending_edit = PendingEdit::Splice { old_range, new_len };
        } else {
            self.pending_edit = PendingEdit::Full;
        }
    }

    /// Returns the wrapped row ranges in `source` (primarily for parity tests & diagnostics).
    pub fn ranges(&self) -> &[Range<usize>] {
        &self.ranges
    }

    /// The row byte range in `content` (`0..0` when showing the placeholder).
    pub fn content_range(&self, row: usize) -> Option<Range<usize>> {
        if row >= self.ranges.len() {
            return None;
        }
        if self.is_placeholder() {
            Some(0..0)
        } else {
            Some(self.ranges[row].clone())
        }
    }

    /// The visual row containing `offset` in `content` (O(log N) binary search).
    pub fn row_of(&self, offset: usize) -> usize {
        if self.is_placeholder() {
            0
        } else {
            display::row_of_slice(&self.ranges, offset)
        }
    }

    /// Returns the conservative range of rows intersecting `[scroll_y, scroll_y + viewport_height]`.
    pub fn visible_row_range(
        &self,
        scroll_y: Pixels,
        viewport_height: Pixels,
        line_height: Pixels,
    ) -> Range<usize> {
        let count = self.ranges.len();
        if count == 0 {
            return 0..0;
        }
        let lh = f32::from(line_height).max(1.);
        let sy = f32::from(scroll_y).max(0.);
        let vh = f32::from(viewport_height).max(0.);
        let start = ((sy / lh).floor() as isize - 1).max(0) as usize;
        let end = (((sy + vh) / lh).ceil() as usize + 1).min(count);
        let start = start.min(count);
        start..end.max(start)
    }

    /// Ensures wrapped row byte ranges match `(source, source_rev, wrap_key)`.
    ///
    /// - Cache hit (scroll, cursor move, selection drag, blink): O(1), wraps 0 paragraphs.
    /// - Single edit in multiline unmasked document: re-wraps only the touched paragraph(s) and
    ///   preserves cached `ShapedLine`s for untouched rows.
    /// - Initial open, width/font/mode change, or full replacement: full wrap, clears shaped cache.
    pub fn sync_wrap(
        &mut self,
        source: &str,
        source_rev: u64,
        wrap_key: WrapKey,
        text_system: &Arc<TextSystem>,
    ) {
        if self.wrap_key.as_ref() == Some(&wrap_key)
            && self.laid_out_rev == source_rev
            && matches!(self.pending_edit, PendingEdit::None)
        {
            return;
        }

        if self.wrap_key.as_ref() == Some(&wrap_key)
            && wrap_key.multiline
            && !wrap_key.placeholder
            && !wrap_key.masked
            && !self.paragraphs.is_empty()
            && let PendingEdit::Splice { old_range, new_len } = self.pending_edit.clone()
            && self.try_apply_incremental_splice(
                source,
                source_rev,
                &wrap_key,
                old_range,
                new_len,
                text_system,
            )
        {
            return;
        }

        self.rebuild_wrap_full(source, source_rev, wrap_key, text_system);
    }

    fn try_apply_incremental_splice(
        &mut self,
        source: &str,
        source_rev: u64,
        wrap_key: &WrapKey,
        old_range: Range<usize>,
        new_len: usize,
        text_system: &Arc<TextSystem>,
    ) -> bool {
        let Some(last_paragraph) = self.paragraphs.last() else {
            return false;
        };
        let old_source_len = last_paragraph.bytes.end;
        if old_range.start > old_range.end || old_range.end > old_source_len {
            return false;
        }
        let delta = new_len as isize - (old_range.end - old_range.start) as isize;
        let expected_len = old_source_len as isize + delta;
        if expected_len < 0 || expected_len as usize != source.len() {
            return false;
        }

        let first_p = self
            .paragraphs
            .partition_point(|p| p.bytes.end < old_range.start);
        let last_p = self
            .paragraphs
            .partition_point(|p| p.bytes.start <= old_range.end)
            .saturating_sub(1)
            .max(first_p);
        if first_p >= self.paragraphs.len() || last_p >= self.paragraphs.len() {
            return false;
        }

        let old_byte_start = self.paragraphs[first_p].bytes.start;
        let old_byte_end = self.paragraphs[last_p].bytes.end;
        let new_byte_end_isize = old_byte_end as isize + delta;
        if new_byte_end_isize < old_byte_start as isize
            || new_byte_end_isize as usize > source.len()
        {
            return false;
        }
        let new_byte_end = new_byte_end_isize as usize;
        if !source.is_char_boundary(old_byte_start) || !source.is_char_boundary(new_byte_end) {
            return false;
        }

        let old_row_start = self.paragraphs[first_p].rows.start;
        let old_row_end = self.paragraphs[last_p].rows.end;

        let Some(font) = wrap_key.font.as_ref() else {
            return false;
        };
        let font_size = px(f32::from_bits(wrap_key.font_size_bits));
        let wrap_width = px(f32::from_bits(wrap_key.wrap_width_bits));
        let mut wrapper = text_system.line_wrapper(font.clone(), font_size);

        let (new_paragraphs, new_rows) = wrap_segment(
            source,
            old_byte_start..new_byte_end,
            old_row_start,
            wrap_width,
            &mut wrapper,
        );

        let old_row_count = old_row_end - old_row_start;
        let new_row_count = new_rows.len();
        let row_delta = new_row_count as isize - old_row_count as isize;

        if row_delta == 0 {
            self.ranges[old_row_start..old_row_end].clone_from_slice(&new_rows);
        } else {
            self.ranges.splice(old_row_start..old_row_end, new_rows);
        }
        let new_row_end = old_row_start + new_row_count;
        if delta != 0 {
            for range in &mut self.ranges[new_row_end..] {
                range.start = (range.start as isize + delta) as usize;
                range.end = (range.end as isize + delta) as usize;
            }
        }

        let old_p_count = last_p - first_p + 1;
        let new_p_count = new_paragraphs.len();
        if new_p_count == old_p_count {
            self.paragraphs[first_p..=last_p].clone_from_slice(&new_paragraphs);
        } else {
            self.paragraphs.splice(first_p..=last_p, new_paragraphs);
        }
        if delta != 0 || row_delta != 0 {
            for p in &mut self.paragraphs[first_p + new_p_count..] {
                p.bytes.start = (p.bytes.start as isize + delta) as usize;
                p.bytes.end = (p.bytes.end as isize + delta) as usize;
                p.rows.start = (p.rows.start as isize + row_delta) as usize;
                p.rows.end = (p.rows.end as isize + row_delta) as usize;
            }
        }

        if row_delta == 0 {
            for row in old_row_start..old_row_end {
                self.shaped.remove(&row);
            }
        } else if !self.shaped.is_empty() {
            let mut shifted = HashMap::with_capacity(self.shaped.len());
            for (row, entry) in self.shaped.drain() {
                if row < old_row_start {
                    shifted.insert(row, entry);
                } else if row >= old_row_end {
                    shifted.insert((row as isize + row_delta) as usize, entry);
                }
            }
            self.shaped = shifted;
        }

        self.laid_out_rev = source_rev;
        self.pending_edit = PendingEdit::None;
        true
    }

    fn rebuild_wrap_full(
        &mut self,
        source: &str,
        source_rev: u64,
        wrap_key: WrapKey,
        text_system: &Arc<TextSystem>,
    ) {
        if !wrap_key.multiline {
            self.ranges.clear();
            self.ranges.push(0..source.len());
            self.paragraphs.clear();
        } else if wrap_key.masked {
            self.ranges = display::lines(source);
            self.paragraphs.clear();
        } else {
            let font = wrap_key
                .font
                .as_ref()
                .expect("multiline unmasked WrapKey carries a font");
            let font_size = px(f32::from_bits(wrap_key.font_size_bits));
            let wrap_width = px(f32::from_bits(wrap_key.wrap_width_bits));
            let mut wrapper = text_system.line_wrapper(font.clone(), font_size);
            let (paragraphs, rows) =
                wrap_segment(source, 0..source.len(), 0, wrap_width, &mut wrapper);
            self.paragraphs = paragraphs;
            self.ranges = rows;
        }

        self.shaped.clear();
        self.wrap_key = Some(wrap_key);
        self.laid_out_rev = source_rev;
        self.pending_edit = PendingEdit::None;
    }

    /// Updates shaping parameters; clears cached `ShapedLine`s only when visual style changed.
    pub fn sync_shape_key(&mut self, shape_key: ShapeKey) {
        if self.shape_key.as_ref() != Some(&shape_key) {
            self.shaped.clear();
            self.shape_key = Some(shape_key);
        }
    }

    /// Returns a cached shaped line for `row` if already present.
    pub fn shaped_line(&self, row: usize) -> Option<&ShapedLine> {
        self.shaped.get(&row).map(|entry| &entry.line)
    }

    /// Ensures `row` is shaped for the current `source` and `marked_range`, shaping at most 1 line on miss.
    pub fn ensure_row_shaped(
        &mut self,
        row: usize,
        source: &SharedString,
        marked_range: Option<&Range<usize>>,
        text_system: &WindowTextSystem,
    ) -> Option<&ShapedLine> {
        let range = self.ranges.get(row)?;
        if range.end > source.len()
            || !source.is_char_boundary(range.start)
            || !source.is_char_boundary(range.end)
        {
            return None;
        }
        let shape_key = self.shape_key.as_ref()?;
        let want_marked = marked_local_for_row(marked_range, shape_key.placeholder, range);

        let hit = self
            .shaped
            .get(&row)
            .is_some_and(|cached| cached.marked_local == want_marked);
        if !hit {
            let line = shape_row(source, range, shape_key, want_marked.as_ref(), text_system);
            self.shaped.insert(
                row,
                CachedShapedLine {
                    marked_local: want_marked,
                    line,
                },
            );
        }
        self.shaped.get(&row).map(|cached| &cached.line)
    }

    /// Bounds the sparse shaped-line cache after prepainting a viewport window.
    pub fn prune_shaped(&mut self, keep_rows: Range<usize>, cursor_row: usize) {
        if self.shaped.len() > MAX_SHAPED_CACHE {
            let keep_start = keep_rows.start.saturating_sub(KEEP_MARGIN);
            let keep_end = (keep_rows.end + KEEP_MARGIN).min(self.ranges.len());
            self.shaped
                .retain(|&row, _| (row >= keep_start && row < keep_end) || row == cursor_row);
        }
    }

    /// Where `offset` sits horizontally across visual `row` (shaping `row` on demand if uncached).
    #[allow(clippy::too_many_arguments)]
    pub fn x_in_row(
        &mut self,
        row: usize,
        offset: usize,
        source: &SharedString,
        content: &str,
        masked: bool,
        marked_range: Option<&Range<usize>>,
        text_system: &WindowTextSystem,
    ) -> Pixels {
        let Some(range) = self.content_range(row) else {
            return px(0.);
        };
        let Some(line) = self.ensure_row_shaped(row, source, marked_range, text_system) else {
            return px(0.);
        };
        let start = range.start;
        let at = offset.clamp(start, range.end) - start;
        line.x_for_index(display::to_display(&content[range], at, masked))
    }

    /// The byte offset nearest `x` on visual `row` (shaping `row` on demand if uncached).
    /// A wrapped row's end stays on that row rather than jumping onto the following row.
    #[allow(clippy::too_many_arguments)]
    pub fn index_in_row(
        &mut self,
        row: usize,
        x: Pixels,
        source: &SharedString,
        content: &str,
        masked: bool,
        marked_range: Option<&Range<usize>>,
        text_system: &WindowTextSystem,
    ) -> usize {
        let Some(range) = self.content_range(row) else {
            return 0;
        };
        let Some(line) = self.ensure_row_shaped(row, source, marked_range, text_system) else {
            return range.start;
        };
        let value = &content[range.clone()];
        let at = range.start + display::from_display(value, line.closest_index_for_x(x), masked);
        if at == range.end && display::wraps_after(content, &range) {
            display::previous_grapheme_boundary(content, at).max(range.start)
        } else {
            at
        }
    }
}

fn wrap_segment(
    source: &str,
    segment: Range<usize>,
    first_row: usize,
    wrap_width: Pixels,
    wrapper: &mut LineWrapperHandle,
) -> (Vec<ParagraphSpan>, Vec<Range<usize>>) {
    let slice = &source[segment.clone()];
    let mut paragraphs = Vec::new();
    let mut rows = Vec::new();
    let mut breaks = Vec::new();
    let mut next_row = first_row;

    let mut para_start = 0;
    let mut push_paragraph = |local_start: usize, local_end: usize| {
        let abs_start = segment.start + local_start;
        let abs_end = segment.start + local_end;
        let para_range = abs_start..abs_end;
        let row_start = next_row;
        let para_text = &source[para_range.clone()];
        if para_text.is_empty() {
            rows.push(para_range.clone());
            next_row += 1;
        } else {
            breaks.clear();
            let fragments = [LineFragment::text(para_text)];
            breaks.extend(
                wrapper
                    .wrap_line(&fragments, wrap_width, IndentAdjustment::NoIndent)
                    .map(|boundary| abs_start + boundary.ix),
            );
            let mut from = abs_start;
            for &at in &breaks {
                if at > from && at < abs_end {
                    rows.push(from..at);
                    from = at;
                    next_row += 1;
                }
            }
            rows.push(from..abs_end);
            next_row += 1;
        }
        paragraphs.push(ParagraphSpan {
            bytes: para_range,
            rows: row_start..next_row,
        });
    };

    for (at, _) in slice.match_indices('\n') {
        push_paragraph(para_start, at);
        para_start = at + 1;
    }
    push_paragraph(para_start, slice.len());

    (paragraphs, rows)
}

fn marked_local_for_row(
    marked_range: Option<&Range<usize>>,
    placeholder: bool,
    range: &Range<usize>,
) -> Option<Range<usize>> {
    let marked = marked_range?;
    if placeholder || marked.start >= range.end || marked.end <= range.start {
        return None;
    }
    Some(marked.start.saturating_sub(range.start)..marked.end.min(range.end) - range.start)
}

fn shape_row(
    source: &SharedString,
    range: &Range<usize>,
    shape_key: &ShapeKey,
    marked_local: Option<&Range<usize>>,
    text_system: &WindowTextSystem,
) -> ShapedLine {
    let original = &source[range.clone()];
    let text = display::shared_text(source, range, shape_key.masked, shape_key.multiline);
    let font_size = shape_key.font_size();
    let color = shape_key.color();
    let run = TextRun {
        len: text.len(),
        font: shape_key.font.clone(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let mut line = match marked_local {
        Some(local) => {
            let from = display::to_display(original, local.start, shape_key.masked);
            let to = display::to_display(original, local.end, shape_key.masked);
            let mut runs = SmallVec::<[TextRun; 3]>::new();
            if from > 0 {
                runs.push(TextRun {
                    len: from,
                    ..run.clone()
                });
            }
            let marked_len = to.saturating_sub(from);
            if marked_len > 0 {
                runs.push(TextRun {
                    len: marked_len,
                    underline: Some(UnderlineStyle {
                        color: Some(color),
                        thickness: px(1.),
                        wavy: false,
                    }),
                    ..run.clone()
                });
            }
            let tail_len = text.len().saturating_sub(to);
            if tail_len > 0 {
                runs.push(TextRun {
                    len: tail_len,
                    ..run
                });
            }
            text_system.shape_line(text, font_size, &runs, None)
        }
        None => text_system.shape_line(text, font_size, std::slice::from_ref(&run), None),
    };
    let tracking = shape_key.tracking();
    if !shape_key.multiline && tracking != 0. {
        super::element::track_line(&mut line, tracking);
    }
    line
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use gpui::{
        Bounds, DevicePixels, FontId, FontMetrics, FontRun, GlyphId, LineLayout, NoopTextSystem,
        PlatformTextSystem, RenderGlyphParams, Result, Size, TextRenderingMode, hsla,
    };

    use super::*;

    /// Wraps `NoopTextSystem` while counting actual `layout_line` invocations.
    struct CountingTextSystem {
        inner: NoopTextSystem,
        layout_calls: AtomicUsize,
    }

    impl CountingTextSystem {
        fn new() -> Self {
            Self {
                inner: NoopTextSystem::new(),
                layout_calls: AtomicUsize::new(0),
            }
        }

        fn take_layout_calls(&self) -> usize {
            self.layout_calls.swap(0, Ordering::SeqCst)
        }
    }

    impl PlatformTextSystem for CountingTextSystem {
        fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
            self.inner.add_fonts(fonts)
        }
        fn all_font_names(&self) -> Vec<String> {
            self.inner.all_font_names()
        }
        fn font_id(&self, descriptor: &Font) -> Result<FontId> {
            self.inner.font_id(descriptor)
        }
        fn font_metrics(&self, font_id: FontId) -> FontMetrics {
            self.inner.font_metrics(font_id)
        }
        fn typographic_bounds(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Bounds<f32>> {
            self.inner.typographic_bounds(font_id, glyph_id)
        }
        fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Size<f32>> {
            self.inner.advance(font_id, glyph_id)
        }
        fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
            self.inner.glyph_for_char(font_id, ch)
        }
        fn glyph_raster_bounds(&self, params: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
            self.inner.glyph_raster_bounds(params)
        }
        fn rasterize_glyph(
            &self,
            params: &RenderGlyphParams,
            raster_bounds: Bounds<DevicePixels>,
        ) -> Result<(Size<DevicePixels>, Vec<u8>)> {
            self.inner.rasterize_glyph(params, raster_bounds)
        }
        fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
            self.layout_calls.fetch_add(1, Ordering::SeqCst);
            self.inner.layout_line(text, font_size, runs)
        }
        fn recommended_rendering_mode(
            &self,
            font_id: FontId,
            font_size: Pixels,
        ) -> TextRenderingMode {
            self.inner.recommended_rendering_mode(font_id, font_size)
        }
    }

    fn make_systems() -> (Arc<CountingTextSystem>, Arc<TextSystem>, WindowTextSystem) {
        let counting = Arc::new(CountingTextSystem::new());
        let ts = Arc::new(TextSystem::new(counting.clone()));
        let wts = WindowTextSystem::new(ts.clone());
        (counting, ts, wts)
    }

    fn naive_wrap(
        source: &str,
        width: Pixels,
        font: &Font,
        font_size: Pixels,
        ts: &Arc<TextSystem>,
    ) -> Vec<Range<usize>> {
        let mut wrapper = ts.line_wrapper(font.clone(), font_size);
        display::lines(source)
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
    }

    fn sample_doc(paragraphs: usize) -> SharedString {
        let mut out = String::with_capacity(paragraphs * 80);
        for i in 0..paragraphs {
            match i % 5 {
                0 => out.push_str(&format!("## Heading {i} with café & 日本語\n")),
                1 => out.push_str(&format!(
                    "||ads-tracker-{i:04}.example.com^$third-party,script,domain=~allow-{i}.org\n"
                )),
                2 => out.push_str(&format!(
                    "Paragraph {i} contains enough prose words to wrap cleanly across multiple visual lines at 320px width.\n"
                )),
                3 => out.push('\n'),
                _ => out.push_str(&format!("Emoji line {i}: a👨‍👩‍👧‍👦e\u{301} end\n")),
            }
        }
        out.into()
    }

    #[test]
    fn multiline_viewport_shaping_matches_full_shaping_and_bounds_work() {
        let (counting, ts, wts) = make_systems();
        let doc = sample_doc(3_000);
        let font = Font::default();
        let font_size = px(15.);
        let line_height = px(22.);
        let width = px(320.);
        let viewport_h = px(440.);
        let color = hsla(0., 0., 0.9, 1.);

        let expected_ranges = naive_wrap(&doc, width, &font, font_size, &ts);
        let mut layout = TextLayout::new();
        let wrap_key = WrapKey::new(true, false, false, width, font_size, &font);
        let shape_key = ShapeKey::new(&font, font_size, color, false, false, true, 0.);

        layout.sync_wrap(&doc, 1, wrap_key.clone(), &ts);
        layout.sync_shape_key(shape_key.clone());
        assert_eq!(layout.ranges(), expected_ranges.as_slice());
        assert!(layout.line_count() > 4_000);

        // Shape only visible rows + overscan at scroll_y = 0.
        counting.take_layout_calls();
        let visible = layout.visible_row_range(px(0.), viewport_h, line_height);
        let shape_start = visible.start.saturating_sub(OVERSCAN);
        let shape_end = (visible.end + OVERSCAN).min(layout.line_count());
        for row in shape_start..shape_end {
            assert!(layout.ensure_row_shaped(row, &doc, None, &wts).is_some());
        }
        let initial_shapes = counting.take_layout_calls();
        assert!(
            initial_shapes <= 40,
            "expected <= 40 shaped lines on initial 3k-line render, got {initial_shapes}"
        );

        // Repeated frame (cursor move / selection drag / blink): 0 wrap, 0 shapes.
        layout.sync_wrap(&doc, 1, wrap_key.clone(), &ts);
        layout.sync_shape_key(shape_key.clone());
        for row in shape_start..shape_end {
            assert!(layout.ensure_row_shaped(row, &doc, None, &wts).is_some());
        }
        assert_eq!(
            counting.take_layout_calls(),
            0,
            "cursor/selection frame must not re-shape cached lines"
        );

        // Scroll through the entire 3,000-line doc and verify bounded shaped cache.
        for step in 0..80 {
            let sy = px(step as f32 * 440.);
            let vis = layout.visible_row_range(sy, viewport_h, line_height);
            let s0 = vis.start.saturating_sub(OVERSCAN);
            let s1 = (vis.end + OVERSCAN).min(layout.line_count());
            for row in s0..s1 {
                let _ = layout.ensure_row_shaped(row, &doc, None, &wts);
            }
            layout.prune_shaped(s0..s1, 0);
            assert!(
                layout.cached_shaped_count() <= MAX_SHAPED_CACHE,
                "shaped cache exceeded bound: {}",
                layout.cached_shaped_count()
            );
        }

        // On-demand hit-test & x_in_row parity on an offscreen row (row 1500) + wrapped row end.
        let target_row = 1500.min(layout.line_count() - 1);
        let target_range = layout.content_range(target_row).unwrap();
        let full_text = SharedString::new(&doc[target_range.clone()]);
        let run = TextRun {
            len: full_text.len(),
            font: font.clone(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let expected_line = wts.shape_line(full_text, font_size, &[run], None);
        for off in [
            target_range.start,
            (target_range.start + target_range.end) / 2,
            target_range.end,
        ] {
            let off = if doc.is_char_boundary(off) {
                off
            } else {
                target_range.start
            };
            let got_x = layout.x_in_row(target_row, off, &doc, &doc, false, None, &wts);
            let expected_x = expected_line.x_for_index(off - target_range.start);
            assert_eq!(got_x, expected_x);
            let got_idx = layout.index_in_row(target_row, got_x, &doc, &doc, false, None, &wts);
            let raw_idx = target_range.start + expected_line.closest_index_for_x(got_x);
            let expected_idx =
                if raw_idx == target_range.end && display::wraps_after(&doc, &target_range) {
                    display::previous_grapheme_boundary(&doc, raw_idx).max(target_range.start)
                } else {
                    raw_idx
                };
            assert_eq!(got_idx, expected_idx);
        }

        // Resize width triggers clean re-wrap matching naive wrap at new width.
        let narrow_width = px(200.);
        let narrow_wrap_key = WrapKey::new(true, false, false, narrow_width, font_size, &font);
        layout.sync_wrap(&doc, 1, narrow_wrap_key, &ts);
        assert_eq!(
            layout.ranges(),
            naive_wrap(&doc, narrow_width, &font, font_size, &ts).as_slice()
        );
        assert_eq!(layout.cached_shaped_count(), 0);
    }

    #[test]
    fn incremental_edits_match_full_rewrap_and_preserve_untouched_shaped_lines() {
        let (counting, ts, wts) = make_systems();
        let font = Font::default();
        let font_size = px(15.);
        let width = px(240.);
        let color = hsla(0., 0., 0.9, 1.);
        let wrap_key = WrapKey::new(true, false, false, width, font_size, &font);
        let shape_key = ShapeKey::new(&font, font_size, color, false, false, true, 0.);

        let mut text = sample_doc(120).to_string();
        let mut rev = 1u64;
        let mut layout = TextLayout::new();
        layout.sync_wrap(&text, rev, wrap_key.clone(), &ts);
        layout.sync_shape_key(shape_key.clone());

        let apply_edit = |text: &mut String,
                          rev: &mut u64,
                          layout: &mut TextLayout,
                          range: Range<usize>,
                          insert: &str| {
            text.replace_range(range.clone(), insert);
            *rev += 1;
            layout.record_splice(range, insert.len());
            layout.sync_wrap(text, *rev, wrap_key.clone(), &ts);
            let expected = naive_wrap(text, width, &font, font_size, &ts);
            assert_eq!(layout.ranges(), expected.as_slice());
            // Every still-cached shaped line must match the exact current row slice.
            for (&row, cached) in &layout.shaped {
                assert_eq!(
                    cached.line.text.as_ref(),
                    &text[layout.ranges()[row].clone()],
                    "stale shaped line at row {row}"
                );
            }
        };

        // Pre-warm a visible window around row 50..75.
        let doc_shared: SharedString = text.clone().into();
        for row in 50..75 {
            let _ = layout.ensure_row_shaped(row, &doc_shared, None, &wts);
        }
        counting.take_layout_calls();

        // 1. Single-char insert mid-paragraph (row 60) -> only touched paragraph re-shaped!
        let r60 = layout.ranges()[60].clone();
        let mid = r60.start + 3.min(r60.len());
        apply_edit(&mut text, &mut rev, &mut layout, mid..mid, "x");
        let doc_shared: SharedString = text.clone().into();
        counting.take_layout_calls();
        for row in 50..75 {
            let _ = layout.ensure_row_shaped(row, &doc_shared, None, &wts);
        }
        let reshaped = counting.take_layout_calls();
        assert!(
            reshaped <= 4,
            "single-char mid-paragraph edit should re-shape only the edited paragraph's rows, got {reshaped}"
        );

        // 2. Insert long text forcing soft wrap (+rows).
        let pos = layout.ranges()[60].start;
        apply_edit(
            &mut text,
            &mut rev,
            &mut layout,
            pos..pos,
            "extra words forcing multiple additional wrapped rows inside this paragraph ",
        );

        // 3. Insert multiple newlines (splits paragraph into 3).
        let pos = layout.ranges()[60].start + 5;
        apply_edit(&mut text, &mut rev, &mut layout, pos..pos, "\nnew mid\n");

        // 4. Delete newline merging two paragraphs.
        let nl = text[pos..].find('\n').unwrap() + pos;
        apply_edit(&mut text, &mut rev, &mut layout, nl..(nl + 1), "");

        // 5. Delete across multiple paragraphs.
        let del_start = layout.ranges()[55].start;
        let del_end = layout.ranges()[62].end;
        apply_edit(&mut text, &mut rev, &mut layout, del_start..del_end, "");

        // 6. Insert at byte 0.
        apply_edit(&mut text, &mut rev, &mut layout, 0..0, "HEAD ");

        // 7. Insert at end of document including trailing newline, then delete trailing newline.
        let end = text.len();
        apply_edit(&mut text, &mut rev, &mut layout, end..end, "TAIL\n");
        let end = text.len();
        apply_edit(&mut text, &mut rev, &mut layout, (end - 1)..end, "");

        // 8. Two edits before sync falls back cleanly to full rebuild.
        text.replace_range(0..1, "Z");
        rev += 1;
        layout.record_splice(0..1, 1);
        text.replace_range(1..2, "Y");
        rev += 1;
        layout.record_splice(1..2, 1);
        layout.sync_wrap(&text, rev, wrap_key.clone(), &ts);
        assert_eq!(
            layout.ranges(),
            naive_wrap(&text, width, &font, font_size, &ts).as_slice()
        );
    }

    #[test]
    fn single_line_masked_placeholder_marked_and_unicode_regressions() {
        let (_, ts, wts) = make_systems();
        let font = Font::default();
        let font_size = px(15.);
        let color = hsla(0., 0., 0.9, 1.);

        // 1. Single-line with embedded newline and tracking.
        let mut layout = TextLayout::new();
        let content: SharedString = "a\nb".into();
        layout.sync_wrap(
            &content,
            1,
            WrapKey::new(false, false, false, px(200.), font_size, &font),
            &ts,
        );
        layout.sync_shape_key(ShapeKey::new(
            &font, font_size, color, false, false, false, 2.,
        ));
        assert_eq!(layout.line_count(), 1);
        let line = layout
            .ensure_row_shaped(0, &content, None, &wts)
            .unwrap()
            .clone();
        assert_eq!(line.text.as_ref(), "a b");

        // 2. Masked multiline with emoji ZWJ and combining mark.
        let masked_doc: SharedString = "a👨‍👩‍👧‍👦e\u{301}\n日b".into();
        layout.sync_wrap(
            &masked_doc,
            2,
            WrapKey::new(true, false, true, px(80.), font_size, &font),
            &ts,
        );
        layout.sync_shape_key(ShapeKey::new(
            &font, font_size, color, true, false, true, 0.,
        ));
        assert_eq!(layout.line_count(), 2);
        let row0 = layout
            .ensure_row_shaped(0, &masked_doc, None, &wts)
            .unwrap()
            .clone();
        let row1 = layout
            .ensure_row_shaped(1, &masked_doc, None, &wts)
            .unwrap()
            .clone();
        assert_eq!(row0.text.as_ref(), "•••");
        assert_eq!(row1.text.as_ref(), "••");
        let x_end = layout.x_in_row(
            0,
            masked_doc.find('\n').unwrap(),
            &masked_doc,
            &masked_doc,
            true,
            None,
            &wts,
        );
        assert!(x_end > px(0.));
        assert_eq!(
            layout.index_in_row(0, x_end, &masked_doc, &masked_doc, true, None, &wts),
            masked_doc.find('\n').unwrap()
        );

        // 3. Placeholder mode: content_range is 0..0, row_of is 0, placeholder update refreshes.
        let empty = SharedString::default();
        let ph1: SharedString = "Placeholder line one\nline two".into();
        layout.sync_wrap(
            &ph1,
            0,
            WrapKey::new(true, true, false, px(300.), font_size, &font),
            &ts,
        );
        layout.sync_shape_key(ShapeKey::new(
            &font, font_size, color, false, true, true, 0.,
        ));
        assert!(layout.is_current(99, 0, true));
        assert!(!layout.is_current(99, 1, true));
        assert_eq!(layout.line_count(), 2);
        assert_eq!(layout.content_range(0), Some(0..0));
        assert_eq!(layout.row_of(0), 0);
        assert_eq!(
            layout
                .ensure_row_shaped(0, &ph1, None, &wts)
                .unwrap()
                .text
                .as_ref(),
            "Placeholder line one"
        );
        let ph2: SharedString = "Updated".into();
        layout.sync_wrap(
            &ph2,
            1,
            WrapKey::new(true, true, false, px(300.), font_size, &font),
            &ts,
        );
        assert_eq!(layout.line_count(), 1);
        assert_eq!(
            layout
                .ensure_row_shaped(0, &ph2, None, &wts)
                .unwrap()
                .text
                .as_ref(),
            "Updated"
        );
        assert_eq!(
            layout.x_in_row(0, 0, &ph2, &empty, false, None, &wts),
            px(0.)
        );

        // 4. IME marked_range invalidates only the affected row and restores cleanly when cleared.
        let ime_doc: SharedString = "hello\n日本語テスト\nworld".into();
        layout.sync_wrap(
            &ime_doc,
            3,
            WrapKey::new(true, false, false, px(300.), font_size, &font),
            &ts,
        );
        layout.sync_shape_key(ShapeKey::new(
            &font, font_size, color, false, false, true, 0.,
        ));
        let marked = 6..(6 + "日本".len());
        let line_marked = layout
            .ensure_row_shaped(1, &ime_doc, Some(&marked), &wts)
            .unwrap()
            .clone();
        assert_eq!(line_marked.text.as_ref(), "日本語テスト");
        let line_unmarked = layout
            .ensure_row_shaped(1, &ime_doc, None, &wts)
            .unwrap()
            .clone();
        assert_eq!(line_unmarked.text.as_ref(), "日本語テスト");
    }
}
