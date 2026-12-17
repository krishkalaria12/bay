//! The Library replacing the tabs (library/useLibrarySlide.ts). The Library button cross-fades them; a two-finger
//! swipe treats the Library as Arc does, a page before the first space: it follows the fingers in from the left, and
//! letting go carries both pages on from where they were.

use bay_runtime::sidebar_motion::Slide;
use gpui::{AnyElement, AnyView, div, prelude::*, px};

const CURVE: [f64; 4] = [0.22, 1., 0.36, 1.];
const SECONDS: f64 = 0.28;

#[derive(Default)]
pub struct LibrarySlide {
    shown: Option<(f32, AnyView)>,
    progress: Option<Slide>,
    width: Option<Slide>,
    /// A swipe's hand-off: the open or close runs as pages, from this far the tabs were pushed toward the right.
    page_from: Option<f32>,
    /// The open Library pushed back toward the tabs by fingers on their way to the first space.
    back: Option<Slide>,
}

/// Fingers on the Library's way in or out.
pub enum Swipe {
    None,
    /// Paging toward the Library from the first space: the tabs pushed this far right, the Library (its width and
    /// view) beside them.
    Reveal(f32, (f32, AnyView)),
    /// Paging from the open Library toward the first space: the Library pushed this far left.
    Back(f32),
}

pub struct Placement {
    pub shown: Option<(f32, AnyView)>,
    pub open: bool,
    pub width: f32,
    pub progress: f32,
    pub moving: bool,
    /// As pages side by side: how far the tabs are pushed right, the Library a page before them.
    pub page: Option<f32>,
}

impl LibrarySlide {
    /// A swipe let go: the next open or close carries the pages on from `pushed`, how far the tabs were pushed right.
    pub fn swiped(&mut self, pushed: f32) {
        self.page_from = Some(pushed);
    }

    /// How far fingers have pushed the open Library back, in points.
    pub fn back(&self, now: f64) -> f32 {
        self.back.as_ref().map_or(0., |b| b.value(now) as f32)
    }

    pub fn follow(
        &mut self,
        current: Option<(f32, AnyView)>,
        tabs_width: f32,
        swipe: Swipe,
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
        progress.set_target(if open { 1. } else { 0. }, now, reduced);
        let (p, sliding) = (progress.value(now) as f32, progress.moving(now));
        let width = self
            .width
            .get_or_insert_with(|| Slide::with_curve(f64::from(target_width), SECONDS, CURVE));
        width.set_target(f64::from(target_width), now, reduced || !(open || was_open));
        let (shown_width, widening) = (width.value(now) as f32, width.moving(now));
        // Fingers pushing the open Library back move it at once; let go short, it slides home.
        match (&swipe, open) {
            (Swipe::Back(pushed), true) => {
                self.back
                    .get_or_insert_with(|| Slide::with_curve(0., SECONDS, CURVE))
                    .set_target(f64::from(*pushed), now, true);
            }
            _ => {
                if let Some(back) = self.back.as_mut() {
                    back.set_target(0., now, reduced || !open);
                }
            }
        }
        let back = self.back(now);
        let library_width = self.shown.as_ref().map_or(target_width, |(w, _)| *w);
        let mut moving = sliding || widening;
        if self.back.as_ref().is_some_and(|b| b.moving(now)) {
            moving = true;
        } else if back == 0. {
            self.back = None;
        }
        if !moving {
            self.page_from = None;
        }
        if !open && !sliding {
            self.shown = None;
        }
        let mut shown = self.shown.clone();
        let page = match swipe {
            Swipe::Reveal(pushed, preview) if !open && shown.is_none() => {
                let pushed = pushed.min(preview.0);
                shown = Some(preview);
                Some(pushed)
            }
            _ => match self.page_from {
                // Opening: on from where the fingers left the tabs to the Library's full width.
                Some(from) if open => Some(from + (library_width - from) * p),
                // Closing: from where they left the Library back to the tabs.
                Some(from) => Some(from * p),
                None if open && back > 0. => Some(library_width - back),
                None => None,
            },
        };
        Placement {
            open,
            shown,
            width: shown_width,
            progress: p,
            moving,
            page,
        }
    }
}

pub fn render(place: &Placement, tabs: AnyElement, tabs_width: f32, right: bool) -> AnyElement {
    if let Some(pushed) = place.page {
        return render_pages(place, pushed, tabs, tabs_width);
    }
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

/// The tabs pushed `pushed` points right with the Library a page before them, as two pages side by side.
fn render_pages(place: &Placement, pushed: f32, tabs: AnyElement, tabs_width: f32) -> AnyElement {
    div()
        .relative()
        .size_full()
        .overflow_hidden()
        .when(pushed < place.width, |d| {
            d.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(pushed))
                    .w(px(tabs_width))
                    .when(place.open, |d| d.pointer_events_none())
                    .child(tabs),
            )
        })
        .when_some(place.shown.as_ref(), |d, (width, library)| {
            d.when(pushed > 0., |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(px(pushed - width))
                        .w(px(*width))
                        .when(!place.open, |d| d.pointer_events_none())
                        .child(library.clone()),
                )
            })
        })
        .into_any_element()
}
