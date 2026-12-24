//! ThemeEditor's dotted field and color handles.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use bay_theme::design::{Roles, corner};
use bay_theme::look::{BOTTOM_LIGHTNESS, TOP_LIGHTNESS, wheel_color, wheel_position};
use bay_widgets::ui::{Ring, ink};
use gpui::{Bounds, Context, Image, ImageFormat, MouseButton, Pixels, div, img, prelude::*, px};

use super::SpacePanel;
use super::look_controls::{Span, slider};

thread_local! {
    static IMAGES: RefCell<[Option<Arc<Image>>; 2]> = const { RefCell::new([None, None]) };
}

fn dots(dark: bool) -> Arc<Image> {
    IMAGES.with_borrow_mut(|images| {
        images[usize::from(dark)]
            .get_or_insert_with(|| {
                let bytes: &[u8] = if dark {
                    include_bytes!("../assets/theme-dots-dark.png")
                } else {
                    include_bytes!("../assets/theme-dots-light.png")
                };
                Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec()))
            })
            .clone()
    })
}

/// How far the dots' picture reaches past the field, whose edge cuts the picture's own off.
const BLEED: f32 = 2.;

impl SpacePanel {
    pub(super) fn field(
        &self,
        width: f32,
        r: &Roles,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let height = width * 236. / 268.;
        let radius = 99. * width / 268.;
        let placed = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let at = placed.clone();
        div()
            .id("theme-field")
            .map(|d| bay_widgets::motion_probe::track("theme-field", d))
            .relative()
            .w(px(width))
            .h(px(height))
            .rounded(px(corner::CARD))
            .overflow_hidden()
            .bg(ink(r.group))
            .child(
                img(dots(r.dark))
                    .absolute()
                    .left(px(-BLEED))
                    .top(px(-BLEED))
                    .w(px(width + 2. * BLEED))
                    .h(px(height + 2. * BLEED)),
            )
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
                            .border_color(ink(r.control_edge))
                            .child(
                                div()
                                    .size_full()
                                    .rounded_full()
                                    .bg(bay_widgets::color(color))
                                    .border(px(if index == 0 { 5. } else { 3. }))
                                    .border_color(ink(r.on_accent)),
                            )
                    }),
            )
            .children(self.keys(width, r, cx))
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
                cx.new(|_| bay_widgets::NoPreview)
            })
            .on_drag_move::<super::WheelDrag>(cx.listener(
                |this, event: &gpui::DragMoveEvent<super::WheelDrag>, _, cx| {
                    let super::WheelDrag { width, radius } = *event.drag(cx);
                    let local = event.event.position - event.bounds.origin;
                    this.place_first(f32::from(local.x), f32::from(local.y), width, radius, cx);
                },
            ))
    }
    /// The first color's hue and lightness as sliders over the field's two halves. The pointer goes through them.
    fn keys(
        &self,
        width: f32,
        r: &Roles,
        cx: &mut Context<Self>,
    ) -> [gpui::Stateful<gpui::Div>; 2] {
        let (angle, distance) = self
            .colors()
            .first()
            .map_or((0., 0.), |color| wheel_position(color));
        let half = |id: &'static str| {
            div()
                .id(id)
                .absolute()
                .top_0()
                .w(px(width / 2.))
                .h_full()
                .pointer_events_none()
        };
        let place = |panel: gpui::Entity<Self>| {
            move |angle: f64, distance: f64, cx: &mut gpui::App| {
                panel.update(cx, |this, cx| {
                    this.arrange(wheel_color(angle, distance), this.harmony, cx)
                });
            }
        };
        let hue = angle * 360.;
        let turn = place(cx.entity());
        let hue = slider(
            half("theme-hue").left_0(),
            "Color hue",
            format!("{hue:.0} degrees"),
            Span {
                now: hue,
                ends: (0., 360.),
                step: 5.,
                wraps: true,
            },
            Ring::Within(corner::CARD),
            r,
            move |hue, _, cx| turn(hue / 360., distance, cx),
        );
        let lightness = BOTTOM_LIGHTNESS + (TOP_LIGHTNESS - BOTTOM_LIGHTNESS) * distance;
        let lighten = place(cx.entity());
        let lightness = slider(
            half("theme-lightness").right_0(),
            "Color lightness",
            format!("{:.0} percent", lightness * 100.),
            Span {
                now: lightness,
                ends: (BOTTOM_LIGHTNESS, TOP_LIGHTNESS),
                step: 0.01,
                wraps: false,
            },
            Ring::Within(corner::CARD),
            r,
            move |lightness, _, cx| {
                let distance = (lightness - BOTTOM_LIGHTNESS) / (TOP_LIGHTNESS - BOTTOM_LIGHTNESS);
                lighten(angle, distance, cx);
            },
        );
        [hue, lightness]
    }
}
