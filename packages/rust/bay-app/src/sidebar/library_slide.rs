//! The Library replacing the tabs (library/useLibrarySlide.ts).

use bay_runtime::sidebar_motion::Slide;
use gpui::{AnyElement, AnyView, div, prelude::*, px};

#[derive(Default)]
pub struct LibrarySlide {
    shown: Option<(f32, AnyView)>,
    progress: Option<Slide>,
    width: Option<Slide>,
}

pub struct Placement {
    pub shown: Option<(f32, AnyView)>,
    pub open: bool,
    pub width: f32,
    pub progress: f32,
    pub moving: bool,
}

impl LibrarySlide {
    pub fn follow(
        &mut self,
        current: Option<(f32, AnyView)>,
        tabs_width: f32,
        now: f64,
        reduced: bool,
    ) -> Placement {
        let open = current.is_some();
        let was_open = self.shown.is_some();
        let target_width = current.as_ref().map_or(tabs_width, |(width, _)| *width);
        if let Some(current) = current {
            self.shown = Some(current);
        }
        let progress = self.progress.get_or_insert_with(|| {
            Slide::with_curve(if open { 1. } else { 0. }, 0.28, [0.22, 1., 0.36, 1.])
        });
        progress.set_target(if open { 1. } else { 0. }, now, reduced);
        let width = self.width.get_or_insert_with(|| {
            Slide::with_curve(f64::from(target_width), 0.28, [0.22, 1., 0.36, 1.])
        });
        width.set_target(f64::from(target_width), now, reduced || !(open || was_open));
        let moving = progress.moving(now) || width.moving(now);
        let p = progress.value(now) as f32;
        if !open && !progress.moving(now) {
            self.shown = None;
        }
        Placement {
            open,
            shown: self.shown.clone(),
            width: width.value(now) as f32,
            progress: p,
            moving,
        }
    }
}

pub fn render(place: &Placement, tabs: AnyElement, tabs_width: f32, right: bool) -> AnyElement {
    let p = place.progress;
    let side = if right { 1. } else { -1. };
    let place_layer = move |d: gpui::Div, x: f32| {
        if right {
            d.right(px(-x))
        } else {
            d.left(px(x))
        }
    };
    div()
        .relative()
        .size_full()
        .when(p < 1., |d| {
            d.child(
                place_layer(div().absolute().top_0().bottom_0(), -side * 28. * p)
                    .w(px(tabs_width))
                    .opacity((1. - p / 0.6).clamp(0., 1.))
                    .when(place.open, |d| d.pointer_events_none())
                    .child(tabs),
            )
        })
        .when_some(place.shown.as_ref(), |d, (width, library)| {
            d.child(
                div()
                    .absolute()
                    .inset_0()
                    .overflow_hidden()
                    .when(!place.open, |d| d.pointer_events_none())
                    .child(
                        place_layer(div().absolute().top_0().bottom_0(), side * 44. * (1. - p))
                            .w(px(*width))
                            .opacity(((p - 0.2) / 0.8).clamp(0., 1.))
                            .child(library.clone()),
                    ),
            )
        })
        .into_any_element()
}
