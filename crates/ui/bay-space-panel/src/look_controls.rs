//! The look's intensity wave and grain dial (ThemeEditor.tsx WaveSlider and GrainDial): a line that waves more the
//! stronger the tint, colored up to its thumb, which grows; and a dial of sixteen steps clockwise from the top (a
//! full turn is none) with the grain itself in its middle.

use bay_runtime::theme_controls::{
    DIAL, DIAL_STEPS, WAVE_AMPLITUDE, WAVE_PERIOD, custom_grain, dial_point, dial_step, dial_value,
    wave_points,
};
use bay_theme::design::{Roles, TextRole, corner, space};
use bay_widgets::ui::{Ring, focus_ring, ink, text};
use bay_widgets::{color, grain_hash};
use gpui::{
    AccessibleAction, App, Bounds, Context, Div, DragMoveEvent, Hsla, LineCap, MouseButton,
    MouseDownEvent, PathBuilder, PathStyle, Pixels, Role, Stateful, StrokeOptions, Window, div,
    point, prelude::*, px,
};

use std::cell::Cell;
use std::rc::Rc;

use super::SpacePanel;

/// The wave's ends, kept clear of the thumb.
const ENDS: f32 = 10.;
/// As tall as the wave's thumb gets, so its name is right under it.
const WAVE_HEIGHT: f32 = 38.;

#[derive(Clone, Copy)]
struct LookDrag {
    grain: bool,
}

/// Where a slider stands between its ends, how far a key moves it, and whether it goes round.
pub(super) struct Span {
    pub now: f64,
    pub ends: (f64, f64),
    pub step: f64,
    pub wraps: bool,
}

/// Makes a drawing a slider: its name and value, a keyboard stop with its outline, and the arrow keys.
pub(super) fn slider(
    drawing: Stateful<Div>,
    name: &'static str,
    value: String,
    span: Span,
    ring: Ring,
    r: &Roles,
    set: impl Fn(f64, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let Span {
        now,
        ends: (min, max),
        step,
        wraps,
    } = span;
    let set = Rc::new(move |value: f64, window: &mut Window, cx: &mut App| {
        let value = if wraps {
            min + (value - min).rem_euclid(max - min)
        } else {
            value.clamp(min, max)
        };
        set(value, window, cx);
    });
    let (more, less) = (set.clone(), set.clone());
    drawing
        .role(Role::Slider)
        .aria_label(name)
        .aria_value(value)
        .aria_numeric_value(now)
        .aria_min_numeric_value(min)
        .aria_max_numeric_value(max)
        .aria_numeric_value_step(step)
        .focusable()
        .tab_stop(true)
        .on_focus_visible_paint(focus_ring(ring, r))
        .on_a11y_action(AccessibleAction::Increment, move |_, window, cx| {
            more(now + step, window, cx);
        })
        .on_a11y_action(AccessibleAction::Decrement, move |_, window, cx| {
            less(now - step, window, cx);
        })
        .on_key_down(move |event, window, cx| {
            if event.keystroke.modifiers.modified() {
                return;
            }
            let next = match event.keystroke.key.as_str() {
                "left" | "down" => now - step,
                "right" | "up" => now + step,
                "home" => min,
                // The end of a turn is its start again.
                "end" if wraps => max - step,
                "end" => max,
                _ => return,
            };
            set(next, window, cx);
            cx.stop_propagation();
        })
}

fn percent(value: f64) -> String {
    format!("{} percent", (value * 100.).round())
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

    /// Grain from a pointer `dx`, `dy` from the dial's center: a tap at each step it passes.
    fn dial_at(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) {
        let next = dial_value(f64::from(dx), f64::from(dy), DIAL_STEPS);
        let now = self.dials().1;
        if dial_step(now, DIAL_STEPS) != dial_step(next, DIAL_STEPS) {
            bay_platform::desktop::haptic("alignment");
            self.set_dial(None, Some(next), cx);
        }
    }

    pub(super) fn look_controls(&self, width: f32, r: &Roles, cx: &mut Context<Self>) -> Div {
        let (intensity, grain) = self.dials();
        let wave_width = (width - space::BLOCK - DIAL as f32).max(60.);
        // The slider says its name itself.
        let named = |slider: Stateful<Div>, name: &'static str| {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(space::HAIR))
                .child(slider)
                .child(text(TextRole::Support, r.text_second, name))
        };
        div()
            .flex()
            .items_end()
            .gap(px(space::BLOCK))
            .child(named(self.wave(wave_width, intensity, r, cx), "Intensity"))
            .child(named(self.dial(grain, r, cx), "Grain"))
    }

    fn wave(&self, width: f32, value: f64, r: &Roles, cx: &mut Context<Self>) -> Stateful<Div> {
        let height = WAVE_HEIGHT;
        let run = (width - 2. * ENDS).max(1.);
        let thumb_x = ENDS + value as f32 * run;
        let colors: Vec<Hsla> = self.colors().iter().map(|c| color(c).into()).collect();
        let faint: Hsla = ink(r.track).into();
        let points: Vec<(f32, f32)> = wave_points(
            f64::from(ENDS),
            f64::from(width - ENDS),
            f64::from(height),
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
                // Each segment colored from the theme's first color through its last up to the thumb, faint after.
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
        let panel = cx.entity();
        let drawing = div()
            .id("theme-intensity")
            .map(|d| bay_widgets::motion_probe::track("theme-intensity", d))
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(height));
        slider(
            drawing,
            "Intensity",
            percent(value),
            Span {
                now: value,
                ends: (0., 1.),
                step: 0.05,
                wraps: false,
            },
            Ring::Within(corner::CONTROL),
            r,
            move |value, _, cx| {
                let value = (value * 100.).round() / 100.;
                panel.update(cx, |this, cx| this.set_dial(Some(value), None, cx));
            },
        )
        .child(
            div()
                .absolute()
                .left(px(4.))
                .right(px(4.))
                .top(px(height / 2. - 13.))
                .h(px(26.))
                .rounded_full()
                .bg(ink(r.group)),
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
                .bg(ink(r.text)),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                let bounds = placed.get();
                this.wave_at(f32::from(event.position.x - bounds.origin.x), width, cx);
            }),
        )
        .on_drag(LookDrag { grain: false }, |_, _, _, cx| {
            cx.new(|_| bay_widgets::NoPreview)
        })
        .on_drag_move::<LookDrag>(cx.listener(
            move |this, event: &DragMoveEvent<LookDrag>, _, cx| {
                if !event.drag(cx).grain {
                    let x = f32::from(event.event.position.x - event.bounds.origin.x);
                    this.wave_at(x, width, cx);
                }
            },
        ))
    }

    fn dial(&self, value: f64, roles: &Roles, cx: &mut Context<Self>) -> Stateful<Div> {
        let size = DIAL as f32;
        let r = size / 2.;
        let steps = dial_step(value, DIAL_STEPS);
        let dots = (0..DIAL_STEPS).filter(|i| *i != steps).map(|i| {
            let (x, y) = dial_point(i as f64 / DIAL_STEPS as f64, f64::from(r - 4.));
            div()
                .absolute()
                .left(px(r + x as f32 - 2.))
                .top(px(r + y as f32 - 2.))
                .size(px(4.))
                .rounded_full()
                .bg(ink(roles.text))
                .opacity(if i <= steps && steps > 0 { 0.45 } else { 0.15 })
        });
        let inner = size * 0.6;
        // Lighter at its top left, in light and in dark.
        let (from, to) = if roles.dark {
            (roles.control_pressed, roles.control)
        } else {
            (roles.control, roles.control_pressed)
        };
        let grain = custom_grain(value) as f32;
        let tick_color: Hsla = ink(roles.text_second).into();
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
        let panel = cx.entity();
        let drawing = div()
            .id("theme-grain")
            .map(|d| bay_widgets::motion_probe::track("theme-grain", d))
            .relative()
            .flex_none()
            .size(px(size));
        slider(
            drawing,
            "Grain",
            percent(value),
            Span {
                now: value,
                ends: (0., 1.),
                step: 1. / DIAL_STEPS as f64,
                wraps: true,
            },
            Ring::Around(r),
            roles,
            move |value, _, cx| {
                panel.update(cx, |this, cx| this.set_dial(None, Some(value), cx));
            },
        )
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
                    gpui::linear_color_stop(ink(from), 0.),
                    gpui::linear_color_stop(ink(to), 1.),
                )),
        )
        .child(marks)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                let center = placed.get().center();
                this.dial_at(
                    f32::from(event.position.x - center.x),
                    f32::from(event.position.y - center.y),
                    cx,
                );
            }),
        )
        .on_drag(LookDrag { grain: true }, |_, _, _, cx| {
            cx.new(|_| bay_widgets::NoPreview)
        })
        .on_drag_move::<LookDrag>(cx.listener(
            move |this, event: &DragMoveEvent<LookDrag>, _, cx| {
                if event.drag(cx).grain {
                    let center = event.bounds.center();
                    this.dial_at(
                        f32::from(event.event.position.x - center.x),
                        f32::from(event.event.position.y - center.y),
                        cx,
                    );
                }
            },
        ))
    }
}
