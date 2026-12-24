//! A player's title and artist (Marquee.tsx): one that doesn't fit rests, slides to its end and comes back, fading at
//! the edges it runs past. Both slide together, the longer one setting the pace.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use bay_runtime::media::MARQUEE_FADE;
use bay_runtime::media::player::{marquee_fades, marquee_next_frame, marquee_progress};
use bay_theme::design::TextRole;
use bay_widgets::ui::ink;
use gpui::{
    App, Background, Bounds, ContentMask, FontWeight, IntoElement, Pixels, Rgba, ShapedLine,
    SharedString, Styled, TextAlign, TextRun, Window, canvas, fill, linear_color_stop,
    linear_gradient, point, px, size,
};

thread_local! {
    /// The texts sliding now, and since when: new ones start over.
    static STARTED: RefCell<Option<(String, Instant)>> = const { RefCell::new(None) };
}

fn elapsed_ms(key: &str) -> f64 {
    STARTED.with_borrow_mut(|s| {
        let started = match s {
            Some((k, at)) if k == key => *at,
            _ => {
                let at = Instant::now();
                *s = Some((key.to_owned(), at));
                at
            }
        };
        started.elapsed().as_secs_f64() * 1000.
    })
}

/// A line of the group: its text, what the text is for, its color, and its box's top.
pub struct Line {
    pub text: String,
    pub role: TextRole,
    pub color: bay_theme::Rgba,
    pub top: f32,
}

fn shape(line: &Line, window: &Window) -> ShapedLine {
    let mut font = window.text_style().font();
    font.weight = FontWeight(f32::from(line.role.weight()));
    let text = line.text.replace(['\n', '\r'], " ");
    let run = TextRun {
        len: text.len(),
        font,
        color: ink(line.color).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(SharedString::from(text), px(line.role.size()), &[run], None)
}

fn edge(background: Rgba, opacity: f64, leading: bool) -> Background {
    let solid = Rgba {
        a: background.a * opacity as f32,
        ..background
    };
    let clear = Rgba {
        a: 0.,
        ..background
    };
    let (from, to) = if leading {
        (solid, clear)
    } else {
        (clear, solid)
    };
    linear_gradient(90., linear_color_stop(from, 0.), linear_color_stop(to, 1.))
}

/// The lines, drawn over the element's width; `background` is what their ends fade into.
pub fn marquee(lines: Vec<Line>, background: Rgba) -> impl IntoElement {
    canvas(
        move |_, window, _| {
            lines
                .into_iter()
                .map(|l| (shape(&l, window), l))
                .collect::<Vec<_>>()
        },
        move |bounds: Bounds<Pixels>, lines, window: &mut Window, cx: &mut App| {
            let room = f32::from(bounds.size.width);
            let over = |line: &ShapedLine| {
                let extra = f32::from(line.width) - room;
                if extra > 0.5 { f64::from(extra) } else { 0. }
            };
            let longest = lines.iter().map(|(l, _)| over(l)).fold(0., f64::max);
            let key: String = lines.iter().map(|(_, l)| format!("{}|", l.text)).collect();
            let progress = if longest >= 1. && !cx.reduce_motion() {
                // Drawn again when its rest is over, and at 30 frames a second while it slides.
                let elapsed = elapsed_ms(&key);
                let next = marquee_next_frame(longest, elapsed);
                bay_widgets::frames::redraw_after(
                    Duration::from_secs_f64(next / 1000.),
                    window,
                    cx,
                );
                marquee_progress(longest, elapsed)
            } else {
                0.
            };
            let (leading, trailing) = marquee_fades(progress);
            for (shaped, line) in &lines {
                let overflow = over(shaped);
                let origin = bounds.origin + point(px(0.), px(line.top));
                let area = Bounds::new(origin, size(bounds.size.width, px(line.role.line())));
                let start = origin - point(px((overflow * progress) as f32), px(0.));
                window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
                    let _ = shaped.paint(
                        start,
                        px(line.role.line()),
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                });
                if overflow == 0. {
                    continue;
                }
                let fade = size(px(MARQUEE_FADE as f32), px(line.role.line()));
                let end = origin + point(bounds.size.width - fade.width, px(0.));
                window.paint_quad(fill(
                    Bounds::new(origin, fade),
                    edge(background, leading, true),
                ));
                window.paint_quad(fill(
                    Bounds::new(end, fade),
                    edge(background, trailing, false),
                ));
            }
        },
    )
    .size_full()
}
