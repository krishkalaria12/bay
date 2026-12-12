//! CheckMark and ColorButton's interrupted out-quad selection transitions.

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, Window, div,
};

struct State {
    from: f32,
    to: f32,
    at: f64,
}

impl State {
    fn sample(&self, now: f64, duration: f64) -> (f32, bool) {
        let t = ((now - self.at) / duration).clamp(0., 1.) as f32;
        (
            self.from + (self.to - self.from) * (1. - (1. - t).powi(2)),
            t >= 1.,
        )
    }
}

pub(super) fn selection(
    id: impl Into<ElementId>,
    on: bool,
    millis: u64,
    render: impl FnOnce(f32) -> AnyElement + 'static,
) -> Selection {
    Selection {
        id: id.into(),
        target: f32::from(on),
        duration: millis as f64 / 1000.,
        render: Some(Box::new(render)),
    }
}

pub(super) struct Selection {
    id: ElementId,
    target: f32,
    duration: f64,
    render: Option<Box<dyn FnOnce(f32) -> AnyElement>>,
}

impl Element for Selection {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, AnyElement) {
        let value = if let Some(id) = id {
            window.with_element_state(id, |state: Option<State>, window| {
                let now = bay_widgets::clock::now();
                let mut state = state.unwrap_or(State {
                    from: self.target,
                    to: self.target,
                    at: now,
                });
                let (current, _) = state.sample(now, self.duration);
                if state.to != self.target {
                    state = State {
                        from: current,
                        to: self.target,
                        at: now,
                    };
                }
                if cx.reduce_motion() {
                    state.from = self.target;
                }
                let (current, done) = state.sample(now, self.duration);
                if !done && state.from != state.to {
                    window.request_animation_frame();
                }
                (current, state)
            })
        } else {
            self.target
        };
        let mut element = self
            .render
            .take()
            .map_or_else(|| div().into_any_element(), |render| render(value));
        (element.request_layout(window, cx), element)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        element: &mut AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) {
        element.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        element: &mut AnyElement,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        element.paint(window, cx);
    }
}
