//! The page controls (settings/controls.tsx, ui/primitives): push buttons, pop-ups, checkboxes, switches, spinners,
//! sheets, and icon buttons, with a visible keyboard focus ring, as pages, panels and Settings draw them.

use bay_theme::Theme;
use bay_theme::form::form_colors;
use gpui::{
    AnimationExt, Div, ElementId, InteractiveElement, ParentElement, Rgba, Role, SharedString,
    Stateful, StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};

use crate::{Icon, centered, color, h_gap, h_stack, icon_box, v_stack};

/// A visible keyboard focus outline for page controls outside native Settings forms.
pub fn focus_ring(
    dark: bool,
) -> impl Fn(gpui::Bounds<gpui::Pixels>, &mut gpui::Window, &mut gpui::App) + 'static {
    move |bounds, window, _| {
        let mut ring = gpui::outline(
            bounds.dilate(gpui::px(3.)),
            gpui::rgba(if dark { 0x8ab4ffff } else { 0x005fccff }),
            gpui::BorderStyle::Solid,
        );
        ring.border_widths = gpui::px(2.).into();
        ring.corner_radii = gpui::px(5.).into();
        window.paint_quad(ring);
    }
}

fn focusable_control(el: Stateful<Div>, role: Role, dark: bool) -> Stateful<Div> {
    el.role(role)
        .focusable()
        .tab_stop(true)
        .keyboard_click_on_key_down()
        .on_focus_visible_paint(focus_ring(dark))
}

fn toggled(on: bool) -> gpui::Toggled {
    if on {
        gpui::Toggled::True
    } else {
        gpui::Toggled::False
    }
}

/// A push button (settings/controls.tsx Button): plain, or the accent's for the primary action.
pub fn button(
    id: impl Into<ElementId>,
    title: &str,
    primary: bool,
    theme: &Theme,
) -> Stateful<Div> {
    button_frame(id, primary, theme)
        .aria_label(SharedString::from(title.to_owned()))
        .child(SharedString::from(title.to_owned()))
}

/// A push button's box, fills and type, without its title.
fn button_frame(id: impl Into<ElementId>, primary: bool, theme: &Theme) -> Stateful<Div> {
    let form = form_colors(theme.dark);
    let (bg, hover, pressed, text) = if primary {
        (
            color(form.accent),
            color(form.accent),
            color("#0060D0"),
            gpui::white().into(),
        )
    } else {
        (
            color(form.control),
            color(form.control_hover),
            color(form.control_pressed),
            color(&theme.text_primary),
        )
    };
    focusable_control(
        centered()
            .id(id.into())
            .flex_none()
            .h(px(22.))
            .px(px(10.))
            .gap(px(5.))
            .rounded(px(5.5))
            .bg(bg)
            .when(!primary, |d| {
                d.border(px(1.)).border_color(color(form.control_border))
            })
            .hover(move |d| d.bg(hover))
            .active(move |d| d.bg(pressed))
            .text_size(px(13.))
            .text_color(text),
        Role::Button,
        theme.dark,
    )
}

/// A push button with a symbol before its title (Button's `icon`).
pub fn icon_text_button(
    id: impl Into<ElementId>,
    title: &str,
    icon: &str,
    theme: &Theme,
) -> Stateful<Div> {
    button_frame(id, false, theme)
        .child(icon_box(icon, 11., 13., color(&theme.text_primary)))
        .child(SharedString::from(title.to_owned()))
}

/// A small square button with a symbol (ui/primitives IconButton): the toolbar's hover and pressed fills.
pub fn icon_button(
    id: impl Into<SharedString>,
    icon: &str,
    size: f32,
    boxed: f32,
    radius: f32,
    tooltip: &'static str,
    theme: &Theme,
) -> Stateful<Div> {
    let (hover, pressed) = (color(&theme.toolbar_hover), color(&theme.toolbar_pressed));
    focusable_control(
        centered()
            .id(id.into())
            .tooltip(crate::tooltip(tooltip))
            .flex_none()
            .size(px(boxed))
            .rounded(px(radius))
            .hover(move |d| d.bg(hover))
            .active(move |d| d.bg(pressed))
            .aria_label(tooltip)
            .child(Icon::new(icon).size(size).color(color(&theme.icon))),
        Role::Button,
        theme.dark,
    )
}

/// A pop-up button (settings/controls.tsx PopUp): the chosen option's title and the accent's chevrons. The caller
/// shows the options' menu on a click.
pub fn pop_up(
    id: impl Into<ElementId>,
    title: &str,
    min_width: f32,
    theme: &Theme,
) -> Stateful<Div> {
    let form = form_colors(theme.dark);
    let label = if title.is_empty() {
        "Choose an option"
    } else {
        title
    };
    focusable_control(
        h_gap(6.)
            .id(id.into())
            .min_w(px(min_width))
            .h(px(22.))
            .pl(px(9.))
            .pr(px(4.))
            .rounded(px(5.5))
            .bg(color(form.control))
            .hover(|d| d.bg(color(form.control_hover)))
            .active(|d| d.bg(color(form.control_pressed)))
            .border(px(1.))
            .border_color(color(form.control_border))
            .aria_label(SharedString::from(label.to_owned()))
            .aria_value(SharedString::from(title.to_owned()))
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_size(px(13.))
                    .text_color(color(&theme.text_primary))
                    .child(SharedString::from(title.to_owned())),
            )
            .child(
                centered()
                    .size(px(16.))
                    .rounded(px(4.))
                    .bg(color(form.accent))
                    .child(
                        Icon::new("chevron.up.chevron.down")
                            .size(8.)
                            .weight(700)
                            .color(gpui::white().into()),
                    ),
            ),
        Role::Button,
        theme.dark,
    )
}

/// A checkbox (settings/controls.tsx Checkbox).
pub fn checkbox(id: impl Into<ElementId>, on: bool, theme: &Theme) -> Stateful<Div> {
    focusable_control(checkbox_mark(id, on, theme), Role::CheckBox, theme.dark)
        .aria_toggled(toggled(on))
}

/// The check's drawing when a labelled parent row owns its accessibility and input.
pub fn checkbox_mark(id: impl Into<ElementId>, on: bool, theme: &Theme) -> Stateful<Div> {
    let form = form_colors(theme.dark);
    centered()
        .id(id.into())
        .size(px(14.))
        .rounded(px(3.5))
        .when(on, |d| {
            d.bg(color(form.accent)).child(
                Icon::new("checkmark")
                    .size(9.)
                    .weight(700)
                    .color(gpui::white().into()),
            )
        })
        .when(!on, |d| {
            d.border(px(1.))
                .border_color(color(form.control_border))
                .bg(color(form.control))
        })
}

/// Animated switch face shared by form `toggle` (32×18) and `popover::toggle` (30×17).
#[derive(gpui::IntoElement)]
pub(crate) struct ToggleFace {
    pub key: SharedString,
    pub on: bool,
    pub off_color: Rgba,
    pub on_color: Rgba,
    pub knob: f32,
    pub travel: f32,
    pub knob_border: bool,
}

impl gpui::RenderOnce for ToggleFace {
    fn render(self, window: &mut gpui::Window, cx: &mut gpui::App) -> impl gpui::IntoElement {
        use bay_runtime::overlay_motion::{Curve, Presence};
        let reduced = cx.reduce_motion();
        let motion = window.use_keyed_state(self.key, cx, |_, _| Presence::at_rest(self.on));
        let now = crate::clock::now();
        let (progress, moving) = motion.update(cx, |motion, _| {
            if reduced {
                *motion = Presence::at_rest(self.on);
            } else {
                motion.set(self.on, 0.150, Curve::OutQuad, now);
            }
            (motion.value(now, reduced), motion.moving(now, reduced))
        });
        if moving {
            window.request_animation_frame();
        }
        let (off, on) = (self.off_color, self.on_color);
        let channel = |from: f32, to: f32| {
            ((from.powf(2.2) + (to.powf(2.2) - from.powf(2.2)) * progress)
                .max(0.)
                .powf(1. / 2.2)
                * 255.)
                .round()
                / 255.
        };
        let fill = Rgba {
            r: channel(off.r, on.r),
            g: channel(off.g, on.g),
            b: channel(off.b, on.b),
            a: off.a + (on.a - off.a) * progress,
        };
        div().size_full().p(px(1.5)).rounded(px(9.)).bg(fill).child(
            div()
                .ml(px(self.travel * progress))
                .size(px(self.knob))
                .rounded(px(self.knob / 2.))
                .bg(gpui::white())
                .when(self.knob_border, |d| {
                    d.border(px(0.5)).border_color(color("rgba(0,0,0,0.12)"))
                }),
        )
    }
}

/// A form switch (settings/controls.tsx Toggle: 32×18): fades from `switch_off` to `accent` with a sliding knob.
pub fn toggle(id: impl Into<ElementId>, on: bool, disabled: bool, theme: &Theme) -> Stateful<Div> {
    let form = form_colors(theme.dark);
    let id = id.into();
    let base = div()
        .id(id.clone())
        .flex_none()
        .w(px(32.))
        .h(px(18.))
        .rounded(px(9.))
        .role(Role::Switch)
        .aria_disabled(disabled)
        .aria_toggled(toggled(on))
        .when(disabled, |d| d.opacity(0.45))
        .when(!disabled, |d| {
            d.focusable()
                .tab_stop(true)
                .keyboard_click_on_key_down()
                .on_focus_visible_paint(focus_ring(theme.dark))
        });
    base.child(ToggleFace {
        key: SharedString::from(format!("{id}-face")),
        on,
        off_color: color(form.switch_off),
        on_color: color(form.accent),
        knob: 15.,
        travel: 14.,
        knob_border: true,
    })
}

/// Standard text input frame shared by forms and bookmark dialogs.
pub fn field_box(
    theme: &Theme,
    field: &gpui::Entity<crate::text_input::TextInput>,
    width: Option<f32>,
) -> Div {
    use bay_theme::form::{FIELD_HEIGHT, FIELD_PADDING, FIELD_RADIUS};
    let form = form_colors(theme.dark);
    h_stack()
        .relative()
        .when_some(width, |d, w| d.w(px(w)).flex_none())
        .when(width.is_none(), |d| d.w_full())
        .h(px(FIELD_HEIGHT))
        .px(px(FIELD_PADDING))
        .rounded(px(FIELD_RADIUS))
        .bg(color(form.field))
        .border(px(1.))
        .border_color(color(form.field_border))
        .text_size(px(13.))
        .child(div().flex_1().min_w_0().child(field.clone()))
}

/// Eight-dot circular activity indicator, each dot brightening in turn (ImportWindow's spinner).
pub fn spinner(theme: &Theme, size: f32) -> Div {
    let tint = color(&theme.text_secondary);
    let dot = (size / 5.).max(2.);
    let radius = (size - dot) / 2.;
    div()
        .relative()
        .size(px(size))
        .flex_none()
        .children((0..8).map(move |i| {
            let angle = i as f32 / 8. * std::f32::consts::TAU;
            div()
                .absolute()
                .left(px(radius + radius * angle.sin()))
                .top(px(radius - radius * angle.cos()))
                .size(px(dot))
                .rounded(px(dot / 2.))
                .bg(tint)
                .with_animation(
                    ("spinner-dot", i as usize),
                    gpui::Animation::new(std::time::Duration::from_millis(800)).repeat(),
                    move |d, t| {
                        let behind = (t - i as f32 / 8.).rem_euclid(1.);
                        d.opacity(0.25 + 0.75 * (1. - behind))
                    },
                )
        }))
}

/// Shadow under a modal sheet card (radius 30, 12 pt down, at the theme's panel shadow opacity).
pub fn sheet_shadow(theme: &Theme) -> Vec<gpui::BoxShadow> {
    vec![gpui::BoxShadow {
        color: gpui::hsla(0., 0., 0., theme.panel_shadow_opacity as f32),
        offset: gpui::point(px(0.), px(12.)),
        blur_radius: px(30.),
        spread_radius: px(0.),
        inset: false,
    }]
}

/// Full-window dimmed scrim behind a modal sheet; attach `.on_click(...)` to dismiss.
pub fn sheet_backdrop(id: impl Into<ElementId>, theme: &Theme) -> Stateful<Div> {
    div()
        .id(id.into())
        .absolute()
        .inset_0()
        .bg(color(if theme.dark {
            "rgba(0,0,0,0.35)"
        } else {
            "rgba(0,0,0,0.15)"
        }))
}

/// Rounded modal sheet surface (`width` wide, 20 pt padding, theme panel fill & shadow); clicks inside stop propagating.
pub fn sheet_card(id: impl Into<ElementId>, width: f32, theme: &Theme) -> Stateful<Div> {
    v_stack()
        .id(id.into())
        .relative()
        .w(px(width))
        .max_h(gpui::relative(0.9))
        .p(px(20.))
        .rounded(px(14.))
        .bg(color(&theme.panel))
        .border(px(0.5))
        .border_color(color(&theme.panel_border))
        .shadow(sheet_shadow(theme))
        .on_click(|_, _, cx| cx.stop_propagation())
}

/// A plugin or extension action beside the address field.
pub fn toolbar_button(id: SharedString, theme: &Theme, open: bool) -> Stateful<Div> {
    centered()
        .id(id)
        .relative()
        .size(px(bay_runtime::extensions::EXTENSION_BUTTON))
        .rounded(px(7.))
        .role(Role::Button)
        .when(open, |b| b.bg(color(&theme.toolbar_pressed)))
        .hover(|b| b.bg(color(&theme.toolbar_hover)))
        .active(|b| b.bg(color(&theme.toolbar_pressed)))
}

/// An icon action in a plugin or extension side panel header.
pub fn panel_header_button(
    id: &'static str,
    symbol: &str,
    size: f32,
    weight: u16,
    theme: &Theme,
) -> Stateful<Div> {
    centered()
        .id(id)
        .flex_none()
        .size(px(30.))
        .rounded(px(7.))
        .role(Role::Button)
        .hover(|b| b.bg(color(&theme.toolbar_hover)))
        .active(|b| b.bg(color(&theme.toolbar_pressed)))
        .child(
            Icon::new(symbol)
                .size(size)
                .weight(weight)
                .color(color(&theme.icon)),
        )
}
