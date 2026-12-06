//! The look's intensity wave and grain dial (ThemeEditor.tsx WaveSlider and GrainDial): a line that waves more the
//! stronger the tint, coloured up to its thumb, which grows; and a dial of sixteen steps clockwise from the top (a
//! full turn is none) with the grain itself in its middle.

use bay_runtime::theme_controls::{
    DIAL, DIAL_STEPS, WAVE_AMPLITUDE, WAVE_HEIGHT, WAVE_PERIOD, custom_grain, dial_point,
    dial_step, dial_value, wave_points,
};
use bay_theme::Theme;
use bay_theme::look::{DEFAULT_GRAIN, DEFAULT_INTENSITY};
use bay_widgets::{color, grain_hash};
use gpui::{
    AccessibleAction, AnyElement, Bounds, Context, DragMoveEvent, Hsla, LineCap, MouseButton,
    MouseDownEvent, PathBuilder, PathStyle, Pixels, Role, StrokeOptions, Window, div, point,
    prelude::*, px,
};

use std::cell::Cell;
use std::rc::Rc;

use super::SpacePanel;

/// The wave's ends, kept clear of the thumb.
const ENDS: f32 = 10.;

#[derive(Clone, Copy)]
struct LookDrag {
    grain: bool,
}

/// A round-capped line through `points` (offset by `origin`).
fn stroke(
    window: &mut Window,
    origin: gpui::Point<Pixels>,
    points: &[(f32, f32)],
    width: f32,
    fill: Hsla,
) {
    if points.len() < 2 {
        return;
    }
    let mut path = PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(StrokeOptions {
        line_width: width,
        line_cap: LineCap::Round,
        ..Default::default()
    }));
    path.move_to(origin + point(px(points[0].0), px(points[0].1)));
    for (x, y) in &points[1..] {
        path.line_to(origin + point(px(*x), px(*y)));
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, fill);
    }
}

impl SpacePanel {
    /// Intensity from a pointer `x` along the wave `width` wide.
    fn wave_at(&mut self, x: f32, width: f32, cx: &mut Context<Self>) {
        let run = (width - 2. * ENDS).max(1.);
        let value = ((x - ENDS) / run).clamp(0., 1.) as f64;
        self.set_dial(Some(value), None, cx);
    }

    /// Grain from a pointer `dx`, `dy` from the dial's centre: a tap at each step it passes.
    fn dial_at(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) {
        let next = dial_value(f64::from(dx), f64::from(dy), DIAL_STEPS);
        let now = self
            .look
            .theme
            .as_ref()
            .map_or(DEFAULT_GRAIN, |t| t.grain.0);
        if dial_step(now, DIAL_STEPS) != dial_step(next, DIAL_STEPS) {
            crate::motion::haptic("alignment");
            self.set_dial(None, Some(next), cx);
        }
    }

    pub(super) fn look_controls(
        &self,
        width: f32,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (intensity, grain) = self
            .look
            .theme
            .as_ref()
            .map_or((DEFAULT_INTENSITY, DEFAULT_GRAIN), |t| {
                (t.intensity.0, t.grain.0)
            });
        let wave_width = (width - 14. - DIAL as f32).max(60.);
        div()
            .flex()
            .items_center()
            .gap(px(14.))
            .child(self.wave(wave_width, intensity, theme, cx))
            .child(self.dial(grain, theme, cx))
            .into_any_element()
    }

    fn wave(&self, width: f32, value: f64, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let height = WAVE_HEIGHT as f32;
        let run = (width - 2. * ENDS).max(1.);
        let thumb_x = ENDS + value as f32 * run;
        let mut colors: Vec<Hsla> = self.colors().iter().map(|c| color(c).into()).collect();
        if colors.is_empty() {
            colors.push(color(&theme.accent).into());
        }
        let faint: Hsla = color(if theme.dark { "#FFFFFF2E" } else { "#00000026" }).into();
        let points: Vec<(f32, f32)> = wave_points(
            f64::from(ENDS),
            f64::from(width - ENDS),
            WAVE_HEIGHT,
            value,
            WAVE_AMPLITUDE,
            WAVE_PERIOD,
            3.,
        )
        .into_iter()
        .map(|(x, y)| (x as f32, y as f32))
        .collect();
        let placed = Rc::new(Cell::new(Bounds::default()));
        let at = placed.clone();
        let line = gpui::canvas(
            move |bounds, _, _| at.set(bounds),
            move |bounds: Bounds<Pixels>, _, window, _| {
                // Each segment coloured from the theme's first colour through its last up to the thumb, faint after.
                let shade = |a: (f32, f32), b: (f32, f32)| {
                    let mid = (a.0 + b.0) / 2.;
                    if mid > thumb_x {
                        return faint;
                    }
                    let n = colors.len();
                    colors[((mid / thumb_x.max(1.)) * n as f32)
                        .floor()
                        .min(n as f32 - 1.) as usize]
                };
                let mut run: Vec<(f32, f32)> = Vec::new();
                let mut run_color = None;
                for pair in points.windows(2) {
                    let c = shade(pair[0], pair[1]);
                    if run_color != Some(c) {
                        if let Some(prev) = run_color {
                            stroke(window, bounds.origin, &run, 2.5, prev);
                        }
                        run = vec![pair[0]];
                        run_color = Some(c);
                    }
                    run.push(pair[1]);
                }
                if let Some(c) = run_color {
                    stroke(window, bounds.origin, &run, 2.5, c);
                }
            },
        )
        .absolute()
        .inset_0();
        let (thumb_w, thumb_h) = (8. + 8. * value as f32, 28. + 10. * value as f32);
        div()
            .id("theme-intensity")
            .map(|d| crate::motion::probe::track("theme-intensity", d))
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(height))
            .role(Role::Slider)
            .aria_label("Intensity")
            .aria_value(format!("{} percent", (value * 100.).round()))
            .on_a11y_action(AccessibleAction::Increment, {
                let panel = cx.entity();
                move |_, _, cx| {
                    panel.update(cx, |this, cx| {
                        this.set_dial(Some(((value + 0.1) * 10.).round().min(10.) / 10.), None, cx)
                    })
                }
            })
            .on_a11y_action(AccessibleAction::Decrement, {
                let panel = cx.entity();
                move |_, _, cx| {
                    panel.update(cx, |this, cx| {
                        this.set_dial(Some(((value - 0.1) * 10.).round().max(0.) / 10.), None, cx)
                    })
                }
            })
            .child(
                div()
                    .absolute()
                    .left(px(4.))
                    .right(px(4.))
                    .top(px(height / 2. - 13.))
                    .h(px(26.))
                    .rounded(px(13.))
                    .bg(color(if theme.dark { "#FFFFFF0F" } else { "#00000009" })),
            )
            .child(line)
            .child(
                div()
                    .absolute()
                    .left(px(thumb_x - thumb_w / 2.))
                    .top(px((height - thumb_h) / 2.))
                    .w(px(thumb_w))
                    .h(px(thumb_h))
                    .rounded(px(thumb_w / 2.))
                    .bg(color(if theme.dark { "#FFFFFF" } else { "#1C1C1E" })),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    let bounds = placed.get();
                    this.wave_at(f32::from(event.position.x - bounds.origin.x), width, cx);
                }),
            )
            .on_drag(LookDrag { grain: false }, |_, _, _, cx| {
                cx.new(|_| crate::card::NoPreview)
            })
            .on_drag_move::<LookDrag>(cx.listener(
                move |this, event: &DragMoveEvent<LookDrag>, _, cx| {
                    if !event.drag(cx).grain {
                        let x = f32::from(event.event.position.x - event.bounds.origin.x);
                        this.wave_at(x, width, cx);
                    }
                },
            ))
            .into_any_element()
    }

    fn dial(&self, value: f64, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let size = DIAL as f32;
        let r = size / 2.;
        let steps = dial_step(value, DIAL_STEPS);
        let mark = if theme.dark { "#FFFFFF" } else { "#000000" };
        let dots = (0..DIAL_STEPS).filter(|i| *i != steps).map(|i| {
            let (x, y) = dial_point(i as f64 / DIAL_STEPS as f64, f64::from(r - 4.));
            div()
                .absolute()
                .left(px(r + x as f32 - 2.))
                .top(px(r + y as f32 - 2.))
                .size(px(4.))
                .rounded_full()
                .bg(color(mark))
                .opacity(if i <= steps && steps > 0 { 0.45 } else { 0.15 })
        });
        let inner = size * 0.6;
        let (from, to) = if theme.dark {
            ("#5A5A5E", "#2C2C2E")
        } else {
            ("#E4E4E7", "#B9B9BE")
        };
        let grain = custom_grain(value) as f32;
        let tick_color: Hsla = color(if theme.dark { "#D1D1D1" } else { "#757575" }).into();
        let angle = steps as f64 / DIAL_STEPS as f64;
        let placed = Rc::new(Cell::new(Bounds::default()));
        let at = placed.clone();
        let marks = gpui::canvas(
            move |bounds, _, _| at.set(bounds),
            move |bounds: Bounds<Pixels>, _, window, _| {
                // The grain itself, as the window shows it, over the disc: a cell a point, white or black by its hash.
                if grain > 0. {
                    let half = inner / 2.;
                    let cells = inner as i32;
                    for row in 0..cells {
                        for col in 0..cells {
                            let (dx, dy) = (col as f32 + 0.5 - half, row as f32 + 0.5 - half);
                            if dx * dx + dy * dy > half * half {
                                continue;
                            }
                            let g = grain_hash(col as f32, row as f32);
                            let alpha = (g - 0.5).abs() * 2. * grain;
                            let shade = if g >= 0.5 {
                                gpui::white()
                            } else {
                                gpui::black()
                            };
                            let origin = bounds.origin
                                + point(px(r - half + col as f32), px(r - half + row as f32));
                            window.paint_quad(gpui::fill(
                                Bounds::new(origin, gpui::size(px(1.), px(1.))),
                                shade.opacity(alpha),
                            ));
                        }
                    }
                }
                // The pointer: a short bar on the ring, along the radius.
                let (ox, oy) = dial_point(angle, f64::from(r - 4. - 3.));
                let (ix, iy) = dial_point(angle, f64::from(r - 4. + 3.));
                stroke(
                    window,
                    bounds.origin,
                    &[
                        (r + ox as f32, r + oy as f32),
                        (r + ix as f32, r + iy as f32),
                    ],
                    4.,
                    tick_color,
                );
            },
        )
        .absolute()
        .inset_0();
        div()
            .id("theme-grain")
            .map(|d| crate::motion::probe::track("theme-grain", d))
            .relative()
            .flex_none()
            .size(px(size))
            .role(Role::Slider)
            .aria_label("Grain")
            .aria_value(format!("{} percent", (value * 100.).round()))
            .on_a11y_action(AccessibleAction::Increment, {
                let panel = cx.entity();
                move |_, _, cx| {
                    panel.update(cx, |this, cx| {
                        this.set_dial(
                            None,
                            Some(((steps + 1) % DIAL_STEPS) as f64 / DIAL_STEPS as f64),
                            cx,
                        )
                    })
                }
            })
            .on_a11y_action(AccessibleAction::Decrement, {
                let panel = cx.entity();
                move |_, _, cx| {
                    panel.update(cx, |this, cx| {
                        this.set_dial(
                            None,
                            Some(
                                ((steps + DIAL_STEPS - 1) % DIAL_STEPS) as f64 / DIAL_STEPS as f64,
                            ),
                            cx,
                        )
                    })
                }
            })
            .children(dots)
            .child(
                div()
                    .absolute()
                    .left(px(r - inner / 2.))
                    .top(px(r - inner / 2.))
                    .size(px(inner))
                    .rounded_full()
                    .bg(gpui::linear_gradient(
                        135.,
                        gpui::linear_color_stop(color(from), 0.),
                        gpui::linear_color_stop(color(to), 1.),
                    )),
            )
            .child(marks)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    let centre = placed.get().center();
                    this.dial_at(
                        f32::from(event.position.x - centre.x),
                        f32::from(event.position.y - centre.y),
                        cx,
                    );
                }),
            )
            .on_drag(LookDrag { grain: true }, |_, _, _, cx| {
                cx.new(|_| crate::card::NoPreview)
            })
            .on_drag_move::<LookDrag>(cx.listener(
                move |this, event: &DragMoveEvent<LookDrag>, _, cx| {
                    if event.drag(cx).grain {
                        let centre = event.bounds.center();
                        this.dial_at(
                            f32::from(event.event.position.x - centre.x),
                            f32::from(event.event.position.y - centre.y),
                            cx,
                        );
                    }
                },
            ))
            .into_any_element()
    }
}
