//! ThemeEditor's dotted field and colour handles.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use bay_theme::look::wheel_position;
use gpui::{Bounds, Context, Image, ImageFormat, MouseButton, Pixels, div, img, prelude::*, px};

use super::SpacePanel;

thread_local! {
    static IMAGES: RefCell<[Option<Arc<Image>>; 2]> = const { RefCell::new([None, None]) };
}

fn dots(dark: bool) -> Arc<Image> {
    IMAGES.with_borrow_mut(|images| {
        images[usize::from(dark)]
            .get_or_insert_with(|| {
                let bytes: &[u8] = if dark {
                    include_bytes!("../../../../../apps/browser/assets/theme-dots-dark.png")
                } else {
                    include_bytes!("../../../../../apps/browser/assets/theme-dots-light.png")
                };
                Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec()))
            })
            .clone()
    })
}

impl SpacePanel {
    pub(super) fn field(
        &self,
        width: f32,
        dark: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let height = width * 236. / 268.;
        let radius = 99. * width / 268.;
        let placed = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let at = placed.clone();
        div()
            .id("theme-field")
            .map(|d| crate::motion::probe::track("theme-field", d))
            .relative()
            .w(px(width))
            .h(px(height))
            .rounded(px(10.))
            .overflow_hidden()
            .bg(bay_widgets::color(if dark {
                "#FFFFFF08"
            } else {
                "#0000000D"
            }))
            .child(img(dots(dark)).w(px(width)).h(px(height)))
            .children(
                self.colors()
                    .iter()
                    .enumerate()
                    .rev()
                    .map(|(index, color)| {
                        let (angle, distance) = wheel_position(color);
                        let angle = angle as f32 * std::f32::consts::TAU;
                        let (x, y) = (
                            width / 2. + angle.cos() * distance as f32 * radius,
                            height / 2. + angle.sin() * distance as f32 * radius,
                        );
                        let size = if index == 0 { 34. } else { 20. };
                        div()
                            .absolute()
                            .left(px(x - size / 2. - 1.))
                            .top(px(y - size / 2. - 1.))
                            .size(px(size + 2.))
                            .rounded_full()
                            .border(px(1.))
                            .border_color(bay_widgets::color("#00000026"))
                            .child(
                                div()
                                    .size_full()
                                    .rounded_full()
                                    .bg(bay_widgets::color(color))
                                    .border(px(if index == 0 { 5. } else { 3. }))
                                    .border_color(gpui::white()),
                            )
                    }),
            )
            .child(
                gpui::canvas(move |bounds, _, _| at.set(bounds), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    let local = event.position - placed.get().origin;
                    this.place_first(f32::from(local.x), f32::from(local.y), width, radius, cx);
                    cx.stop_propagation();
                }),
            )
            .on_drag(super::WheelDrag { width, radius }, |_, _, _, cx| {
                cx.new(|_| crate::card::NoPreview)
            })
            .on_drag_move::<super::WheelDrag>(cx.listener(
                |this, event: &gpui::DragMoveEvent<super::WheelDrag>, _, cx| {
                    let super::WheelDrag { width, radius } = *event.drag(cx);
                    let local = event.event.position - event.bounds.origin;
                    this.place_first(f32::from(local.x), f32::from(local.y), width, radius, cx);
                },
            ))
    }
}

/// Stripes clipped to the swatch's circular edge.
pub(super) fn swatch(colors: &[&str]) -> gpui::Div {
    let count = colors.len().max(1) as f32;
    div()
        .relative()
        .rounded_full()
        .bg(bay_widgets::color(
            colors.first().copied().unwrap_or("#808080"),
        ))
        .children(colors.iter().enumerate().skip(1).map(|(index, value)| {
            let color = bay_widgets::color(value);
            let at = index as f32 / count;
            div()
                .absolute()
                .inset_0()
                .rounded_full()
                .bg(gpui::linear_gradient(
                    90.,
                    gpui::linear_color_stop(gpui::Rgba { a: 0., ..color }, at),
                    gpui::linear_color_stop(color, at + 0.001),
                ))
        }))
}
