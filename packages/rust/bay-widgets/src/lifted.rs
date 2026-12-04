//! An element drawn over its siblings but still clipped by what holds it: a list's row lifted by a drag, which slides
//! over the rows after it and stays inside the list. GPUI's `deferred` draws over everything, the list's edges too.

use gpui::{
    AnyElement, App, Bounds, ElementId, GlobalElementId, InspectorElementId, IntoElement, LayoutId,
    Pixels, Window, prelude::*,
};

/// Draws `child` after its siblings, within the clip it's in.
pub fn lifted(child: impl IntoElement) -> Lifted {
    Lifted(Some(child.into_any_element()))
}

pub struct Lifted(Option<AnyElement>);

impl Element for Lifted {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let child = self.0.as_mut().expect("laid out once, before its prepaint");
        (child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        window: &mut Window,
        _cx: &mut App,
    ) {
        if let Some(child) = self.0.take() {
            let (offset, mask) = (window.element_offset(), window.content_mask());
            window.defer_draw(child, offset, 1, Some(mask));
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        _prepaint: &mut (),
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }
}
