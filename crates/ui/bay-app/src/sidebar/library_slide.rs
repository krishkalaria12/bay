//! Page between the tabs and Library under two fingers, or cross-fade on a button press.

use bay_runtime::sidebar_motion::{LibrarySwipe, Slide};
use gpui::{AnyElement, AnyView, div, prelude::*, px};

const CURVE: [f64; 4] = [0.22, 1., 0.36, 1.];
const SECONDS: f64 = 0.28;

#[derive(Default)]
pub struct LibrarySlide {
    shown: Option<(f32, AnyView)>,
    progress: Option<Slide>,
    width: Option<Slide>,
    drag: Option<LibrarySwipe>,
    paging: bool,
}

pub struct Placement {
    pub shown: Option<(f32, AnyView)>,
    pub open: bool,
    pub width: f32,
    pub progress: f32,
    pub moving: bool,
    paging: bool,
}

impl LibrarySlide {
    pub fn begin(&mut self, open: bool, width: f64, now: f64) {
        let start = self
            .progress
            .map_or(f64::from(open), |slide| slide.value(now));
        self.drag = Some(LibrarySwipe::new(open, start, width));
    }

    pub fn track(&mut self, travel: f64) -> bool {
        let Some(drag) = self.drag else { return false };
        self.paging = drag.owns(travel);
        let progress = if self.paging {
            drag.progress(travel)
        } else {
            0.
        };
        self.progress = Some(Slide::with_curve(progress, SECONDS, CURVE));
        self.paging
    }

    pub fn finish(&mut self) -> Option<LibrarySwipe> {
        self.drag.take()
    }

    pub fn preview(&mut self, load: impl FnOnce() -> Option<(f32, AnyView)>) {
        if self.paging && self.drag.is_some_and(|drag| !drag.from_library) && self.shown.is_none() {
            self.shown = load();
        }
    }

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
        let progress = self
            .progress
            .get_or_insert_with(|| Slide::with_curve(if open { 1. } else { 0. }, SECONDS, CURVE));
        if self.drag.is_none() {
            progress.set_target(if open { 1. } else { 0. }, now, reduced);
        }
        let (p, sliding) = (progress.value(now) as f32, progress.moving(now));
        let width = self
            .width
            .get_or_insert_with(|| Slide::with_curve(f64::from(target_width), SECONDS, CURVE));
        if self.paging {
            let library_width = self.shown.as_ref().map_or(tabs_width, |(w, _)| *w);
            width.set_target(
                f64::from(tabs_width + (library_width - tabs_width) * p),
                now,
                true,
            );
            self.paging = self.drag.is_some() || sliding;
        } else {
            width.set_target(f64::from(target_width), now, reduced || !(open || was_open));
        }
        let (shown_width, widening) = (width.value(now) as f32, width.moving(now));
        if !open && !sliding && !self.paging {
            self.shown = None;
        }
        Placement {
            open,
            shown: self.shown.clone(),
            width: shown_width,
            progress: p,
            moving: sliding || widening,
            paging: self.paging,
        }
    }
}

pub fn render(place: &Placement, tabs: AnyElement, tabs_width: f32, right: bool) -> AnyElement {
    let p = place.progress;
    if place.paging
        && let Some((width, library)) = &place.shown
    {
        // The Library is always left of the tabs, even when the sidebar docks on the right.
        let edge = p * width;
        return div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(edge - width))
                    .w(px(*width))
                    .when(!place.open, |d| d.pointer_events_none())
                    .child(library.clone()),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(edge))
                    .w(px(tabs_width))
                    .when(place.open, |d| d.pointer_events_none())
                    .child(tabs),
            )
            .into_any_element();
    }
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
