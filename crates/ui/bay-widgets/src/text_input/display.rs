//! What a text field draws for its text: bullets for a masked field, and the text's lines. Offsets are bytes; the
//! drawn text's offsets map to the text's by grapheme while masked.

use std::ops::Range;

use gpui::SharedString;
use unicode_segmentation::UnicodeSegmentation;

const BULLET: &str = "\u{2022}";

/// The drawn text: one bullet a grapheme while masked; a line break shows as a space on one line.
pub(super) fn text(value: &str, masked: bool) -> String {
    if masked {
        BULLET.repeat(value.graphemes(true).count())
    } else {
        value.replace('\n', " ")
    }
}

/// The drawn text for `range` in `source` as a [`SharedString`], avoiding intermediate copies when possible.
pub(super) fn shared_text(
    source: &SharedString,
    range: &Range<usize>,
    masked: bool,
    multiline: bool,
) -> SharedString {
    let original = &source[range.clone()];
    if masked {
        text(original, true).into()
    } else if !multiline && original.contains('\n') {
        original.replace('\n', " ").into()
    } else {
        debug_assert!(!original.contains('\n'));
        if range.start == 0 && range.end == source.len() {
            source.clone()
        } else {
            SharedString::new(original)
        }
    }
}

/// `offset` in the text as an offset in the drawn text.
pub(super) fn to_display(value: &str, offset: usize, masked: bool) -> usize {
    if masked {
        value[..offset.min(value.len())].graphemes(true).count() * BULLET.len()
    } else {
        offset
    }
}

/// An offset in the drawn text as one in the text.
pub(super) fn from_display(value: &str, offset: usize, masked: bool) -> usize {
    if masked {
        value
            .grapheme_indices(true)
            .nth(offset / BULLET.len())
            .map_or(value.len(), |(offset, _)| offset)
    } else {
        offset
    }
}

/// The text's paragraphs, without their line breaks.
pub(super) fn lines(value: &str) -> Vec<Range<usize>> {
    let mut from = 0;
    let mut lines = Vec::new();
    for (at, _) in value.match_indices('\n') {
        lines.push(from..at);
        from = at + 1;
    }
    lines.push(from..value.len());
    lines
}

/// A paragraph cut where it wraps (`breaks`: where each following row starts).
#[cfg(test)]
pub(super) fn split(paragraph: Range<usize>, breaks: &[usize]) -> Vec<Range<usize>> {
    let mut rows = Vec::with_capacity(breaks.len() + 1);
    let mut from = paragraph.start;
    for &at in breaks {
        if at > from && at < paragraph.end {
            rows.push(from..at);
            from = at;
        }
    }
    rows.push(from..paragraph.end);
    rows
}

/// The row the caret at `offset` sits on: where a wrapped row ends, the next one.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn row_of<'a>(rows: impl IntoIterator<Item = &'a Range<usize>>, offset: usize) -> usize {
    rows.into_iter()
        .enumerate()
        .filter(|(_, row)| row.start <= offset)
        .last()
        .map_or(0, |(at, _)| at)
}

/// Binary-search equivalent of [`row_of`] for rows sorted by non-decreasing `start`.
pub(super) fn row_of_slice(rows: &[Range<usize>], offset: usize) -> usize {
    rows.partition_point(|row| row.start <= offset)
        .saturating_sub(1)
}

/// The grapheme boundary strictly before `offset`, scoped to the surrounding paragraph.
/// UAX #29 always places a break after `\n` (GB4) and before `\n` unless preceded by `\r` (GB3/GB5),
/// so searching within the enclosing `\n`-bounded paragraph matches scanning the whole document.
pub(super) fn previous_grapheme_boundary(value: &str, offset: usize) -> usize {
    let offset = offset.min(value.len());
    if offset == 0 {
        return 0;
    }
    let prefix = &value[..offset];
    if prefix.ends_with('\n') {
        return if prefix.ends_with("\r\n") {
            offset - 2
        } else {
            offset - 1
        };
    }
    let line_start = prefix.rfind('\n').map_or(0, |at| at + 1);
    let slice_end = value[offset..]
        .find('\n')
        .map_or(value.len(), |at| offset + at + 1);
    value[line_start..slice_end]
        .grapheme_indices(true)
        .rev()
        .find_map(|(idx, _)| (line_start + idx < offset).then_some(line_start + idx))
        .unwrap_or(line_start)
}

/// The grapheme boundary strictly after `offset`, scoped to the surrounding paragraph.
pub(super) fn next_grapheme_boundary(value: &str, offset: usize) -> usize {
    if offset >= value.len() {
        return value.len();
    }
    let line_start = value[..offset].rfind('\n').map_or(0, |at| at + 1);
    let slice_end = value[offset..]
        .find('\n')
        .map_or(value.len(), |at| offset + at + 1);
    value[line_start..slice_end]
        .grapheme_indices(true)
        .find_map(|(idx, _)| (line_start + idx > offset).then_some(line_start + idx))
        .unwrap_or(slice_end)
}

/// Whether a row ends where it wraps (its end belongs to the next row) rather than at a line break or the end.
pub(super) fn wraps_after(value: &str, row: &Range<usize>) -> bool {
    row.end < value.len() && value.as_bytes()[row.end] != b'\n'
}

/// The caret moved a paragraph up or down, keeping its column (before the text has been laid out).
pub(super) fn vertical(value: &str, cursor: usize, down: bool) -> usize {
    let lines = lines(value);
    let row = row_of_slice(&lines, cursor);
    if !down && row == 0 {
        return 0;
    }
    if down && row + 1 == lines.len() {
        return value.len();
    }
    let column = value[lines[row].start..cursor].graphemes(true).count();
    let target = &lines[if down { row + 1 } else { row - 1 }];
    target.start
        + value[target.clone()]
            .grapheme_indices(true)
            .nth(column)
            .map_or(target.len(), |(at, _)| at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masking_keeps_grapheme_offsets() {
        let value = "a👨‍👩‍👧‍👦e\u{301}";
        assert_eq!(text(value, true), "•••");
        for offset in value
            .grapheme_indices(true)
            .map(|(at, _)| at)
            .chain([value.len()])
        {
            assert_eq!(
                from_display(value, to_display(value, offset, true), true),
                offset
            );
        }
        assert_eq!(text("a\nb", false), "a b");
    }

    #[test]
    fn paragraphs_rows_and_vertical_moves_keep_offsets() {
        let value = "ab\n\n日x\n";
        assert_eq!(lines(value), vec![0..2, 3..3, 4..8, 9..9]);
        assert_eq!(vertical(value, 2, true), 3);
        assert_eq!(vertical(value, 3, true), 4);
        assert_eq!(vertical(value, 7, false), 3);
        assert_eq!(vertical(value, 1, false), 0);
        assert_eq!(vertical(value, 9, true), value.len());
        assert_eq!(row_of(&lines(value), 3), 1);
        assert_eq!(row_of(&lines(value), 2), 0);
    }

    #[test]
    fn wrapped_rows_hand_their_end_to_the_next_row() {
        let value = "one two three\nfour";
        let rows = split(0..13, &[4, 8, 13]);
        assert_eq!(rows, vec![0..4, 4..8, 8..13]);
        assert_eq!(row_of(&rows, 4), 1);
        assert_eq!(row_of_slice(&rows, 4), 1);
        assert!(wraps_after(value, &rows[0]));
        assert!(!wraps_after(value, &rows[2]));
        assert!(!wraps_after(value, &(14..18)));
    }

    #[test]
    fn row_of_slice_matches_linear_row_of_on_all_offsets() {
        assert_eq!(row_of_slice(&[], 0), 0);
        let value = "one two three\n\n日a\nb\n";
        let mut rows = split(0..13, &[4, 8, 13]);
        rows.extend([14..14, 15..19, 20..21, 22..22]);
        for offset in 0..=value.len() + 2 {
            assert_eq!(
                row_of_slice(&rows, offset),
                row_of(&rows, offset),
                "mismatch at offset {offset}"
            );
        }
    }

    #[test]
    fn scoped_grapheme_boundaries_match_whole_document_scan() {
        let samples = [
            "",
            "\n",
            "\r\n",
            "\n\n",
            "abc",
            "a\nb\nc",
            "a\r\nb\r\n",
            "a👨‍👩‍👧‍👦e\u{301}\n🇺🇸日本語\r\nend",
            "line1\r\n\n👨‍👩‍👧‍👦\r\nlast",
        ];
        for sample in samples {
            let mut offsets: Vec<usize> = sample.char_indices().map(|(i, _)| i).collect();
            offsets.push(sample.len());
            for offset in offsets {
                let expected_prev = sample
                    .grapheme_indices(true)
                    .rev()
                    .find_map(|(idx, _)| (idx < offset).then_some(idx))
                    .unwrap_or(0);
                let expected_next = sample
                    .grapheme_indices(true)
                    .find_map(|(idx, _)| (idx > offset).then_some(idx))
                    .unwrap_or(sample.len());
                assert_eq!(
                    previous_grapheme_boundary(sample, offset),
                    expected_prev,
                    "prev mismatch in {sample:?} at {offset}"
                );
                assert_eq!(
                    next_grapheme_boundary(sample, offset),
                    expected_next,
                    "next mismatch in {sample:?} at {offset}"
                );
            }
        }
    }
}
