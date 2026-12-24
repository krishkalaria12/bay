use crate::{
    AnyElement, App, BackdropAppearance, Bounds, Corners, Div, DivFrameState, Edges, Element,
    ElementId, GlobalElementId, Hitbox, InspectorElementId, InteractiveElement, Interactivity,
    LayoutId, LiquidGlassStyle, PaintLiquidGlass, ParentElement, Pixels, Position, Rgba, Size,
    Stateful, Style, StyleRefinement, Styled, Window, div, px,
};
use std::{cell::Cell, rc::Rc};

#[allow(missing_docs)]
#[track_caller]
pub fn liquid_glass() -> LiquidGlass {
    let look = Rc::new(Cell::new(GlassLook::default()));
    LiquidGlass {
        div: div().child(GlassLayer(look.clone())),
        look,
    }
}

#[allow(missing_docs)]
pub struct LiquidGlass {
    div: Div,
    look: Rc<Cell<GlassLook>>,
}

#[derive(Clone, Copy, Default)]
struct GlassLook {
    tint: Option<Rgba>,
    style: LiquidGlassStyle,
    group_id: Option<u64>,
    alpha: Option<f32>,
    fades: bool,
    backing: Option<Rgba>,
    appearance: Option<BackdropAppearance>,
    frame: Option<GlassFrame>,
}

#[derive(Clone, Copy)]
struct GlassFrame {
    id: Option<u64>,
    bounds: Bounds<Pixels>,
    corner_radius: Pixels,
}

#[allow(missing_docs)]
impl LiquidGlass {
    pub fn tint(self, tint: impl Into<Rgba>) -> Self {
        let tint = tint.into();
        self.update(|look| look.tint = Some(tint))
    }

    pub fn style(self, style: LiquidGlassStyle) -> Self {
        self.update(|look| look.style = style)
    }

    pub fn group_id(self, group_id: u64) -> Self {
        self.update(|look| look.group_id = Some(group_id))
    }

    /// Sets the alpha of the native glass view, from 0 to 1, keeping it real glass rather than
    /// the painted frost a fading element falls back to.
    pub fn alpha(self, alpha: f32) -> Self {
        self.update(|look| look.alpha = Some(alpha))
    }

    /// Fades the glass with the element, as real glass.
    pub fn fades(self) -> Self {
        self.update(|look| look.fades = true)
    }

    /// Puts a color under the glass, for where it reaches over what this window paints.
    pub fn backing(self, color: impl Into<Rgba>) -> Self {
        let color = color.into();
        self.update(|look| look.backing = Some(color))
    }

    /// Makes the glass light or dark, whatever the window is.
    pub fn appearance(self, appearance: BackdropAppearance) -> Self {
        self.update(|look| look.appearance = Some(appearance))
    }

    pub fn corner_radius(self, corner_radius: impl Into<Pixels>) -> Self {
        self.rounded(corner_radius.into())
    }

    fn update(self, change: impl FnOnce(&mut GlassLook)) -> Self {
        let mut look = self.look.get();
        change(&mut look);
        self.look.set(look);
        self
    }

    fn corner_radius_for(&mut self, size: Size<Pixels>, rem_size: Pixels) -> Pixels {
        let radii = &Styled::style(&mut self.div).corner_radii;
        let corners = Corners {
            top_left: radii.top_left.unwrap_or_default(),
            top_right: radii.top_right.unwrap_or_default(),
            bottom_right: radii.bottom_right.unwrap_or_default(),
            bottom_left: radii.bottom_left.unwrap_or_default(),
        }
        .to_pixels(rem_size)
        .clamp_radii_for_quad_size(size);
        corners
            .top_left
            .max(corners.top_right)
            .max(corners.bottom_right)
            .max(corners.bottom_left)
    }
}

#[allow(missing_docs)]
impl Stateful<LiquidGlass> {
    pub fn tint(mut self, tint: impl Into<Rgba>) -> Self {
        self.element = self.element.tint(tint);
        self
    }

    pub fn style(mut self, style: LiquidGlassStyle) -> Self {
        self.element = self.element.style(style);
        self
    }

    pub fn group_id(mut self, group_id: u64) -> Self {
        self.element = self.element.group_id(group_id);
        self
    }

    /// Sets the alpha of the native glass view, from 0 to 1, keeping it real glass rather than
    /// the painted frost a fading element falls back to.
    pub fn alpha(mut self, alpha: f32) -> Self {
        self.element = self.element.alpha(alpha);
        self
    }

    /// Fades the glass with the element, as real glass.
    pub fn fades(mut self) -> Self {
        self.element = self.element.fades();
        self
    }

    /// Puts a color under the glass, for where it reaches over what this window paints.
    pub fn backing(mut self, color: impl Into<Rgba>) -> Self {
        self.element = self.element.backing(color);
        self
    }

    /// Makes the glass light or dark, whatever the window is.
    pub fn appearance(mut self, appearance: BackdropAppearance) -> Self {
        self.element = self.element.appearance(appearance);
        self
    }

    pub fn corner_radius(mut self, corner_radius: impl Into<Pixels>) -> Self {
        self.element = self.element.corner_radius(corner_radius);
        self
    }
}

impl Styled for LiquidGlass {
    fn style(&mut self) -> &mut StyleRefinement {
        Styled::style(&mut self.div)
    }
}

impl ParentElement for LiquidGlass {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.div.extend(elements);
    }
}

impl InteractiveElement for LiquidGlass {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.div.interactivity()
    }
}

impl Element for LiquidGlass {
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
        let corner_radius = self.corner_radius_for(bounds.size, window.rem_size());
        let frame = GlassFrame {
            id: id.map(GlobalElementId::path_hash),
            bounds,
            corner_radius,
        };
        let mut look = self.look.get();
        look.frame = Some(frame);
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

struct GlassLayer(Rc<Cell<GlassLook>>);

impl Element for GlassLayer {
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
            window.paint_liquid_glass(PaintLiquidGlass {
                id: frame.id,
                bounds: frame.bounds,
                corner_radius: frame.corner_radius,
                tint: look.tint,
                style: look.style,
                group_id: look.group_id,
                alpha: look.alpha.unwrap_or(1.),
                fades: look.fades,
                backing: look.backing,
                appearance: look.appearance,
            });
        }
    }
}
