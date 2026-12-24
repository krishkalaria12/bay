//! What floats: dialogs, sheets, popovers, palettes and toasts. The theme decides what each is made of
//! (bay_theme::surface); this draws it: a shadow outside its edge, one backing, what's on it, and the edge.

use std::cell::Cell;

use bay_theme::Theme;
use bay_theme::design::{Depth, Roles};
use bay_theme::surface::{GlassState, SurfaceLook, SurfaceRole};
use gpui::{
    AnyElement, App, BackdropAppearance, Bounds, BoxShadow, Corners, Element, ElementId,
    GlobalElementId, InspectorElementId, InteractiveElement, IntoElement, LayoutId, ParentElement,
    Pixels, RenderOnce, Styled, Window, canvas, div, liquid_glass, px,
};

use super::ink;

/// How far down the light on a control's top reaches, in points.
const SHINE: f32 = 1.;

thread_local! {
    static REDUCE_TRANSPARENCY: Cell<bool> = const { Cell::new(false) };
    /// Whether what's being drawn is on glass.
    static ON_GLASS: Cell<bool> = const { Cell::new(false) };
}

/// Reduce Transparency, as the system last had it (bay_platform::a11y).
pub fn set_reduce_transparency(reduce: bool) {
    REDUCE_TRANSPARENCY.set(reduce);
}

pub fn reduce_transparency() -> bool {
    REDUCE_TRANSPARENCY.get()
}

/// How the Glass setting turns out in this window.
pub fn glass_state(theme: &Theme, window: &Window) -> GlassState {
    theme.glass_state(window.composites_liquid_glass(), reduce_transparency())
}

/// Whether this window has glass in it: it's chosen, nothing asks for solid colours, and the system has the materials.
pub fn see_through(theme: &Theme, window: &Window) -> bool {
    theme.glass && !theme.contrast && !reduce_transparency() && window.composites_visual_effects()
}

/// Whether the window's frame shows the desktop through it. A full-screen window has no desktop behind it.
pub fn frame_on_glass(theme: &Theme, window: &Window) -> bool {
    see_through(theme, window) && !window.is_fullscreen()
}

/// What a surface is made of in this window, and the colours of what goes on it.
pub fn surface_look(role: SurfaceRole, theme: &Theme, window: &Window) -> SurfaceLook {
    theme.surface(role, glass_state(theme, window))
}

/// How far a surface is open, from 0 to 1, or `None` while it's closed: it opens and closes in its role's time, turning
/// back from where it is. Ask on every frame, open or not.
pub fn surface_presence(
    key: impl Into<ElementId>,
    role: SurfaceRole,
    open: bool,
    window: &mut Window,
    cx: &mut App,
) -> Option<f32> {
    let shown = super::progress_from(key, false, open, role.motion(), window, cx);
    (open || shown > 0.).then_some(shown)
}

/// A depth's shadow.
pub fn shadow(depth: Depth, dark: bool) -> Vec<BoxShadow> {
    vec![box_shadow(depth.shadow(dark))]
}

pub(crate) fn box_shadow(s: bay_theme::design::Shadow) -> BoxShadow {
    BoxShadow {
        color: gpui::hsla(0., 0., 0., s.alpha),
        offset: gpui::point(px(0.), px(s.down)),
        blur_radius: px(s.blur),
        spread_radius: px(0.),
        inset: false,
    }
}

/// The light along the top of a control on the glass frame, and none on a solid one.
pub fn shine(roles: &Roles) -> Vec<BoxShadow> {
    let light = |color| BoxShadow {
        color: ink(color).into(),
        offset: gpui::point(px(0.), px(SHINE)),
        blur_radius: px(0.),
        spread_radius: px(0.),
        inset: true,
    };
    roles.shine.map(light).into_iter().collect()
}

/// The shine and, in light, the small shadow of what's raised from the glass frame: the shown tab. In dark its fill is
/// a wash, which a shadow under it would dull.
pub fn raised(roles: &Roles) -> Vec<BoxShadow> {
    let mut lit = shine(roles);
    if roles.shine.is_some() && !roles.dark {
        lit.push(box_shadow(Depth::Knob.shadow(false)));
    }
    lit
}

/// Shadows round a shape with corners of `radius`, and none inside it, where glass would show them.
pub(crate) fn outside_shadows(radius: Pixels, shadows: Vec<BoxShadow>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            window.paint_outside_shadows(bounds, Corners::all(radius), &shadows);
        },
    )
    .absolute()
    .inset_0()
}

/// A floating surface round its children. It adds no padding.
#[derive(IntoElement)]
pub struct Surface {
    id: ElementId,
    look: SurfaceLook,
    shown: f32,
    behind: Option<bay_theme::Rgba>,
    children: Vec<AnyElement>,
}

impl Surface {
    /// `id` names the surface for as long as it's up, so another opening can't take its glass.
    pub fn new(id: impl Into<ElementId>, look: &SurfaceLook) -> Self {
        Self {
            id: id.into(),
            look: *look,
            shown: 1.,
            behind: None,
            children: Vec::new(),
        }
    }

    /// How far it's open, from 0 to 1 (`surface_presence`). It and all that's on it fade as one
    /// picture, and glass stays glass.
    pub fn shown(mut self, shown: f32) -> Self {
        self.shown = shown;
        self
    }

    /// The colour of the page the app draws itself behind the surface, which its glass can't see. Web pages it can.
    pub fn behind(mut self, color: bay_theme::Rgba) -> Self {
        self.behind = Some(color);
        self
    }
}

impl ParentElement for Surface {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Surface {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let look = if ON_GLASS.get() {
            self.look.solid()
        } else {
            self.look
        };
        let r = look.roles;
        let radius = px(look.role.corner());
        let shadows: Vec<BoxShadow> = look.shadows().into_iter().map(box_shadow).collect();
        let edge = if r.contrast {
            px(1.)
        } else {
            px(1. / window.scale_factor())
        };
        // Where the surface is held to a height, what's on it shrinks to it, so a list in it can scroll.
        let content = div()
            .flex()
            .flex_col()
            .min_h_0()
            .rounded(radius)
            .border(edge)
            .border_color(ink(r.panel_edge));
        let body = if let Some(tint) = look.tint {
            let mut glass = liquid_glass()
                .fades()
                .tint(ink(tint))
                .appearance(if r.dark {
                    BackdropAppearance::Dark
                } else {
                    BackdropAppearance::Light
                })
                .rounded(radius);
            if let Some(behind) = self.behind {
                glass = glass.backing(ink(behind));
            }
            glass
                .id("glass")
                .child(content.child(OnGlass(div().children(self.children).into_any_element())))
                .into_any_element()
        } else {
            content
                .bg(ink(r.panel))
                .children(self.children)
                .into_any_element()
        };
        div()
            .id(self.id)
            .occlude()
            .relative()
            .flex()
            .flex_col()
            .min_h_0()
            .group_opacity(self.shown)
            .child(outside_shadows(radius, shadows))
            .child(body)
    }
}

/// What's on a glass surface: a surface in there is solid, since glass can't sit on glass.
struct OnGlass(AnyElement);

impl OnGlass {
    fn mark<T>(draw: impl FnOnce() -> T) -> T {
        let before = ON_GLASS.replace(true);
        let drawn = draw();
        ON_GLASS.set(before);
        drawn
    }
}

impl Element for OnGlass {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (Self::mark(|| self.0.request_layout(window, cx)), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        // A view that kept its layout draws its elements here.
        Self::mark(|| self.0.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.0.paint(window, cx);
    }
}
