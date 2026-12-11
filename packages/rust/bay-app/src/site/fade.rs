//! A line that fades out at its end rather than ending in "…" (FadeLabel, BayFadeLabel in ShellModule.swift), in the
//! surrounding text's font and colour.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use bay_runtime::site::address::{FADE_WIDTH, fade_opacity_over};
use gpui::{
    App, Bounds, ContentMask, IntoElement, Pixels, ShapedLine, SharedString, Styled, TextAlign,
    TextRun, Window, canvas, point, px,
};

#[derive(Clone, PartialEq, Eq, Hash)]
struct LineKey {
    text: SharedString,
    room_q: i32,
    fade_q: i32,
    size_bits: u32,
    color_bits: [u32; 4],
    font_hash: u64,
}

const MAX_CACHED_LINES: usize = 512;

thread_local! {
    static SHAPED_CACHE: RefCell<HashMap<LineKey, Rc<ShapedLine>>> = RefCell::new(HashMap::new());
}

fn font_fingerprint(font: &gpui::Font) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    font.hash(&mut h);
    h.finish()
}

/// Emits one solid run for the un-faded prefix, per-character runs only in the narrow fade zone,
/// and truncates characters completely past the clip edge so HarfBuzz/CoreText skips invisible tails.
fn faded_runs_truncated<'a>(
    text: &'a str,
    run: &TextRun,
    x_at: impl Fn(usize) -> f32,
    width: f32,
    room: f32,
    fade: f32,
) -> (&'a str, Vec<TextRun>) {
    let fade_start = (room - fade).max(0.0);
    let clip_end = room + 4.0;
    let mut runs: Vec<TextRun> = Vec::with_capacity(10);
    let mut solid_end = 0usize;
    let mut cut_end = text.len();
    for (i, c) in text.char_indices() {
        let next = i + c.len_utf8();
        let x0 = x_at(i);
        if x0 > clip_end {
            cut_end = i;
            break;
        }
        let x1 = x_at(next);
        let centre = (x0 + x1) * 0.5;
        if centre <= fade_start && runs.is_empty() {
            solid_end = next;
            continue;
        }
        if solid_end > 0 && runs.is_empty() {
            runs.push(TextRun {
                len: solid_end,
                ..run.clone()
            });
        }
        let mut color = run.color;
        color.a *= fade_opacity_over(centre, width, room, fade);
        runs.push(TextRun {
            len: c.len_utf8(),
            color,
            ..run.clone()
        });
    }
    if runs.is_empty() {
        runs.push(TextRun {
            len: cut_end,
            ..run.clone()
        });
    }
    (&text[..cut_end], runs)
}

/// The text, vertically centred in the element's box and fading over its last points when it doesn't fit.
pub fn fade_text(text: impl Into<SharedString>) -> impl IntoElement {
    fade_text_over(text, FADE_WIDTH)
}

/// `fade_text` fading over its last `fade` points (FadeLabel's fadeWidth: 24 unless a caller sets it).
pub fn fade_text_over(text: impl Into<SharedString>, fade: f32) -> impl IntoElement {
    let text: SharedString = text.into();
    canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, (), window: &mut Window, cx: &mut App| {
            let room = f32::from(bounds.size.width);
            if text.is_empty() || room <= 0.0 {
                return;
            }
            let style = window.text_style();
            let size = style.font_size.to_pixels(window.rem_size());
            let height = style.line_height_in_pixels(window.rem_size());
            let font = style.font();
            let color = style.color;
            let key = LineKey {
                text: text.clone(),
                room_q: (room * 2.0).round() as i32,
                fade_q: (fade * 2.0).round() as i32,
                size_bits: f32::from(size).to_bits(),
                color_bits: [
                    color.h.to_bits(),
                    color.s.to_bits(),
                    color.l.to_bits(),
                    color.a.to_bits(),
                ],
                font_hash: font_fingerprint(&font),
            };
            let line = SHAPED_CACHE.with_borrow(|cache| cache.get(&key).cloned());
            let line = match line {
                Some(cached) => cached,
                None => {
                    let run = TextRun {
                        len: text.len(),
                        font,
                        color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let system = window.text_system().clone();
                    let plain =
                        system.shape_line(text.clone(), size, std::slice::from_ref(&run), None);
                    let width = f32::from(plain.width);
                    let shaped = if width <= room {
                        plain
                    } else {
                        let (slice, runs) = faded_runs_truncated(
                            &text,
                            &run,
                            |i| f32::from(plain.x_for_index(i)),
                            width,
                            room,
                            fade,
                        );
                        let slice_text = if slice.len() == text.len() {
                            text.clone()
                        } else {
                            SharedString::from(slice.to_owned())
                        };
                        system.shape_line(slice_text, size, &runs, None)
                    };
                    let rc = Rc::new(shaped);
                    SHAPED_CACHE.with_borrow_mut(|cache| {
                        if cache.len() >= MAX_CACHED_LINES {
                            cache.clear();
                        }
                        cache.insert(key, rc.clone());
                    });
                    rc
                }
            };
            let origin = bounds.origin + point(px(0.), (bounds.size.height - height) / 2.);
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                let _ = line.paint(origin, height, TextAlign::Left, None, window, cx);
            });
        },
    )
    .size_full()
}
