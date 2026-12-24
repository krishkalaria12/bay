//! The page controls (settings/controls.tsx, ui/primitives): push buttons, pop-ups, checkboxes and icon buttons, with a
//! visible keyboard focus ring, as pages, panels and Settings draw them.

use bay_theme::Theme;
use bay_theme::form::form_colors;
use gpui::{
    Div, InteractiveElement, ParentElement, SharedString, Stateful, StatefulInteractiveElement,
    Styled, div, prelude::FluentBuilder, px,
};

use crate::{Icon, color};

/// The outline a control wears while the keyboard is on it, in the window that has the keyboard.
pub fn focus_ring(
    dark: bool,
) -> impl Fn(gpui::Bounds<gpui::Pixels>, &mut gpui::Window, &mut gpui::App) + 'static {
    move |bounds, window, _| {
        if !window.is_window_active() {
            return;
        }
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

/// A push button (settings/controls.tsx Button): plain, or the accent's for the primary action.
pub fn button(
    id: impl Into<gpui::ElementId>,
    title: &str,
    primary: bool,
    theme: &Theme,
) -> Stateful<Div> {
    button_frame(id, primary, theme)
        .aria_label(SharedString::from(title.to_owned()))
        .child(SharedString::from(title.to_owned()))
}

/// A push button's box, fills and type, without its title.
fn button_frame(id: impl Into<gpui::ElementId>, primary: bool, theme: &Theme) -> Stateful<Div> {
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
    div()
        .id(id.into())
        .flex_none()
        .h(px(22.))
        .px(px(10.))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(5.))
        .rounded(px(5.5))
        .bg(bg)
        .when(!primary, |d| {
            d.border(px(1.)).border_color(color(form.control_border))
        })
        .hover(move |d| d.bg(hover))
        .active(move |d| d.bg(pressed))
        .text_size(px(13.))
        .text_color(text)
        .role(gpui::Role::Button)
        .focusable()
        .tab_stop(true)
        .keyboard_click_on_key_down()
        .on_focus_visible_paint(focus_ring(theme.dark))
}

/// A push button with a symbol before its title (Button's `icon`).
pub fn icon_text_button(
    id: impl Into<gpui::ElementId>,
    title: &str,
    icon: &str,
    theme: &Theme,
) -> Stateful<Div> {
    let ink = color(&theme.text_primary);
    button_frame(id, false, theme)
        .child(
            div()
                .size(px(13.))
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(icon).size(11.).color(ink)),
        )
        .child(SharedString::from(title.to_owned()))
}

/// A small square button with a symbol (ui/primitives IconButton): the toolbar's hover and pressed fills.
pub fn icon_button(
    id: impl Into<SharedString>,
    icon: &str,
    size: f32,
    boxed: f32,
    radius: f32,
    tooltip: impl Into<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    let tooltip = tooltip.into();
    let (hover, pressed) = (color(&theme.toolbar_hover), color(&theme.toolbar_pressed));
    div()
        .id(id.into())
        .tooltip(crate::tooltip(tooltip.clone()))
        .flex_none()
        .size(px(boxed))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(radius))
        .hover(move |d| d.bg(hover))
        .active(move |d| d.bg(pressed))
        .role(gpui::Role::Button)
        .focusable()
        .tab_stop(true)
        .keyboard_click_on_key_down()
        .on_focus_visible_paint(focus_ring(theme.dark))
        .aria_label(tooltip)
        .child(Icon::new(icon).size(size).color(color(&theme.icon)))
}

/// A pop-up button (settings/controls.tsx PopUp): the chosen option's title and the accent's chevrons. The caller
/// shows the options' menu on a click.
pub fn pop_up(
    id: impl Into<gpui::ElementId>,
    title: &str,
    min_width: f32,
    theme: &Theme,
) -> Stateful<Div> {
    let form = form_colors(theme.dark);
    div()
        .id(id.into())
        .min_w(px(min_width))
        .h(px(22.))
        .pl(px(9.))
        .pr(px(4.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(px(5.5))
        .bg(color(form.control))
        .hover(|d| d.bg(color(form.control_hover)))
        .active(|d| d.bg(color(form.control_pressed)))
        .border(px(1.))
        .border_color(color(form.control_border))
        .role(gpui::Role::Button)
        .aria_label(SharedString::from(
            if title.is_empty() {
                "Choose an option"
            } else {
                title
            }
            .to_owned(),
        ))
        .aria_value(SharedString::from(title.to_owned()))
        .focusable()
        .tab_stop(true)
        .keyboard_click_on_key_down()
        .on_focus_visible_paint(focus_ring(theme.dark))
        .child(
            div()
                .flex_1()
                .truncate()
                .text_size(px(13.))
                .text_color(color(&theme.text_primary))
                .child(SharedString::from(title.to_owned())),
        )
        .child(
            div()
                .size(px(16.))
                .rounded(px(4.))
                .bg(color(form.accent))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new("chevron.up.chevron.down")
                        .size(8.)
                        .weight(700)
                        .color(gpui::white().into()),
                ),
        )
}

/// A checkbox (settings/controls.tsx Checkbox).
pub fn checkbox(id: impl Into<gpui::ElementId>, on: bool, theme: &Theme) -> Stateful<Div> {
    checkbox_mark(id, on, theme)
        .role(gpui::Role::CheckBox)
        .aria_toggled(if on {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        })
        .focusable()
        .tab_stop(true)
        .keyboard_click_on_key_down()
        .on_focus_visible_paint(focus_ring(theme.dark))
}

/// The check's drawing when a labelled parent row owns its accessibility and input.
pub fn checkbox_mark(id: impl Into<gpui::ElementId>, on: bool, theme: &Theme) -> Stateful<Div> {
    let form = form_colors(theme.dark);
    div()
        .id(id.into())
        .size(px(14.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.5))
        .when(on, |d| d.bg(color(form.accent)))
        .when(!on, |d| {
            d.border(px(1.))
                .border_color(color(form.control_border))
                .bg(color(form.control))
        })
        .when(on, |d| {
            d.child(
                Icon::new("checkmark")
                    .size(9.)
                    .weight(700)
                    .color(gpui::white().into()),
            )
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
    div()
        .relative()
        .when_some(width, |d, w| d.w(px(w)).flex_none())
        .when(width.is_none(), |d| d.w_full())
        .h(px(FIELD_HEIGHT))
        .px(px(FIELD_PADDING))
        .flex()
        .items_center()
        .rounded(px(FIELD_RADIUS))
        .bg(color(form.field))
        .border(px(1.))
        .border_color(color(form.field_border))
        .text_size(px(13.))
        .child(div().flex_1().min_w_0().child(field.clone()))
}

/// A plugin or extension action beside the address field.
pub fn toolbar_button(id: SharedString, theme: &Theme, open: bool) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .size(px(bay_runtime::extensions::EXTENSION_BUTTON))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7.))
        .role(gpui::Role::Button)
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
    div()
        .id(id)
        .flex_none()
        .size(px(30.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7.))
        .role(gpui::Role::Button)
        .hover(|b| b.bg(color(&theme.toolbar_hover)))
        .active(|b| b.bg(color(&theme.toolbar_pressed)))
        .child(
            Icon::new(symbol)
                .size(size)
                .weight(weight)
                .color(color(&theme.icon)),
        )
}
