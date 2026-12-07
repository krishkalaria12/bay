//! Form pieces the later panes share (settings/controls.tsx): a row with any description and several controls, a
//! section header with an action, small icon buttons, buttons that can be off, pop-ups of options made at run time,
//! labelled text fields and the sheet a pane's editor opens in.

use bay_theme::Theme;
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::{Icon, MenuItem, color};
use gpui::{
    AnyElement, App, AppContext, Context, Div, Entity, InteractiveElement, IntoElement,
    ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled, div,
    prelude::FluentBuilder, px,
};

use crate::settings::SettingsWindow;
use crate::settings::controls::{ButtonKind, button};

/// The orange a clash is written in (#FF9F0A).
pub const WARNING: &str = "#FF9F0A";

/// A row (Row) whose description is any element, with its controls side by side.
pub fn rich_row(
    theme: &Theme,
    title: impl IntoElement,
    description: Option<AnyElement>,
    controls: Vec<AnyElement>,
) -> AnyElement {
    div()
        .min_h(px(40.))
        .px(px(12.))
        .py(px(9.))
        .flex()
        .items_center()
        .gap(px(12.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(color(&theme.text_primary))
                        .child(title),
                )
                .children(description),
        )
        .when(!controls.is_empty(), |d| {
            d.child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .children(controls),
            )
        })
        .into_any_element()
}

/// A description line under a row's title, in `ink` (the theme's secondary when None).
pub fn description(theme: &Theme, text: impl Into<SharedString>, ink: Option<&str>) -> AnyElement {
    div()
        .mt(px(2.))
        .text_size(px(11.5))
        .line_height(px(15.))
        .text_color(color(ink.unwrap_or(&theme.text_secondary)))
        .child(text.into())
        .into_any_element()
}

/// A section header with its action on the right (SectionHeader's `action`).
pub fn header_with_action(
    theme: &Theme,
    title: &str,
    text: Option<&str>,
    action: Vec<AnyElement>,
) -> AnyElement {
    crate::settings::controls::section_header_action(
        theme,
        title,
        text.map(|text| SharedString::from(text.to_owned()).into_any_element()),
        Some(div().flex().gap(px(6.)).children(action).into_any_element()),
    )
}

/// A push button that may be off: dimmed, and its clicks not heard.
pub fn push_button(
    id: impl Into<gpui::ElementId>,
    title: &str,
    primary: bool,
    disabled: bool,
    theme: &Theme,
    pressed: impl Fn(&mut gpui::Window, &mut App) + 'static,
) -> AnyElement {
    let kind = if primary {
        ButtonKind::Primary
    } else {
        ButtonKind::Default
    };
    button(id, title, kind, None, !disabled, theme)
        .when(!disabled, |d| {
            d.on_click(move |_, window, cx| pressed(window, cx))
        })
        .into_any_element()
}

/// A destructive push button (Button kind="destructive").
pub fn destructive_button(
    id: impl Into<gpui::ElementId>,
    title: &str,
    theme: &Theme,
    pressed: impl Fn(&mut gpui::Window, &mut App) + 'static,
) -> AnyElement {
    button(id, title, ButtonKind::Destructive, None, true, theme)
        .on_click(move |_, window, cx| pressed(window, cx))
        .into_any_element()
}

/// A small square button with a symbol (IconButton), with its tooltip; dimmed and deaf when off.
pub fn icon_button(
    id: impl Into<SharedString>,
    icon: &str,
    tip: &str,
    disabled: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let hover = color(&theme.toolbar_hover);
    let pressed = color(&theme.toolbar_pressed);
    div()
        .id(id.into())
        .flex_none()
        .size(px(24.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .when(!disabled, |d| {
            d.focusable()
                .tab_stop(true)
                .keyboard_click_on_key_down()
                .on_focus_visible_paint(crate::settings::focus_ring::painter(theme.dark))
                .hover(move |d| d.bg(hover))
                .active(move |d| d.bg(pressed))
        })
        .role(gpui::Role::Button)
        .aria_label(SharedString::from(tip.to_owned()))
        .aria_disabled(disabled)
        .tooltip(bay_widgets::tooltip(tip.to_owned()))
        .child(Icon::new(icon).size(11.).color(color(if disabled {
            &theme.icon_disabled
        } else {
            &theme.icon
        })))
}

/// An option of a pop-up made at run time: (value, title), or a line between options.
pub enum Choice {
    Option(String, String),
    Separator,
}

/// A pop-up (PopUp) of `options`, `current` chosen; `chosen` hears a different one. Dimmed and deaf when off.
pub fn pop_up(
    id: impl Into<SharedString>,
    options: Vec<Choice>,
    current: &str,
    min_width: f32,
    disabled: bool,
    theme: &Theme,
    chosen: impl Fn(&str, &mut App) + 'static,
) -> AnyElement {
    pop_up_control(id, options, current, min_width, disabled, theme, chosen).into_any_element()
}

/// A pop-up kept as a styled element for a sheet's stretch constraint.
pub fn pop_up_control(
    id: impl Into<SharedString>,
    options: Vec<Choice>,
    current: &str,
    min_width: f32,
    disabled: bool,
    theme: &Theme,
    chosen: impl Fn(&str, &mut App) + 'static,
) -> Stateful<Div> {
    let chosen = std::rc::Rc::new(chosen);
    let shown = options
        .iter()
        .find_map(|c| match c {
            Choice::Option(v, t) if v == current => Some(t.clone()),
            _ => None,
        })
        .unwrap_or_default();
    let current = current.to_owned();
    crate::settings::controls::pop_up_enabled(id.into(), &shown, min_width, !disabled, theme)
        .when(disabled, |d| d.opacity(0.45))
        .when(!disabled, |d| {
            d.on_click(move |_, window, cx| {
                let items: Vec<MenuItem> = options
                    .iter()
                    .map(|c| match c {
                        Choice::Option(v, t) => {
                            MenuItem::action(v.clone(), t.clone()).checked(*v == current)
                        }
                        Choice::Separator => MenuItem::separator(),
                    })
                    .collect();
                let (chosen, current) = (chosen.clone(), current.clone());
                crate::platform::menus::show(window, items, cx, move |answer, cx| {
                    if let Ok(Some(choice)) = answer
                        && choice != current
                    {
                        chosen(&choice, cx);
                    }
                });
            })
        })
}

/// A text field the settings window redraws on as it's typed in, holding `value`.
pub fn text_field(
    placeholder: &'static str,
    value: &str,
    cx: &mut Context<SettingsWindow>,
) -> Entity<TextInput> {
    let value = value.to_owned();
    let field = cx.new(|cx| {
        let mut f = TextInput::new(placeholder, cx);
        f.set_text_size(13., cx);
        f.set_text(value, cx);
        f.move_to_end(cx);
        f
    });
    crate::settings::controls::remember_field(&field);
    cx.subscribe(&field, |_, _, _: &TextChanged, cx| cx.notify())
        .detach();
    field
}

/// A field's box (TextField), the field in it.
pub fn field_box(theme: &Theme, field: &Entity<TextInput>) -> AnyElement {
    crate::settings::controls::field_box(theme, field, None)
}

/// A label over a sheet's control, with help under it.
pub fn labelled(theme: &Theme, label: &str, control: AnyElement, help: Option<&str>) -> AnyElement {
    div()
        .mt(px(12.))
        .flex()
        .flex_col()
        .child(
            div()
                .mb(px(5.))
                .text_size(px(11.5))
                .line_height(px(13.))
                .text_color(color(&theme.text_secondary))
                .child(SharedString::from(label.to_owned())),
        )
        .child(control)
        .when_some(help, |d, help| {
            d.child(
                div()
                    .mt(px(5.))
                    .text_size(px(11.5))
                    .line_height(px(16.))
                    .text_color(color(&theme.text_secondary))
                    .child(SharedString::from(help.to_owned())),
            )
        })
        .into_any_element()
}

/// A sheet over the settings (Sheet): its panel `width` wide over a dimmed window; a click outside closes it.
pub fn sheet(
    id: &'static str,
    width: f32,
    theme: &Theme,
    body: Vec<AnyElement>,
    close: impl Fn(&mut SettingsWindow, &mut Context<SettingsWindow>) + 'static,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let panel = div()
        .id(id)
        .relative()
        .child(crate::settings::controls::probe(format!("sheet-{id}")))
        .w(px(width))
        .max_h(gpui::relative(0.9))
        .p(px(20.))
        .flex()
        .flex_col()
        .rounded(px(14.))
        .bg(color(&theme.panel))
        .border(px(0.5))
        .border_color(color(&theme.panel_border))
        .shadow(crate::settings::controls::sheet_shadow(theme))
        .on_click(|_, _, cx| cx.stop_propagation())
        .children(body);
    div()
        .absolute()
        .inset_0()
        .child(
            div()
                .id(SharedString::from(format!("{id}-backdrop")))
                .absolute()
                .inset_0()
                .bg(color(if theme.dark {
                    "rgba(0,0,0,0.35)"
                } else {
                    "rgba(0,0,0,0.15)"
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    close(this, cx);
                    cx.notify();
                })),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(panel),
        )
        .into_any_element()
}

/// A sheet's title line.
pub fn sheet_title(title: impl Into<SharedString>) -> AnyElement {
    div()
        .text_size(px(15.))
        .line_height(px(18.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(title.into())
        .into_any_element()
}

/// A note under a group (the panes' small secondary text).
pub fn note(theme: &Theme, text: impl Into<SharedString>, ink: Option<&str>) -> AnyElement {
    div()
        .mt(px(10.))
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(color(ink.unwrap_or(&theme.text_secondary)))
        .child(text.into())
        .into_any_element()
}
