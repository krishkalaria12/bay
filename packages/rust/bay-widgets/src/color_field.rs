//! ThemeEditor's colour field, shared by space themes and site Boosts.

use std::{cell::Cell, rc::Rc};

use bay_theme::look::{BOTTOM_LIGHTNESS, TOP_LIGHTNESS, wheel_color, wheel_position};
use gpui::{
    AccessibleAction, App, Bounds, Div, DragMoveEvent, MouseButton, Pixels, Role, Stateful, Window,
    div, point, prelude::*, px,
};

use crate::color;

type Change = Rc<dyn Fn(&String, &mut Window, &mut App)>;

/// A hue/lightness field with a primary colour and its smaller companion dots.
pub struct ColorField {
    width: f32,
    height: f32,
    radius: f32,
    dots: (f32, f32),
    colors: Vec<String>,
    change: Option<Change>,
    layout: Option<Box<dyn Fn(Bounds<Pixels>)>>,
    dark: Option<bool>,
}

#[derive(Clone)]
struct ColorDrag;
struct DragPreview;
impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
    }
}

impl ColorField {
    pub fn new(width: f32, height: f32, colors: Vec<String>) -> Self {
        Self {
            width,
            height,
            radius: width.min(height) / 2. - 6.,
            dots: (26., 16.),
            colors,
            change: None,
            layout: None,
            dark: None,
        }
    }

    /// The theme's appearance, for the field's fill and dots; the window's when not given.
    pub fn dark(mut self, dark: bool) -> Self {
        self.dark = Some(dark);
        self
    }

    pub fn geometry(mut self, radius: f32, primary: f32, companion: f32) -> Self {
        self.radius = radius;
        self.dots = (primary, companion);
        self
    }

    pub fn on_change(mut self, change: impl Fn(&String, &mut Window, &mut App) + 'static) -> Self {
        self.change = Some(Rc::new(change));
        self
    }

    pub fn on_layout(mut self, layout: impl Fn(Bounds<Pixels>) + 'static) -> Self {
        self.layout = Some(Box::new(layout));
        self
    }

    pub fn element(self) -> Stateful<Div> {
        let Self {
            width,
            height,
            radius,
            dots,
            colors,
            change,
            layout,
            dark,
        } = self;
        let placed = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let at = placed.clone();
        let field = gpui::canvas(
            move |bounds, _, _| {
                at.set(bounds);
                if let Some(layout) = &layout {
                    layout(bounds);
                }
            },
            // ThemeEditor's field: a faint fill and the dots image (theme-dots-*.png, 268×236: 2 pt dots every 6 pt,
            // from 2 in and 4 down), stretched to the field. The colours themselves are only its dots.
            move |bounds, _, window, _| {
                let dark = dark.unwrap_or_else(|| {
                    matches!(
                        window.appearance(),
                        gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
                    )
                });
                let (fill, dot) = if dark {
                    (
                        gpui::hsla(0., 0., 1., 8. / 255.),
                        gpui::hsla(0., 0., 1., 21. / 255.),
                    )
                } else {
                    (
                        gpui::hsla(0., 0., 0., 13. / 255.),
                        gpui::hsla(0., 0., 0., 31. / 255.),
                    )
                };
                window.paint_quad(gpui::fill(bounds, fill));
                let (sx, sy) = (width / 268., height / 236.);
                for row in 0..(236. / 6.) as usize {
                    for col in 0..(268. / 6.) as usize {
                        let (x, y) = (2. + col as f32 * 6., 4. + row as f32 * 6.);
                        window.paint_quad(
                            gpui::fill(
                                Bounds::new(
                                    bounds.origin + point(px(x * sx), px(y * sy)),
                                    gpui::size(px(2. * sx), px(2. * sy)),
                                ),
                                dot,
                            )
                            .corner_radii(px(sx.min(sy))),
                        );
                    }
                }
            },
        )
        .absolute()
        .inset_0();
        let mut element = div()
            .id("color-field")
            .relative()
            .rounded(px(10.))
            .overflow_hidden()
            .w(px(width))
            .h(px(height))
            .child(field);
        for (i, c) in colors.iter().enumerate() {
            let (angle, distance) = wheel_position(c);
            let a = angle as f32 * std::f32::consts::TAU;
            let (x, y) = (
                width / 2. + a.cos() * distance as f32 * radius,
                height / 2. + a.sin() * distance as f32 * radius,
            );
            let size = if i == 0 { dots.0 } else { dots.1 };
            element = element.child(
                div()
                    .absolute()
                    .left(px(x - size / 2.))
                    .top(px(y - size / 2.))
                    .size(px(size))
                    .rounded_full()
                    .bg(color(c))
                    .border(px(2.5))
                    .border_color(gpui::white())
                    .shadow_md(),
            );
        }
        if let Some(change) = change {
            let (angle, distance) = colors.first().map_or((0., 0.), |c| wheel_position(c));
            for hue in [true, false] {
                let (id, label, value, min, max, step) = if hue {
                    ("color-hue", "Color hue", angle * 360., 0., 360., 5.)
                } else {
                    (
                        "color-lightness",
                        "Color lightness",
                        (BOTTOM_LIGHTNESS + (TOP_LIGHTNESS - BOTTOM_LIGHTNESS) * distance) * 100.,
                        BOTTOM_LIGHTNESS * 100.,
                        TOP_LIGHTNESS * 100.,
                        1.,
                    )
                };
                let change = change.clone();
                let set = Rc::new(move |value: f64, window: &mut Window, cx: &mut App| {
                    let value = if hue {
                        value.rem_euclid(360.)
                    } else {
                        value.clamp(min, max)
                    };
                    let (angle, distance) = if hue {
                        (value / 360., distance)
                    } else {
                        (
                            angle,
                            (value / 100. - BOTTOM_LIGHTNESS) / (TOP_LIGHTNESS - BOTTOM_LIGHTNESS),
                        )
                    };
                    change(&wheel_color(angle, distance), window, cx);
                });
                let increment = set.clone();
                let decrement = set.clone();
                // Keyboard controls share the wheel's bounds without intercepting pointer drags.
                element = element.child(
                    div()
                        .id(id)
                        .absolute()
                        .left(px(if hue { 0. } else { width / 2. }))
                        .top_0()
                        .w(px(width / 2.))
                        .h_full()
                        .pointer_events_none()
                        .focusable()
                        .tab_stop(true)
                        .rounded(px(8.))
                        .border(px(2.))
                        .border_color(gpui::transparent_black())
                        .focus_visible(move |s| {
                            s.border_color(gpui::rgba(if dark.unwrap_or(false) {
                                0x8ab4ffff
                            } else {
                                0x005fccff
                            }))
                        })
                        .role(Role::Slider)
                        .aria_label(label)
                        .aria_value(format!(
                            "{value:.0} {}",
                            if hue { "degrees" } else { "percent" }
                        ))
                        .aria_numeric_value(value)
                        .aria_min_numeric_value(min)
                        .aria_max_numeric_value(max)
                        .aria_numeric_value_step(step)
                        .on_a11y_action(AccessibleAction::Increment, move |_, window, cx| {
                            increment(value + step, window, cx);
                        })
                        .on_a11y_action(AccessibleAction::Decrement, move |_, window, cx| {
                            decrement(value - step, window, cx);
                        })
                        .on_key_down(move |event, window, cx| {
                            let modifiers = event.keystroke.modifiers;
                            if modifiers.platform || modifiers.control || modifiers.alt {
                                return;
                            }
                            let next = match event.keystroke.key.as_str() {
                                "left" | "down" => value - step,
                                "right" | "up" => value + step,
                                "home" => min,
                                "end" => max,
                                _ => return,
                            };
                            set(next, window, cx);
                            cx.stop_propagation();
                        }),
                );
            }
            let down = change.clone();
            element = element
                .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                    let local = event.position - placed.get().origin;
                    let (dx, dy) = (
                        f32::from(local.x) - width / 2.,
                        f32::from(local.y) - height / 2.,
                    );
                    down(
                        &wheel_color(
                            (dy.atan2(dx) / std::f32::consts::TAU) as f64,
                            (dx.hypot(dy) / radius) as f64,
                        ),
                        window,
                        cx,
                    );
                    cx.stop_propagation();
                })
                .on_drag(ColorDrag, |_, _, _, cx| cx.new(|_| DragPreview))
                .on_drag_move::<ColorDrag>(move |event: &DragMoveEvent<ColorDrag>, window, cx| {
                    let local = event.event.position - event.bounds.origin;
                    let (dx, dy) = (
                        f32::from(local.x) - width / 2.,
                        f32::from(local.y) - height / 2.,
                    );
                    change(
                        &wheel_color(
                            (dy.atan2(dx) / std::f32::consts::TAU) as f64,
                            (dx.hypot(dy) / radius) as f64,
                        ),
                        window,
                        cx,
                    );
                });
        }
        element
    }
}
