//! The desktop app's shared controls: every button, switch, field, row and frame a screen needs, drawn with the design
//! values (bay_theme::design). A screen picks a control and says what it's for; it gives no sizes or colours of its
//! own. A control that's disabled does nothing: no hover, no click, no keyboard stop.
//!
//! `bay://design` shows them all in a development build (gallery.rs).

/// What every control that's pressed takes: whether it's off, and what a click does.
macro_rules! press_builders {
    () => {
        pub fn disabled(mut self, disabled: bool) -> Self {
            self.disabled = disabled;
            self
        }

        pub fn on_click(
            mut self,
            click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
        ) -> Self {
            self.click = Some(Box::new(click));
            self
        }
    };
}

mod button;
mod choice;
mod field;
#[cfg(debug_assertions)]
pub mod gallery;
mod list;
mod long_group;
mod look;
mod mark;
mod page;
mod panel;
mod row;
mod surface;

pub use bay_theme::surface::{GlassState, SurfaceLook, SurfaceRole};
pub use button::{Button, ButtonKind, ButtonSize, IconButton, IconButtonSize, Select};
pub use choice::{Check, Checkbox, RadioCard, Segmented, Switch};
pub(crate) use field::selection;
pub use field::{Field, labelled, style_field};
pub use list::{ListRow, Progress, Tab, group_slice};
pub use long_group::{LongRows, long_group, stride};
pub use look::{ColorDot, PictureInks, color_dot, layout_picker, picture_frame};
pub use mark::{Spinner, key_hint, letter_tile};
pub use page::{
    Notice, by_width, column, column_margin, gallery_column, gallery_margin, page_header,
    picked_count,
};
pub use panel::{
    Modal, Popover, Question, Side, Tile, dim, icon_tile, panel_heading, separator, solid_look,
    well,
};
pub use row::{MenuRow, Row, found_tint, group, section_header};
pub use surface::{
    Surface, frame_on_glass, glass_state, raised, reduce_transparency, see_through,
    set_reduce_transparency, shadow, shine, surface_look, surface_presence,
};
pub(crate) use surface::{box_shadow, outside_shadows};

use std::sync::{Arc, LazyLock};

use bay_theme::design::{Roles, TextRole};
use gpui::{App, Div, FontFeatures, FontWeight, SharedString, Styled, Window, div, px};

/// A design colour as GPUI's.
#[inline]
pub fn ink(c: bay_theme::Rgba) -> gpui::Rgba {
    gpui::Rgba {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

/// Sets an element's text to a role's size, line and weight.
pub fn typed<E: Styled>(element: E, role: TextRole) -> E {
    typed_larger(element, role, 0.)
}

/// `typed`, with `step` points added to the size and the line.
pub fn typed_larger<E: Styled>(element: E, role: TextRole, step: f32) -> E {
    element
        .text_size(px(role.size() + step))
        .line_height(px(role.line() + step))
        .font_weight(FontWeight(f32::from(role.weight())))
}

/// Digits as wide as each other, so a number keeps its place as it changes.
pub fn even_digits() -> FontFeatures {
    static DIGITS: LazyLock<FontFeatures> =
        LazyLock::new(|| FontFeatures(Arc::new(vec![("tnum".into(), 1)])));
    DIGITS.clone()
}

/// Text in a role and colour.
pub fn text(role: TextRole, color: bay_theme::Rgba, words: impl Into<SharedString>) -> Div {
    use gpui::ParentElement;
    typed(div(), role)
        .text_color(ink(color))
        .child(words.into())
}

/// How far the focus outline sits from its control, and how thick it is.
const FOCUS_GAP: f32 = 2.;
const FOCUS_WIDTH: f32 = 2.;

/// Where a control's focus outline goes, with the control's corner.
#[derive(Clone, Copy, Debug)]
pub enum Ring {
    /// Round the control, a gap away.
    Around(f32),
    /// Along its inside edge, for what fills a box that would cut the outline off.
    Within(f32),
}

/// The outline a control wears while the keyboard is on it: it follows the control's own corner, in the window that
/// has the keyboard.
pub fn focus_ring(
    ring: Ring,
    roles: &Roles,
) -> impl Fn(gpui::Bounds<gpui::Pixels>, &mut Window, &mut App) + 'static {
    let color = ink(roles.accent);
    move |bounds, window, _| {
        if !window.is_window_active() {
            return;
        }
        let (radius, out) = match ring {
            Ring::Around(radius) => (radius, FOCUS_GAP + FOCUS_WIDTH),
            Ring::Within(radius) => (radius, -FOCUS_GAP),
        };
        let mut outline = gpui::outline(bounds.dilate(px(out)), color, gpui::BorderStyle::Solid);
        outline.border_widths = px(FOCUS_WIDTH).into();
        outline.corner_radii = px((radius + out).max(0.)).into();
        window.paint_quad(outline);
    }
}

/// What every control that can be pressed shares: its role, its keyboard stop and outline, and its click.
pub(crate) fn pressable(
    element: gpui::Stateful<Div>,
    role: gpui::Role,
    label: SharedString,
    ring: Ring,
    disabled: bool,
    roles: &Roles,
    click: Option<Click>,
) -> gpui::Stateful<Div> {
    use gpui::{InteractiveElement, StatefulInteractiveElement, prelude::FluentBuilder};
    let element = element.role(role).aria_label(label).aria_disabled(disabled);
    if disabled {
        return element.opacity(DISABLED);
    }
    element
        .focusable()
        .tab_stop(true)
        .keyboard_click_on_key_down()
        .on_focus_visible_paint(focus_ring(ring, roles))
        .when_some(click, |d, click| {
            d.on_click(move |event, window, cx| click(event, window, cx))
        })
}

/// Makes what has its own picture a button, `radius` its corner: an image, a board.
pub fn picture_button(
    picture: gpui::Stateful<Div>,
    name: impl Into<SharedString>,
    radius: f32,
    roles: &Roles,
    click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<Div> {
    let ring = Ring::Around(radius);
    pressable(
        picture,
        gpui::Role::Button,
        name.into(),
        ring,
        false,
        roles,
        Some(Box::new(click)),
    )
}

/// How faint a control that's off is.
pub(crate) const DISABLED: f32 = 0.4;

/// What a control does, for a screen reader, when its name isn't all of it.
pub(crate) fn explained(
    element: gpui::Stateful<Div>,
    about: Option<SharedString>,
) -> gpui::Stateful<Div> {
    use gpui::{StatefulInteractiveElement, prelude::FluentBuilder};
    element.when_some(about, |d, about| d.aria_description(about))
}

pub(crate) type Click = Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut App)>;

/// How far along a two-state control is, from 0 (off) to 1 (on), easing from where it stands when it's reversed.
/// Drawn on the display's own frames; at once with Reduce Motion.
pub(crate) fn progress(
    key: impl Into<gpui::ElementId>,
    on: bool,
    seconds: f64,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    progress_from(key, on, on, seconds, window, cx)
}

/// `progress` for what stands at `first` when it's first drawn.
pub(crate) fn progress_from(
    key: impl Into<gpui::ElementId>,
    first: bool,
    on: bool,
    seconds: f64,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    use bay_runtime::overlay_motion::{Curve, Presence};
    let reduced = cx.reduce_motion();
    let motion = window.use_keyed_state(key, cx, |_, _| Presence::at_rest(first));
    let now = crate::clock::now();
    let (value, moving) = motion.update(cx, |motion, _| {
        if reduced {
            *motion = Presence::at_rest(on);
        } else {
            motion.set(on, seconds, Curve::OutQuad, now);
        }
        (motion.value(now, reduced), motion.moving(now, reduced))
    });
    if moving {
        window.request_animation_frame();
    }
    value
}

pub(crate) fn blend(from: bay_theme::Rgba, to: bay_theme::Rgba, t: f32) -> gpui::Rgba {
    let mix = |a: f32, b: f32| a + (b - a) * t;
    gpui::Rgba {
        r: mix(from.r, to.r),
        g: mix(from.g, to.g),
        b: mix(from.b, to.b),
        a: mix(from.a, to.a),
    }
}

/// The corner of a round control `size` across.
pub(crate) const fn round(size: f32) -> f32 {
    size / 2.
}
