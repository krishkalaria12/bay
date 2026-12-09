//! Form pieces the panes share beyond the plain rows (settings/controls.tsx): rows with richer descriptions, section
//! headers with actions, buttons and pop-ups that can be off, the space pop-up, text fields and the sheets.

use std::sync::Arc;

use base64::Engine as _;
use bay_theme::Theme;
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, App, AppContext, Context, Div, Entity, Image, ImageFormat, InteractiveElement,
    IntoElement, ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled, div,
    prelude::FluentBuilder, px,
};

use crate::settings::SettingsWindow;
pub use crate::settings::controls::ButtonKind as Kind;
pub use crate::settings::controls::{Choice, pop_up_control};
use crate::settings::controls::{field_box, row};
use crate::settings::focus_ring::Focus;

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

/// A section's title, what it's for, and an action at its end (SectionHeader's `action`).
pub fn header(
    theme: &Theme,
    title: &str,
    description: Option<&str>,
    action: Option<AnyElement>,
) -> AnyElement {
    crate::settings::controls::section_header_action(
        theme,
        title,
        description.map(|text| SharedString::from(text.to_owned()).into_any_element()),
        action,
    )
}

/// A section header with its actions side by side on the right.
pub fn header_with_action(
    theme: &Theme,
    title: &str,
    text: Option<&str>,
    action: Vec<AnyElement>,
) -> AnyElement {
    let action = div().flex().gap(px(6.)).children(action).into_any_element();
    header(theme, title, text, Some(action))
}

/// A push button, primary, destructive or plain; one that's off is dimmed (and its caller leaves it without a click).
pub fn button(
    id: impl Into<gpui::ElementId>,
    title: &str,
    kind: Kind,
    enabled: bool,
    theme: &Theme,
) -> Stateful<Div> {
    crate::settings::controls::button(id, title, kind, None, enabled, theme)
}

/// A push button whose clicks are heard while it's on.
pub fn action(
    id: impl Into<gpui::ElementId>,
    title: &str,
    kind: Kind,
    enabled: bool,
    theme: &Theme,
    click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut App) + 'static,
) -> AnyElement {
    button(id, title, kind, enabled, theme)
        .when(enabled, |b| b.on_click(click))
        .into_any_element()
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
        Kind::Primary
    } else {
        Kind::Default
    };
    button(id, title, kind, !disabled, theme)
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
    button(id, title, Kind::Destructive, true, theme)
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
            d.focus_ring(theme.dark)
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

/// A row that opens something: its hover fill and the chevron at its end (Row's `onPress`).
pub fn pressable_row(
    id: impl Into<gpui::ElementId>,
    theme: &Theme,
    row: AnyElement,
) -> Stateful<Div> {
    let form = bay_theme::form::form_colors(theme.dark);
    div()
        .id(id.into())
        .flex()
        .items_center()
        .pr(px(12.))
        .hover(|d| d.bg(color(form.selected)))
        .role(gpui::Role::Button)
        .focus_ring(theme.dark)
        .child(div().flex_1().min_w_0().child(row))
        .child(
            div()
                .w(px(12.))
                .h(px(14.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new("chevron.right")
                        .size(11.)
                        .weight(600)
                        .color(color(&theme.text_tertiary)),
                ),
        )
}

/// Owned (value, title) options as a pop-up's choices.
pub fn choices(options: impl IntoIterator<Item = (String, String)>) -> Vec<Choice> {
    options.into_iter().map(Choice::from).collect()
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

/// The spaces in their order, by id and name.
pub fn spaces(view: &SettingsWindow, cx: &App) -> Vec<(String, String)> {
    let b = &view.shell.read(cx).store;
    b.space_order
        .iter()
        .filter_map(|id| b.spaces.get(id))
        .map(|s| (s.id.clone(), s.name.clone()))
        .collect()
}

/// The space a pane shows: the one picked in it, the one Settings was opened for, else the default space.
pub fn shown_space(view: &SettingsWindow, pane: &'static str, cx: &App) -> String {
    if let Some(space) = view.data.space.get(pane) {
        return space.clone();
    }
    view.nav
        .space_id
        .clone()
        .filter(|_| matches!(pane, "passwords" | "autofill"))
        .unwrap_or_else(|| {
            view.shell
                .read(cx)
                .store
                .settings
                .str("defaultSpaceId")
                .unwrap_or_default()
                .to_owned()
        })
}

/// The pop-up choosing which space a pane shows, when there's more than one.
pub fn space_picker(
    view: &SettingsWindow,
    pane: &'static str,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    let list = spaces(view, cx);
    if list.len() < 2 {
        return None;
    }
    let current = shown_space(view, pane, cx);
    let this = cx.entity().downgrade();
    Some(pop_up(
        format!("{pane}-space"),
        choices(list),
        &current,
        120.,
        false,
        theme,
        move |space, cx| {
            let space = space.to_owned();
            let _ = this.update(cx, |this, cx| {
                this.data.space.insert(pane, space);
                cx.notify();
            });
        },
    ))
}

/// An image from a data: address (an extension's or app's icon), decoded once.
pub fn data_image(
    cache: &mut std::collections::HashMap<String, Option<Arc<Image>>>,
    url: &str,
) -> Option<Arc<Image>> {
    cache
        .entry(url.to_owned())
        .or_insert_with(|| {
            let (mime, data) = bay_runtime::settings_panes::extensions::data_url_bytes(url)?;
            let format = match mime.as_str() {
                "image/png" => ImageFormat::Png,
                "image/jpeg" => ImageFormat::Jpeg,
                "image/webp" => ImageFormat::Webp,
                "image/gif" => ImageFormat::Gif,
                _ => return None,
            };
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(data.trim())
                .ok()?;
            Some(Arc::new(Image::from_bytes(format, bytes)))
        })
        .clone()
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

/// A labelled text field in a sheet: the label over the field's box.
pub fn labelled_field(theme: &Theme, label: &str, input: &Entity<TextInput>) -> AnyElement {
    labelled(theme, label, field_box(theme, input, None), None)
}

/// A sheet's panel `width` wide (Sheet's Surface); a click in it stays in it.
pub fn sheet_panel(
    id: &'static str,
    probe: &str,
    width: f32,
    theme: &Theme,
    body: Vec<AnyElement>,
) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .child(crate::settings::controls::probe(format!("sheet-{probe}")))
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
        .children(body)
}

/// A sheet's panel over the dimmed window, a click on which closes it (`close`).
pub fn sheet_over(
    id: &str,
    theme: &Theme,
    panel: impl IntoElement,
    close: impl Fn(&mut SettingsWindow, &mut Context<SettingsWindow>) + 'static,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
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

/// A sheet over the settings (Sheet): its panel `width` wide over a dimmed window; a click outside closes it.
pub fn sheet(
    id: &'static str,
    width: f32,
    theme: &Theme,
    body: Vec<AnyElement>,
    close: impl Fn(&mut SettingsWindow, &mut Context<SettingsWindow>) + 'static,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    sheet_over(
        id,
        theme,
        sheet_panel(id, id, width, theme, body),
        close,
        cx,
    )
}

/// A sheet of the engine-backed panes (`data.sheet`), which a click outside closes.
pub fn sheet_frame(
    id: &'static str,
    width: f32,
    theme: &Theme,
    body: Vec<AnyElement>,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    sheet(id, width, theme, body, |this, _| this.data.sheet = None, cx)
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

/// Small text in a colour (a sheet's line, a status).
pub fn note(text: &str, size: f32, ink: &str) -> Div {
    div()
        .text_size(px(size))
        .line_height(px(size + 4.5))
        .text_color(color(ink))
        .child(SharedString::from(text.to_owned()))
}

/// A row of a sheet's buttons: `left` first, then the rest at the end.
pub fn buttons(left: Vec<AnyElement>, right: Vec<AnyElement>) -> AnyElement {
    div()
        .mt(px(18.))
        .flex()
        .items_center()
        .gap(px(8.))
        .children(left)
        .child(div().flex_1())
        .children(right)
        .into_any_element()
}

/// The sheet's Done (or any closing button).
pub fn close_button(
    id: &'static str,
    title: &str,
    kind: Kind,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    button(id, title, kind, true, theme)
        .on_click(cx.listener(|this, _, _, cx| {
            this.data.sheet = None;
            cx.notify();
        }))
        .into_any_element()
}

/// A row with an icon wider than a symbol before its title (a card's badge, sync's circle).
pub fn wide_icon_row(
    theme: &Theme,
    icon: AnyElement,
    title: &str,
    description: Option<&str>,
    control: Option<AnyElement>,
) -> AnyElement {
    crate::settings::controls::row_after(
        div().flex_none().child(icon),
        row(theme, title, description, control),
    )
}

/// A space's round badge (SpaceBadge): its theme's first colour (else its colour's swatch), with its symbol in white
/// at half the size, or its emoji, or its initial.
pub fn space_badge(
    name: &str,
    color_id: &str,
    theme_color: Option<&str>,
    icon: Option<&str>,
    size: f32,
) -> AnyElement {
    let swatch = theme_color.unwrap_or(bay_theme::space_color(color_id).swatch);
    let badge = div()
        .flex_none()
        .size(px(size))
        .rounded(px(size / 2.))
        .flex()
        .items_center()
        .justify_center()
        .bg(color(swatch))
        .when(size >= 22., |d| {
            d.border(px(0.5)).border_color(color("rgba(0,0,0,0.12)"))
        });
    let badge = match icon.and_then(|i| i.strip_prefix("symbol:")) {
        Some(symbol) => badge.child(
            Icon::new(symbol)
                .size(size * 0.5)
                .weight(600)
                .color(gpui::white().into()),
        ),
        None => {
            let text = icon.map(str::to_owned).unwrap_or_else(|| {
                name.trim()
                    .chars()
                    .next()
                    .map_or_else(|| "?".to_owned(), |c| c.to_uppercase().collect())
            });
            badge
                .text_size(px(if icon.is_some() {
                    size * 0.55
                } else {
                    size * 0.46
                }))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(gpui::white())
                .child(SharedString::from(text))
        }
    };
    badge.into_any_element()
}
