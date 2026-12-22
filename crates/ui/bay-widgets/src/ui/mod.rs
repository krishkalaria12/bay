//! The desktop app's shared controls: every button, switch, field, row and frame a screen needs, drawn with the design
//! values (bay_theme::design). A screen picks a control and says what it's for; it gives no sizes or colours of its
//! own. A control that's disabled does nothing: no hover, no click, no keyboard stop.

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
mod mark;

pub use button::{Button, ButtonKind, ButtonSize, IconButton, IconButtonSize, Select};
pub use mark::{Spinner, key_hint, letter_tile};

use bay_theme::design::{Depth, Roles, TextRole};
use gpui::{App, BoxShadow, Div, FontWeight, SharedString, Styled, Window, div, px};

/// A design colour as GPUI's.
#[inline]
pub(crate) fn ink(c: bay_theme::Rgba) -> gpui::Rgba {
    gpui::Rgba {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

/// Sets an element's text to a role's size, line and weight.
pub fn typed<E: Styled>(element: E, role: TextRole) -> E {
    element
        .text_size(px(role.size()))
        .line_height(px(role.line()))
        .font_weight(FontWeight(f32::from(role.weight())))
}

/// Text in a role and colour.
pub fn text(role: TextRole, color: bay_theme::Rgba, words: impl Into<SharedString>) -> Div {
    use gpui::ParentElement;
    typed(div(), role)
        .text_color(ink(color))
        .child(words.into())
}

/// A depth's shadow.
pub fn shadow(depth: Depth, dark: bool) -> Vec<BoxShadow> {
    let s = depth.shadow(dark);
    vec![BoxShadow {
        color: gpui::hsla(0., 0., 0., s.alpha),
        offset: gpui::point(px(0.), px(s.down)),
        blur_radius: px(s.blur),
        spread_radius: px(0.),
        inset: false,
    }]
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

/// How faint a control that's off is.
pub(crate) const DISABLED: f32 = 0.4;

pub(crate) type Click = Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut App)>;

/// The corner of a round control `size` across.
pub(crate) const fn round(size: f32) -> f32 {
    size / 2.
}
