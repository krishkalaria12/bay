//! A line that fades out at its end rather than ending in "…" (FadeLabel, BayFadeLabel in ShellModule.swift), in the
//! surrounding text's font and colour.

use bay_runtime::site::address::{FADE_WIDTH, fade_opacity_over};
use gpui::{
    App, Bounds, ContentMask, IntoElement, Pixels, SharedString, Styled, TextAlign, TextRun,
    Window, canvas, point, px,
};

/// One run per character, each as opaque as `fade_opacity` says at its centre.
fn faded_runs(
    text: &str,
    run: &TextRun,
    x_at: impl Fn(usize) -> f32,
    room: f32,
    fade: f32,
) -> Vec<TextRun> {
    let width = x_at(text.len());
    if width <= room {
        return vec![run.clone()];
    }
    text.char_indices()
        .map(|(i, c)| {
            let centre = (x_at(i) + x_at(i + c.len_utf8())) / 2.;
            let mut color = run.color;
            color.a *= fade_opacity_over(centre, width, room, fade);
            TextRun {
                len: c.len_utf8(),
                color,
                ..run.clone()
            }
        })
        .collect()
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
            let style = window.text_style();
            let size = style.font_size.to_pixels(window.rem_size());
            let height = style.line_height_in_pixels(window.rem_size());
            let run = TextRun {
                len: text.len(),
                font: style.font(),
                color: style.color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let system = window.text_system().clone();
            let plain = system.shape_line(text.clone(), size, std::slice::from_ref(&run), None);
            let room = f32::from(bounds.size.width);
            let runs = faded_runs(&text, &run, |i| f32::from(plain.x_for_index(i)), room, fade);
            let line = system.shape_line(text.clone(), size, &runs, None);
            let origin = bounds.origin + point(px(0.), (bounds.size.height - height) / 2.);
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                let _ = line.paint(origin, height, TextAlign::Left, None, window, cx);
            });
        },
    )
    .size_full()
}
