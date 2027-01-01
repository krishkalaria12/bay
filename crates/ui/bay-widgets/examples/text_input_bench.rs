//! Repeatable benchmark comparing baseline vs optimized multi-line `TextInput` layout & shaping.
//!
//! Run with:
//! `cargo run --profile app -p bay-widgets --example text_input_bench`

use std::hint::black_box;
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bay_widgets::text_input::{LAYOUT_OVERSCAN, ShapeKey, TextLayout, WrapKey};
use gpui::{
    Bounds, Font, IndentAdjustment, LineFragment, NoopTextSystem, Pixels, ShapedLine, SharedString,
    TextRun, TextSystem, WindowTextSystem, hsla, point, px, size,
};

fn build_doc(paragraphs: usize) -> SharedString {
    let mut out = String::with_capacity(paragraphs * 72);
    for i in 0..paragraphs {
        match i % 6 {
            0 => out.push_str(&format!(
                "## Section {i}: Multi-line editor performance & custom filter rules\n"
            )),
            1 => out.push_str(&format!(
                "||ads-tracker-{i:04}.analytics.example.com^$third-party,script,domain=~trusted-{i}.example.org\n"
            )),
            2 => out.push_str(&format!(
                "This is paragraph {i} with enough prose words to trigger soft line wrapping across a 640px editor viewport in Markdown or Easel notes.\n"
            )),
            3 => out.push_str(&format!(
                "- Bullet item {i}: verify wrapping, cursor navigation, selection highlighting, and IME composition.\n"
            )),
            4 => out.push_str(&format!(
                "example-{i:04}.com##.sponsored-banner-card, .newsletter-modal-overlay[data-id=\"{i}\"]\n"
            )),
            _ => out.push('\n'),
        }
    }
    out.into()
}

fn display_lines(value: &str) -> Vec<Range<usize>> {
    let mut from = 0;
    let mut lines = Vec::new();
    for (at, _) in value.match_indices('\n') {
        lines.push(from..at);
        from = at + 1;
    }
    lines.push(from..value.len());
    lines
}

fn display_split(paragraph: Range<usize>, breaks: &[usize]) -> Vec<Range<usize>> {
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

fn display_row_of<'a>(rows: impl IntoIterator<Item = &'a Range<usize>>, offset: usize) -> usize {
    rows.into_iter()
        .enumerate()
        .filter(|(_, row)| row.start <= offset)
        .last()
        .map_or(0, |(at, _)| at)
}

struct BaselineLine {
    range: Range<usize>,
    line: ShapedLine,
}

/// Exact mirror of pre-optimization `TextInput::render` (`to_string`) + `TextElement::prepaint` + `paint` filter.
#[allow(clippy::too_many_arguments)]
fn baseline_frame(
    content: &SharedString,
    selected: &Range<usize>,
    scroll_y: Pixels,
    bounds: Bounds<Pixels>,
    font: &Font,
    font_size: Pixels,
    line_height: Pixels,
    text_system: &Arc<TextSystem>,
    window_ts: &WindowTextSystem,
) -> (usize, usize, Pixels) {
    let _aria = black_box(content.to_string());
    let source = content.clone();
    let color = hsla(0., 0., 0.9, 1.);
    let mut wrapper = text_system.line_wrapper(font.clone(), font_size);
    let width = bounds.size.width.max(px(1.));
    let ranges: Vec<Range<usize>> = display_lines(&source)
        .into_iter()
        .flat_map(|paragraph| {
            let fragments = [LineFragment::text(&source[paragraph.clone()])];
            let breaks: Vec<usize> = wrapper
                .wrap_line(&fragments, width, IndentAdjustment::NoIndent)
                .map(|boundary| paragraph.start + boundary.ix)
                .collect();
            display_split(paragraph, &breaks)
        })
        .collect();

    let mut lines = Vec::with_capacity(ranges.len());
    for range in ranges {
        let original = &source[range.clone()];
        let text: SharedString = original.replace('\n', " ").into();
        let runs = vec![TextRun {
            len: text.len(),
            font: font.clone(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        }];
        let line = window_ts.shape_line(text, font_size, &runs, None);
        lines.push(BaselineLine { range, line });
    }

    let cursor = selected.end;
    let cursor_row = display_row_of(lines.iter().map(|l| &l.range), cursor);
    let cursor_x = lines.get(cursor_row).map_or(px(0.), |l| {
        l.line
            .x_for_index(cursor.clamp(l.range.start, l.range.end) - l.range.start)
    });
    let most = (line_height * lines.len() as f32 - bounds.size.height).max(px(0.));
    let scroll_y = scroll_y.min(most).max(px(0.));
    let origin_y = bounds.top() - scroll_y;

    let mut sel_quads = 0usize;
    if !selected.is_empty() {
        for line in &lines {
            let r = &line.range;
            let from = selected.start.max(r.start);
            let to = selected.end.min(r.end);
            let covers_break = selected.start <= r.end && selected.end > r.end;
            if from >= to && !covers_break {
                continue;
            }
            let _left = line.line.x_for_index(from.min(r.end) - r.start);
            let _right = line.line.x_for_index(to.max(r.start) - r.start);
            sel_quads += 1;
        }
    }

    let mut visible = 0usize;
    for (row, _) in lines.iter().enumerate() {
        let top = origin_y + line_height * row as f32;
        if top + line_height < bounds.top() || top > bounds.bottom() {
            continue;
        }
        visible += 1;
    }

    black_box((cursor_x, sel_quads));
    (lines.len(), visible, scroll_y)
}

/// Production optimized `TextInput::render` (`SharedString::clone`) + `TextElement::prepaint` using [`TextLayout`].
#[allow(clippy::too_many_arguments)]
fn optimized_frame(
    layout: &mut TextLayout,
    content: &SharedString,
    content_rev: u64,
    selected: &Range<usize>,
    scroll_y: Pixels,
    bounds: Bounds<Pixels>,
    font: &Font,
    font_size: Pixels,
    line_height: Pixels,
    text_system: &Arc<TextSystem>,
    window_ts: &WindowTextSystem,
) -> (usize, usize, Pixels) {
    let _aria = black_box(content.clone());
    let color = hsla(0., 0., 0.9, 1.);
    let wrap_key = WrapKey::new(
        true,
        false,
        false,
        bounds.size.width.max(px(1.)),
        font_size,
        font,
    );
    layout.sync_wrap(content, content_rev, wrap_key, text_system);

    let shape_key = ShapeKey::new(font, font_size, color, false, false, true, 0.);
    layout.sync_shape_key(shape_key);

    let cursor = selected.end;
    let cursor_row = layout.row_of(cursor);
    let most = (line_height * layout.line_count() as f32 - bounds.size.height).max(px(0.));
    let scroll_y = scroll_y.min(most).max(px(0.));
    let origin_y = bounds.top() - scroll_y;
    let cursor_x = layout.x_in_row(cursor_row, cursor, content, content, false, None, window_ts);

    let paint_rows = layout.visible_row_range(scroll_y, bounds.size.height, line_height);
    let shape_start = paint_rows.start.saturating_sub(LAYOUT_OVERSCAN);
    let shape_end = (paint_rows.end + LAYOUT_OVERSCAN).min(layout.line_count());
    for row in shape_start..shape_end {
        let _ = layout.ensure_row_shaped(row, content, None, window_ts);
    }
    if cursor_row < layout.line_count() && (cursor_row < shape_start || cursor_row >= shape_end) {
        let _ = layout.ensure_row_shaped(cursor_row, content, None, window_ts);
    }
    layout.prune_shaped(shape_start..shape_end, cursor_row);

    let mut visible = 0usize;
    let mut sel_quads = 0usize;
    for row in paint_rows {
        let top = origin_y + line_height * row as f32;
        if top + line_height < bounds.top() || top > bounds.bottom() {
            continue;
        }
        visible += 1;
        if !selected.is_empty()
            && let Some(r) = layout.content_range(row)
        {
            let from = selected.start.max(r.start);
            let to = selected.end.min(r.end);
            let covers_break = selected.start <= r.end && selected.end > r.end;
            if from < to || covers_break {
                let _left = layout.x_in_row(
                    row,
                    from.min(r.end),
                    content,
                    content,
                    false,
                    None,
                    window_ts,
                );
                let _right = layout.x_in_row(
                    row,
                    to.max(r.start),
                    content,
                    content,
                    false,
                    None,
                    window_ts,
                );
                sel_quads += 1;
            }
        }
    }

    black_box((cursor_x, sel_quads));
    (layout.line_count(), visible, scroll_y)
}

fn format_ms(d: Duration) -> String {
    format!("{:.3} ms", d.as_secs_f64() * 1000.0)
}

fn report(name: &str, base: Duration, opt: Duration) {
    let speedup = base.as_secs_f64() / opt.as_secs_f64().max(1e-9);
    println!(
        "  {name:<34} baseline={:>10}  optimized={:>10}  speedup={:>7.1}x",
        format_ms(base),
        format_ms(opt),
        speedup
    );
}

fn run_suite(label: &str, paragraphs: usize) {
    let doc = build_doc(paragraphs);
    println!(
        "\n=== {label}: {paragraphs} paragraphs ({:.1} KB) ===",
        doc.len() as f64 / 1024.0
    );

    let text_system = Arc::new(TextSystem::new(Arc::new(NoopTextSystem::new())));
    let font = Font::default();
    let font_size = px(15.);
    let line_height = px(22.);
    let bounds = Bounds::new(point(px(0.), px(0.)), size(px(640.), px(440.)));

    // Scenario A: Initial layout / width resize (cold WindowTextSystem, avg of 5)
    let mut base_init = Duration::ZERO;
    let mut opt_init = Duration::ZERO;
    let mut total_rows = 0;
    let mut visible_rows = 0;
    for i in 0..5 {
        let resize_bounds = Bounds::new(
            point(px(0.), px(0.)),
            size(px(640. + (i as f32) * 10.), px(440.)),
        );
        let wts = WindowTextSystem::new(text_system.clone());
        let t0 = Instant::now();
        let (b_rows, b_vis, _) = baseline_frame(
            &doc,
            &(0..0),
            px(0.),
            resize_bounds,
            &font,
            font_size,
            line_height,
            &text_system,
            &wts,
        );
        base_init += t0.elapsed();

        let wts = WindowTextSystem::new(text_system.clone());
        let mut layout = TextLayout::new();
        let t0 = Instant::now();
        let (o_rows, o_vis, _) = optimized_frame(
            &mut layout,
            &doc,
            1,
            &(0..0),
            px(0.),
            resize_bounds,
            &font,
            font_size,
            line_height,
            &text_system,
            &wts,
        );
        opt_init += t0.elapsed();
        assert_eq!(b_rows, o_rows);
        assert_eq!(b_vis, o_vis);
        total_rows = o_rows;
        visible_rows = o_vis;
    }
    println!("  Wrapped rows: {total_rows}, visible in 440px viewport: {visible_rows}");
    report(
        "Initial layout / resize (avg 5)",
        base_init / 5,
        opt_init / 5,
    );

    // Scenario B: 60 scroll-wheel frames
    let wts = WindowTextSystem::new(text_system.clone());
    let _ = baseline_frame(
        &doc,
        &(0..0),
        px(0.),
        bounds,
        &font,
        font_size,
        line_height,
        &text_system,
        &wts,
    );
    let t0 = Instant::now();
    for frame in 0..60 {
        let sy = px((frame as f32) * 44.);
        black_box(baseline_frame(
            &doc,
            &(0..0),
            sy,
            bounds,
            &font,
            font_size,
            line_height,
            &text_system,
            &wts,
        ));
    }
    let base_scroll = t0.elapsed();

    let wts = WindowTextSystem::new(text_system.clone());
    let mut layout = TextLayout::new();
    let _ = optimized_frame(
        &mut layout,
        &doc,
        1,
        &(0..0),
        px(0.),
        bounds,
        &font,
        font_size,
        line_height,
        &text_system,
        &wts,
    );
    let t0 = Instant::now();
    for frame in 0..60 {
        let sy = px((frame as f32) * 44.);
        black_box(optimized_frame(
            &mut layout,
            &doc,
            1,
            &(0..0),
            sy,
            bounds,
            &font,
            font_size,
            line_height,
            &text_system,
            &wts,
        ));
    }
    let opt_scroll = t0.elapsed();
    report("60 scroll frames (total)", base_scroll, opt_scroll);

    // Scenario C: 60 cursor-move / selection-drag frames (including SelectAll)
    let mid_byte = doc.len() / 2;
    let mid_scroll = px((total_rows as f32 / 2.0) * 22.0);
    let wts = WindowTextSystem::new(text_system.clone());
    let _ = baseline_frame(
        &doc,
        &(mid_byte..mid_byte),
        mid_scroll,
        bounds,
        &font,
        font_size,
        line_height,
        &text_system,
        &wts,
    );
    let t0 = Instant::now();
    for frame in 0..60 {
        let sel = if frame == 59 {
            0..doc.len()
        } else {
            mid_byte..(mid_byte + frame * 8).min(doc.len())
        };
        black_box(baseline_frame(
            &doc,
            &sel,
            mid_scroll,
            bounds,
            &font,
            font_size,
            line_height,
            &text_system,
            &wts,
        ));
    }
    let base_cursor = t0.elapsed();

    let wts = WindowTextSystem::new(text_system.clone());
    let mut layout = TextLayout::new();
    let _ = optimized_frame(
        &mut layout,
        &doc,
        1,
        &(mid_byte..mid_byte),
        mid_scroll,
        bounds,
        &font,
        font_size,
        line_height,
        &text_system,
        &wts,
    );
    let t0 = Instant::now();
    for frame in 0..60 {
        let sel = if frame == 59 {
            0..doc.len()
        } else {
            mid_byte..(mid_byte + frame * 8).min(doc.len())
        };
        black_box(optimized_frame(
            &mut layout,
            &doc,
            1,
            &sel,
            mid_scroll,
            bounds,
            &font,
            font_size,
            line_height,
            &text_system,
            &wts,
        ));
    }
    let opt_cursor = t0.elapsed();
    report("60 cursor/selection frames", base_cursor, opt_cursor);

    // Scenario D: 60 typing / single-line edit frames mid-document
    let edit_pos = doc[..mid_byte].rfind('\n').map_or(0, |at| at + 1) + 5;
    let wts = WindowTextSystem::new(text_system.clone());
    let mut edited = doc.clone();
    let _ = baseline_frame(
        &edited,
        &(edit_pos..edit_pos),
        mid_scroll,
        bounds,
        &font,
        font_size,
        line_height,
        &text_system,
        &wts,
    );
    let t0 = Instant::now();
    for frame in 0..60 {
        let pos = edit_pos + frame;
        let ch = if frame % 6 == 5 { " " } else { "a" };
        edited = (edited[..pos].to_owned() + ch + &edited[pos..]).into();
        black_box(baseline_frame(
            &edited,
            &((pos + 1)..(pos + 1)),
            mid_scroll,
            bounds,
            &font,
            font_size,
            line_height,
            &text_system,
            &wts,
        ));
    }
    let base_edit = t0.elapsed();

    let wts = WindowTextSystem::new(text_system.clone());
    let mut layout = TextLayout::new();
    let mut edited_opt = doc.clone();
    let mut rev = 1u64;
    let _ = optimized_frame(
        &mut layout,
        &edited_opt,
        rev,
        &(edit_pos..edit_pos),
        mid_scroll,
        bounds,
        &font,
        font_size,
        line_height,
        &text_system,
        &wts,
    );
    let t0 = Instant::now();
    for frame in 0..60 {
        let pos = edit_pos + frame;
        let ch = if frame % 6 == 5 { " " } else { "a" };
        let mut next = String::with_capacity(edited_opt.len() + ch.len());
        next.push_str(&edited_opt[..pos]);
        next.push_str(ch);
        next.push_str(&edited_opt[pos..]);
        edited_opt = next.into();
        rev += 1;
        layout.record_splice(pos..pos, ch.len());
        black_box(optimized_frame(
            &mut layout,
            &edited_opt,
            rev,
            &((pos + 1)..(pos + 1)),
            mid_scroll,
            bounds,
            &font,
            font_size,
            line_height,
            &text_system,
            &wts,
        ));
    }
    let opt_edit = t0.elapsed();
    assert_eq!(edited, edited_opt);
    report("60 typing/edit frames (total)", base_edit, opt_edit);
}

fn main() {
    println!("=== Bay Multi-line TextInput Perf Bench (--profile app) ===");
    run_suite("3k-line Markdown / My Filters", 3_000);
    run_suite("10k-line Stress Document", 10_000);
}
