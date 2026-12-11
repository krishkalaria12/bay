use crate::{FontId, Pixels, SharedString, TextRun, TextSystem, px};
use gpui_util::collections::FxHashMap;
use std::{borrow::Cow, iter, ops::Range, sync::Arc};
use unicode_segmentation::UnicodeSegmentation;

/// Determines whether to truncate text from the start or end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TruncateFrom {
    /// Truncate text from the start.
    Start,
    /// Truncate text from the end.
    End,
    /// Truncate text from the middle, preserving the start and end.
    Middle,
}

/// Controls how soft-wrapped continuation lines are indented.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IndentAdjustment {
    /// No indent - continuation lines start at column 0.
    NoIndent,
    /// Match the original line's leading whitespace.
    #[default]
    SameIndent,
    /// Add N extra columns of indent (in space-character widths).
    ExtraColumns(u32),
}

/// The GPUI line wrapper, used to wrap lines of text to a given width.
pub struct LineWrapper {
    text_system: Arc<TextSystem>,
    pub(crate) font_id: FontId,
    pub(crate) font_size: Pixels,
    char_widths: CharWidthCache,
    text_buffer: String,
}

/// Cached character widths for one font and size.
pub(crate) struct CharWidthCache {
    ascii: [Option<Pixels>; 128],
    other: FxHashMap<char, Pixels>,
}

impl Default for CharWidthCache {
    fn default() -> Self {
        Self {
            ascii: [None; 128],
            other: FxHashMap::default(),
        }
    }
}

impl LineWrapper {
    /// The maximum indent that can be applied to a line.
    pub const MAX_INDENT: u32 = 256;

    pub(crate) fn new(
        font_id: FontId,
        font_size: Pixels,
        text_system: Arc<TextSystem>,
        char_widths: CharWidthCache,
    ) -> Self {
        Self {
            text_system,
            font_id,
            font_size,
            char_widths,
            text_buffer: String::new(),
        }
    }

    pub(crate) fn into_char_widths(self) -> CharWidthCache {
        self.char_widths
    }

    /// Wrap a line of text to the given width with this wrapper's font and font size.
    pub fn wrap_line<'a>(
        &'a mut self,
        fragments: &'a [LineFragment],
        wrap_width: Pixels,
        indent_adjustment: IndentAdjustment,
    ) -> impl Iterator<Item = Boundary> + 'a {
        let mut width = px(0.);
        let mut first_non_whitespace_ix = None;
        let mut base_indent = None;
        let mut last_candidate_ix = 0;
        let mut last_candidate_width = px(0.);
        let mut last_wrap_ix = 0;
        let mut index = 0;
        let Self {
            text_buffer: text,
            char_widths,
            text_system,
            font_id,
            font_size,
        } = self;
        text.clear();
        for fragment in fragments {
            match fragment {
                LineFragment::Text {
                    text: fragment_text,
                } => text.push_str(fragment_text),
                // This placeholder keeps inline elements attached to adjacent words
                LineFragment::Element { len_utf8, .. } => {
                    text.extend(iter::repeat_n('a', *len_utf8));
                }
            }
        }
        let mut break_indices = Self::break_indices(text).peekable();
        let mut grapheme_indices = text
            .grapheme_indices(true)
            .map(|(index, _)| index)
            .peekable();
        let mut width_for_char = move |character| {
            width_for_char(char_widths, character, text_system, *font_id, *font_size)
        };
        let mut grapheme_index = 0;
        let mut width_before_grapheme = px(0.);
        let mut candidates = fragments
            .iter()
            .flat_map(move |fragment| fragment.wrap_boundary_candidates());
        iter::from_fn(move || {
            for candidate in candidates.by_ref() {
                let ix = index;
                index += candidate.len_utf8();
                while grapheme_indices
                    .next_if(|position| *position < ix)
                    .is_some()
                {}
                let is_grapheme_boundary = grapheme_indices.next_if_eq(&ix).is_some();
                if is_grapheme_boundary {
                    grapheme_index = ix;
                    width_before_grapheme = width;
                }
                if break_indices.next_if_eq(&ix).is_some()
                    && is_grapheme_boundary
                    && first_non_whitespace_ix.is_some()
                {
                    last_candidate_ix = ix;
                    last_candidate_width = width;
                }
                let item_width = match candidate {
                    WrapBoundaryCandidate::Char { character: c } => {
                        if c == '\n' {
                            continue;
                        }

                        if c != ' ' && first_non_whitespace_ix.is_none() {
                            first_non_whitespace_ix = Some(ix);
                        }

                        width_for_char(c)
                    }
                    WrapBoundaryCandidate::Element {
                        width: element_width,
                        ..
                    } => {
                        if first_non_whitespace_ix.is_none() {
                            first_non_whitespace_ix = Some(ix);
                        }

                        element_width
                    }
                };

                width += item_width;
                if width > wrap_width && grapheme_index > last_wrap_ix {
                    let wrap_at_candidate = last_candidate_ix > last_wrap_ix
                        && width - last_candidate_width <= wrap_width;

                    let carried_width = if wrap_at_candidate {
                        width - last_candidate_width
                    } else {
                        width - width_before_grapheme
                    };

                    // Compute base indentation from the first non-whitespace character on the line
                    // and retain it for all subsequent wrap rows. If the line begins with leading
                    // whitespace that wraps before any non-whitespace character (or is all whitespace),
                    // base_indent remains None so continuation rows within the leading whitespace
                    // do not receive ExtraColumns indentation and degrade into cascading short rows.
                    if base_indent.is_none() {
                        if let Some(first_non_whitespace_ix) = first_non_whitespace_ix {
                            base_indent =
                                Some(Self::MAX_INDENT.min(
                                    first_non_whitespace_ix.saturating_sub(last_wrap_ix) as u32,
                                ));
                        }
                    }

                    let next_indent = match indent_adjustment {
                        IndentAdjustment::NoIndent => 0,
                        IndentAdjustment::SameIndent => base_indent.unwrap_or(0),
                        IndentAdjustment::ExtraColumns(extra) => {
                            if let Some(base_indent) = base_indent {
                                let candidate = base_indent.saturating_add(extra);
                                let candidate_indent_width = width_for_char(' ') * candidate as f32;
                                // Reserve headroom for any carried suffix from an earlier word boundary
                                // (and at least 2 columns for a full-width character) so the continuation
                                // line does not immediately exceed wrap width.
                                let min_headroom = carried_width.max(width_for_char(' ') * 2.0);
                                if candidate_indent_width + min_headroom > wrap_width {
                                    0
                                } else {
                                    Self::MAX_INDENT.min(candidate)
                                }
                            } else {
                                0
                            }
                        }
                    };

                    if wrap_at_candidate {
                        last_wrap_ix = last_candidate_ix;
                        width -= last_candidate_width;
                        width_before_grapheme -= last_candidate_width;
                    } else {
                        // An oversized grapheme stays intact, even if it exceeds the line width.
                        last_wrap_ix = grapheme_index;
                        width -= width_before_grapheme;
                        width_before_grapheme = px(0.);
                    }
                    last_candidate_ix = 0;

                    let indent_width = width_for_char(' ') * next_indent as f32;
                    width += indent_width;
                    width_before_grapheme += indent_width;

                    return Some(Boundary::new(last_wrap_ix, next_indent));
                }
            }

            None
        })
    }

    /// Returns the byte range to replace with the truncation affix, or `None`
    /// if the line fits. Both endpoints are grapheme boundaries.
    pub fn truncation_range(
        &mut self,
        line: &str,
        truncate_width: Pixels,
        truncation_affix: &str,
        truncate_from: TruncateFrom,
    ) -> Option<Range<usize>> {
        let mut width = px(0.);
        let suffix_width = truncation_affix
            .chars()
            .map(|c| self.width_for_char(c))
            .fold(px(0.0), |a, x| a + x);
        let mut truncate_ix = 0;

        match truncate_from {
            TruncateFrom::Start => {
                truncate_ix = line.len();
                for (ix, grapheme) in line.grapheme_indices(true).rev() {
                    if width + suffix_width < truncate_width {
                        truncate_ix = ix + grapheme.len();
                    }

                    width += self.width_for_grapheme(grapheme);

                    if width.floor() > truncate_width {
                        return Some(0..truncate_ix);
                    }
                }
            }
            TruncateFrom::End => {
                for (ix, grapheme) in line.grapheme_indices(true) {
                    if width + suffix_width < truncate_width {
                        truncate_ix = ix;
                    }

                    width += self.width_for_grapheme(grapheme);

                    if width.floor() > truncate_width {
                        return Some(trim_truncation_end(&line[..truncate_ix]).len()..line.len());
                    }
                }
            }
            TruncateFrom::Middle => {
                let total_width: Pixels = line
                    .chars()
                    .map(|character| self.width_for_char(character))
                    .sum();
                if total_width <= truncate_width {
                    return None;
                }

                let content_budget = truncate_width - suffix_width;
                if content_budget <= px(0.) {
                    return Some(0..line.len());
                }

                let front_budget = content_budget * (2.0 / 3.0);
                let back_budget = content_budget - front_budget;

                let mut front_width = px(0.);
                let mut front_end_ix = 0usize;
                for (ix, grapheme) in line.grapheme_indices(true) {
                    let grapheme_width = self.width_for_grapheme(grapheme);
                    if front_width + grapheme_width > front_budget {
                        break;
                    }
                    front_width += grapheme_width;
                    front_end_ix = ix + grapheme.len();
                }

                let mut back_width = px(0.);
                let mut back_start_ix = line.len();
                for (ix, grapheme) in line.grapheme_indices(true).rev() {
                    let grapheme_width = self.width_for_grapheme(grapheme);
                    if back_width + grapheme_width > back_budget {
                        break;
                    }
                    back_width += grapheme_width;
                    back_start_ix = ix;
                }

                if front_end_ix >= back_start_ix {
                    return Some(0..line.len());
                }

                return Some(front_end_ix..back_start_ix);
            }
        }

        None
    }

    /// Truncate a line of text to the given width with this wrapper's font and font size.
    pub fn truncate_line<'a>(
        &mut self,
        line: SharedString,
        truncate_width: Pixels,
        truncation_affix: &str,
        runs: &'a [TextRun],
        truncate_from: TruncateFrom,
    ) -> (SharedString, Cow<'a, [TextRun]>) {
        if let Some(removed) =
            self.truncation_range(&line, truncate_width, truncation_affix, truncate_from)
        {
            let result = SharedString::from(format!(
                "{}{truncation_affix}{}",
                &line[..removed.start],
                &line[removed.end..],
            ));
            let runs = truncate_runs(runs, removed, truncation_affix, truncate_from);
            (result, Cow::Owned(runs))
        } else {
            (line, Cow::Borrowed(runs))
        }
    }

    /// Truncate text to fit within a given number of wrapped lines.
    ///
    /// Unlike `truncate_line` which treats the text as a flat width budget
    /// (`width * max_lines`), this method accounts for word-boundary wrapping:
    /// it walks through graphemes, tracking wrap boundaries and the
    /// truncation point simultaneously. When text overflows on the last
    /// allowed line, it truncates there and appends the affix.
    ///
    /// For `max_lines == 1`, this delegates to `truncate_line`.
    pub fn truncate_wrapped_line<'a>(
        &mut self,
        text: SharedString,
        wrap_width: Pixels,
        max_lines: usize,
        truncation_affix: &str,
        runs: &'a [TextRun],
        truncate_from: TruncateFrom,
    ) -> (SharedString, Cow<'a, [TextRun]>) {
        if max_lines <= 1 || truncate_from == TruncateFrom::Start {
            return self.truncate_line(
                text,
                wrap_width * max_lines,
                truncation_affix,
                runs,
                truncate_from,
            );
        }
        if truncate_from == TruncateFrom::Middle {
            return self.truncate_line(text, wrap_width, truncation_affix, runs, truncate_from);
        }

        let affix_width: Pixels = truncation_affix
            .chars()
            .map(|c| self.width_for_char(c))
            .sum();

        let mut width = px(0.);
        let mut line = 0usize;
        let mut first_non_whitespace_ix = None;
        let mut last_candidate_ix = 0usize;
        let mut last_candidate_width = px(0.);
        let mut last_wrap_ix = 0usize;
        let mut indent: Option<u32> = None;
        let mut truncate_ix = 0usize;

        let mut break_indices = Self::break_indices(&text).peekable();
        for (ix, grapheme) in text.grapheme_indices(true) {
            // Consume boundaries on newlines too, so skipping an empty line does not
            // leave the iterator stuck before subsequent text.
            while break_indices.next_if(|index| *index < ix).is_some() {}
            let is_break = break_indices.next_if_eq(&ix).is_some();
            if grapheme == "\n" || grapheme == "\r\n" {
                if line >= max_lines - 1 && !text[ix + grapheme.len()..].trim().is_empty() {
                    // Newline on the last allowed line with real content
                    // below. Truncate here.
                    let truncated = trim_truncation_end(&text[..truncate_ix]);
                    let result = SharedString::from(format!("{truncated}{truncation_affix}"));
                    let runs = truncate_runs(
                        runs,
                        truncated.len()..text.len(),
                        truncation_affix,
                        TruncateFrom::End,
                    );
                    return (result, Cow::Owned(runs));
                }

                // Newline before the last line: it consumes a line.
                line += 1;
                width = px(0.);
                first_non_whitespace_ix = None;
                last_candidate_ix = 0;
                last_candidate_width = px(0.);
                last_wrap_ix = ix + grapheme.len();
                indent = None;
                truncate_ix = ix + grapheme.len();
                continue;
            }

            let grapheme_width = self.width_for_grapheme(grapheme);

            if is_break && first_non_whitespace_ix.is_some() {
                last_candidate_ix = ix;
                last_candidate_width = width;
            }

            if !grapheme.starts_with(' ') && first_non_whitespace_ix.is_none() {
                first_non_whitespace_ix = Some(ix);
            }

            width += grapheme_width;

            if line < max_lines - 1 {
                // Before the last line: replicate wrap_line's boundary logic.
                if width > wrap_width && ix > last_wrap_ix {
                    if let (None, Some(first_nw)) = (indent, first_non_whitespace_ix) {
                        indent = Some(
                            Self::MAX_INDENT.min(first_nw.saturating_sub(last_wrap_ix) as u32),
                        );
                    }

                    if last_candidate_ix > last_wrap_ix
                        && width - last_candidate_width <= wrap_width
                    {
                        last_wrap_ix = last_candidate_ix;
                        width -= last_candidate_width;
                    } else {
                        last_wrap_ix = ix;
                        width = grapheme_width;
                    }
                    last_candidate_ix = 0;

                    if let Some(ind) = indent {
                        width += self.width_for_char(' ') * ind as f32;
                    }

                    line += 1;
                    truncate_ix = last_wrap_ix;
                    if line == max_lines - 1 {
                        // A preferred break can carry several already-measured graphemes
                        // onto the last line. Recover its fitting prefix before truncating.
                        let mut prefix_width =
                            self.width_for_char(' ') * indent.unwrap_or(0) as f32;
                        for (offset, carried_grapheme) in
                            text[last_wrap_ix..ix + grapheme.len()].grapheme_indices(true)
                        {
                            prefix_width += self.width_for_grapheme(carried_grapheme);
                            if prefix_width + affix_width > wrap_width {
                                break;
                            }
                            truncate_ix = last_wrap_ix + offset + carried_grapheme.len();
                        }
                    }
                }
            } else {
                // On the last line: track the furthest point where the affix
                // still fits, and stop as soon as the line overflows.
                if width + affix_width <= wrap_width {
                    truncate_ix = ix + grapheme.len();
                }
            }

            if line >= max_lines - 1 && width > wrap_width {
                let truncated = trim_truncation_end(&text[..truncate_ix]);
                let result = SharedString::from(format!("{truncated}{truncation_affix}"));
                let runs = truncate_runs(
                    runs,
                    truncated.len()..text.len(),
                    truncation_affix,
                    TruncateFrom::End,
                );
                return (result, Cow::Owned(runs));
            }
        }

        // Text fits within max_lines without truncation.
        drop(break_indices);
        (text, Cow::Borrowed(runs))
    }

    /// The byte offsets in `text` at which a line break is allowed.
    pub(crate) fn break_indices(text: &str) -> impl Iterator<Item = usize> {
        icu_segmenter::LineSegmenter::new_for_non_complex_scripts(Default::default())
            .segment_str(text)
    }

    #[inline(always)]
    fn width_for_char(&mut self, c: char) -> Pixels {
        width_for_char(
            &mut self.char_widths,
            c,
            &self.text_system,
            self.font_id,
            self.font_size,
        )
    }

    fn width_for_grapheme(&mut self, grapheme: &str) -> Pixels {
        grapheme
            .chars()
            .map(|character| self.width_for_char(character))
            .sum()
    }
}

fn trim_truncation_end(text: &str) -> &str {
    let end = text
        .grapheme_indices(true)
        .rev()
        .find(|(_, grapheme)| {
            !grapheme
                .chars()
                .all(|character| character.is_whitespace() || character.is_ascii_punctuation())
        })
        .map_or(0, |(index, grapheme)| index + grapheme.len());
    &text[..end]
}

#[inline(always)]
fn width_for_char(
    char_widths: &mut CharWidthCache,
    c: char,
    text_system: &TextSystem,
    font_id: FontId,
    font_size: Pixels,
) -> Pixels {
    if (c as u32) < 128 {
        if let Some(cached_width) = char_widths.ascii[c as usize] {
            cached_width
        } else {
            let width = text_system.layout_width(font_id, font_size, c);
            char_widths.ascii[c as usize] = Some(width);
            width
        }
    } else if let Some(cached_width) = char_widths.other.get(&c) {
        *cached_width
    } else {
        let width = text_system.layout_width(font_id, font_size, c);
        char_widths.other.insert(c, width);
        width
    }
}

fn truncate_runs(
    runs: &[TextRun],
    removed: Range<usize>,
    affix: &str,
    truncate_from: TruncateFrom,
) -> Vec<TextRun> {
    // Preserve the style on the removed side of the cut, including when the
    // cut falls exactly between differently styled runs.
    let affix_index = match truncate_from {
        TruncateFrom::Start => removed.end.saturating_sub(1),
        TruncateFrom::End | TruncateFrom::Middle => removed.start,
    };
    let mut result_runs = Vec::new();
    let mut run_start = 0;
    for run in runs {
        let run_end = run_start + run.len;
        let mut prefix_len = removed.start.saturating_sub(run_start).min(run.len);
        let mut suffix_len = run_end.saturating_sub(removed.end).min(run.len);
        if (run_start..run_end).contains(&affix_index) {
            if truncate_from == TruncateFrom::Start {
                suffix_len += affix.len();
            } else {
                prefix_len += affix.len();
            }
        }
        for len in [prefix_len, suffix_len] {
            if len > 0 {
                result_runs.push(TextRun { len, ..run.clone() });
            }
        }
        run_start = run_end;
    }

    result_runs
}

/// A fragment of a line that can be wrapped.
pub enum LineFragment<'a> {
    /// A text fragment consisting of characters.
    Text {
        /// The text content of the fragment.
        text: &'a str,
    },
    /// A non-text element with a fixed width.
    Element {
        /// The width of the element in pixels.
        width: Pixels,
        /// The UTF-8 encoded length of the element.
        len_utf8: usize,
    },
}

impl<'a> LineFragment<'a> {
    /// Creates a new text fragment from the given text.
    pub fn text(text: &'a str) -> Self {
        LineFragment::Text { text }
    }

    /// Creates a new non-text element with the given width and UTF-8 encoded length.
    pub fn element(width: Pixels, len_utf8: usize) -> Self {
        LineFragment::Element { width, len_utf8 }
    }

    fn wrap_boundary_candidates(&self) -> impl Iterator<Item = WrapBoundaryCandidate> {
        let text = match self {
            LineFragment::Text { text } => text,
            LineFragment::Element { .. } => "\0",
        };
        text.chars().map(move |character| {
            if let LineFragment::Element { width, len_utf8 } = self {
                WrapBoundaryCandidate::Element {
                    width: *width,
                    len_utf8: *len_utf8,
                }
            } else {
                WrapBoundaryCandidate::Char { character }
            }
        })
    }
}

enum WrapBoundaryCandidate {
    Char { character: char },
    Element { width: Pixels, len_utf8: usize },
}

impl WrapBoundaryCandidate {
    pub fn len_utf8(&self) -> usize {
        match self {
            WrapBoundaryCandidate::Char { character } => character.len_utf8(),
            WrapBoundaryCandidate::Element { len_utf8: len, .. } => *len,
        }
    }
}

/// A boundary between two lines of text.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Boundary {
    /// The index of the last character in a line
    pub ix: usize,
    /// The indent of the next line.
    pub next_indent: u32,
}

impl Boundary {
    fn new(ix: usize, next_indent: u32) -> Self {
        Self { ix, next_indent }
    }
}
