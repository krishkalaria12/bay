//! ThemeEditor's colour field, shared by space themes and site Boosts.

use std::{cell::Cell, rc::Rc};

use bay_theme::look::{wheel_color, wheel_position};
use gpui::{
    App, Bounds, Div, DragMoveEvent, MouseButton, Pixels, Stateful, Window, div, point, prelude::*,
    px,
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
        }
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
            move |bounds, _, window, _| {
                let cell = width / 64.;
                for row in 0..(height / cell).ceil() as usize {
                    for col in 0..64 {
                        let (dx, dy) = (
                            col as f32 * cell + cell / 2. - width / 2.,
                            row as f32 * cell + cell / 2. - height / 2.,
                        );
                        let distance = (dx.hypot(dy) / radius).min(1.);
                        let angle = (dy.atan2(dx) / std::f32::consts::TAU).rem_euclid(1.);
                        let mut fill: gpui::Hsla =
                            color(&wheel_color(angle as f64, distance as f64)).into();
                        if distance >= 1. {
                            fill = fill.opacity(0.35);
                        }
                        window.paint_quad(gpui::fill(
                            Bounds::new(
                                bounds.origin + point(px(col as f32 * cell), px(row as f32 * cell)),
                                gpui::size(px(cell + 0.5), px(cell + 0.5)),
                            ),
                            fill,
                        ));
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
