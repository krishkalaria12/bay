use crate::{
    AnyElement, App, Bounds, Corners, Div, DivFrameState, Edges, Element, ElementId,
    GlobalElementId, Hitbox, InspectorElementId, InteractiveElement, Interactivity, LayoutId,
    PaintVisualEffect, ParentElement, Pixels, Position, Stateful, Style, StyleRefinement, Styled,
    VisualEffectBlending, VisualEffectMaterial, VisualEffectState, Window, div, px,
};
use std::{cell::Cell, rc::Rc};

/// A container whose background is a system material, such as an
/// `NSVisualEffectView` on macOS, with its children drawn on top.
///
/// The material follows the element's bounds and rounded corners and is
/// clipped like any other content. Where the platform has no system
/// materials, or while the element is translucent, only the children and the
/// element's own style are drawn.
#[track_caller]
pub fn visual_effect(material: VisualEffectMaterial) -> VisualEffect {
    let look = Rc::new(Cell::new(EffectLook {
        material,
        ..EffectLook::default()
    }));
    VisualEffect {
        div: div().child(EffectLayer(look.clone())),
        look,
    }
}

/// An element that shows a system material beneath its children, created with
/// [`visual_effect`].
pub struct VisualEffect {
    div: Div,
    look: Rc<Cell<EffectLook>>,
}

#[derive(Clone, Copy, Default)]
struct EffectLook {
    material: VisualEffectMaterial,
    blending: VisualEffectBlending,
    state: VisualEffectState,
    emphasized: bool,
    frame: Option<EffectFrame>,
}

#[derive(Clone, Copy)]
struct EffectFrame {
    id: Option<u64>,
    bounds: Bounds<Pixels>,
    corner_radii: Corners<Pixels>,
}

impl VisualEffect {
    /// Sets the material shown.
    pub fn material(self, material: VisualEffectMaterial) -> Self {
        self.update(|look| look.material = material)
    }

    /// Sets what the material blurs.
    pub fn blending(self, blending: VisualEffectBlending) -> Self {
        self.update(|look| look.blending = blending)
    }

    /// Sets whether the material looks active.
    pub fn state(self, state: VisualEffectState) -> Self {
        self.update(|look| look.state = state)
    }

    /// Sets whether the material uses its emphasized look.
    pub fn emphasized(self, emphasized: bool) -> Self {
        self.update(|look| look.emphasized = emphasized)
    }

    fn update(self, change: impl FnOnce(&mut EffectLook)) -> Self {
        let mut look = self.look.get();
        change(&mut look);
        self.look.set(look);
        self
    }

    fn corner_radii_for(&mut self, rem_size: Pixels) -> Corners<Pixels> {
        let radii = &Styled::style(&mut self.div).corner_radii;
        Corners {
            top_left: radii.top_left.unwrap_or_default(),
            top_right: radii.top_right.unwrap_or_default(),
            bottom_right: radii.bottom_right.unwrap_or_default(),
            bottom_left: radii.bottom_left.unwrap_or_default(),
        }
        .to_pixels(rem_size)
    }
}

impl Stateful<VisualEffect> {
    /// Sets the material shown.
    pub fn material(mut self, material: VisualEffectMaterial) -> Self {
        self.element = self.element.material(material);
        self
    }

    /// Sets what the material blurs.
    pub fn blending(mut self, blending: VisualEffectBlending) -> Self {
        self.element = self.element.blending(blending);
        self
    }

    /// Sets whether the material looks active.
    pub fn state(mut self, state: VisualEffectState) -> Self {
        self.element = self.element.state(state);
        self
    }

    /// Sets whether the material uses its emphasized look.
    pub fn emphasized(mut self, emphasized: bool) -> Self {
        self.element = self.element.emphasized(emphasized);
        self
    }
}

impl Styled for VisualEffect {
    fn style(&mut self) -> &mut StyleRefinement {
        Styled::style(&mut self.div)
    }
}

impl ParentElement for VisualEffect {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.div.extend(elements);
    }
}

impl InteractiveElement for VisualEffect {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.div.interactivity()
    }
}

impl Element for VisualEffect {
    type RequestLayoutState = DivFrameState;
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        Element::id(&self.div)
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        self.div.source_location()
    }

    fn a11y_role(&self) -> Option<accesskit::Role> {
        self.div.a11y_role()
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        self.div.write_a11y_info(node);
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut crate::A11ySubtreeBuilder,
    ) {
        self.div.a11y_synthetic_children(prepaint, builder);
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.div.request_layout(id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.div
            .prepaint(id, inspector_id, bounds, request_layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let corner_radii = self.corner_radii_for(window.rem_size());
        let mut look = self.look.get();
        look.frame = Some(EffectFrame {
            id: id.map(GlobalElementId::path_hash),
            bounds,
            corner_radii,
        });
        self.look.set(look);
        self.div.paint(
            id,
            inspector_id,
            bounds,
            request_layout,
            prepaint,
            window,
            cx,
        );
    }
}

struct EffectLayer(Rc<Cell<EffectLook>>);

impl Element for EffectLayer {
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
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = Style {
            position: Position::Absolute,
            inset: Edges::all(px(0.).into()),
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        _cx: &mut App,
    ) {
        let look = self.0.get();
        if let Some(frame) = look.frame {
            window.paint_visual_effect(PaintVisualEffect {
                id: frame.id,
                bounds: frame.bounds,
                corner_radii: frame.corner_radii,
                material: look.material,
                blending: look.blending,
                state: look.state,
                emphasized: look.emphasized,
            });
        }
    }
}

