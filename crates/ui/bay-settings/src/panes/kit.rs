//! Form pieces the panes share beyond the plain rows: rows with richer descriptions, section headers with actions,
//! buttons, the space pop-up, text fields and the sheets.

use std::sync::Arc;

use base64::Engine as _;
use bay_theme::Rgba;
use bay_theme::design::{Roles, TextRole, corner, space};
use bay_widgets::text_input::{TextChanged, TextInput};
pub use bay_widgets::ui::ButtonKind as Kind;
use bay_widgets::ui::{
    self, Button, ButtonSize, IconButton, IconButtonSize, Surface, SurfaceLook, SurfaceRole, ink,
};
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, App, AppContext, Context, Div, Entity, Image, ImageFormat, InteractiveElement,
    IntoElement, ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled, div,
    prelude::FluentBuilder, px,
};

use crate::SettingsWindow;
pub use crate::controls::{Choice, pop_up_control};
use crate::controls::{Title, centered, field_box, section_header_action};

/// A row whose title and description are any elements, with its controls side by side.
pub fn rich_row(
    roles: &Roles,
    title: impl IntoElement,
    description: Option<AnyElement>,
    controls: Vec<AnyElement>,
) -> AnyElement {
    ui::Row::new("", roles)
        .content(title)
        .when_some(description, ui::Row::detail)
        .when(!controls.is_empty(), |row| {
            row.control(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(space::SMALL))
                    .children(controls),
            )
        })
        .into_any_element()
}

/// A description line under a row's title, in `color` (the second text colour when None).
pub fn description(
    roles: &Roles,
    text: impl Into<SharedString>,
    color: Option<Rgba>,
) -> AnyElement {
    ui::text(TextRole::Support, color.unwrap_or(roles.text_second), text).into_any_element()
}

/// A section's title, what it's for, and an action at its end.
pub fn header(
    roles: &Roles,
    title: impl Into<Title>,
    description: Option<&str>,
    action: Option<AnyElement>,
) -> AnyElement {
    let text = description.map(|text| SharedString::from(text.to_owned()).into_any_element());
    section_header_action(roles, title, text, action)
}

/// A section header with its actions side by side on the right.
pub fn header_with_action(
    roles: &Roles,
    title: impl Into<Title>,
    text: Option<&str>,
    actions: Vec<AnyElement>,
) -> AnyElement {
    let actions = div()
        .flex_none()
        .flex()
        .gap(px(space::SMALL))
        .children(actions)
        .into_any_element();
    header(roles, title, text, Some(actions))
}

/// A button in a row or a heading; one that's off takes no clicks.
pub fn button(
    id: impl Into<gpui::ElementId>,
    title: &str,
    kind: Kind,
    enabled: bool,
    roles: &Roles,
) -> Button {
    Button::new(id, title.to_owned(), roles)
        .kind(kind)
        .size(ButtonSize::Small)
        .disabled(!enabled)
}

/// A button in a row or a heading, and what it does.
pub fn action(
    id: impl Into<gpui::ElementId>,
    title: &str,
    kind: Kind,
    enabled: bool,
    roles: &Roles,
    click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut App) + 'static,
) -> AnyElement {
    button(id, title, kind, enabled, roles)
        .on_click(click)
        .into_any_element()
}

/// A button in a sheet's last row, as tall as its fields.
pub fn sheet_action(
    id: impl Into<gpui::ElementId>,
    title: &str,
    kind: Kind,
    enabled: bool,
    roles: &Roles,
    click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut App) + 'static,
) -> AnyElement {
    button(id, title, kind, enabled, roles)
        .size(ButtonSize::Regular)
        .on_click(click)
        .into_any_element()
}

/// A small button with a symbol alone; its name is its tooltip.
pub fn icon_button(
    id: impl Into<SharedString>,
    icon: &str,
    name: &str,
    disabled: bool,
    roles: &Roles,
) -> IconButton {
    IconButton::new(id.into(), icon.to_owned(), name.to_owned(), roles)
        .size(IconButtonSize::Small)
        .disabled(disabled)
}

/// Takes the thing a row is about off its list: quiet, since every row has one. `name` says what goes.
pub fn remove_button(
    id: impl Into<SharedString>,
    name: &str,
    roles: &Roles,
    click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut App) + 'static,
) -> AnyElement {
    icon_button(id, "trash", name, false, roles)
        .on_click(click)
        .into_any_element()
}

/// Owned (value, title) options as a pop-up's choices.
pub fn choices(options: impl IntoIterator<Item = (String, String)>) -> Vec<Choice> {
    options.into_iter().map(Choice::from).collect()
}

/// The spaces in their order, by id and name.
pub fn spaces(view: &SettingsWindow, cx: &App) -> Vec<(String, String)> {
    let b = view.host.store(cx);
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
            view.host
                .store(cx)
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
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    let list = spaces(view, cx);
    if list.len() < 2 {
        return None;
    }
    let current = shown_space(view, pane, cx);
    let this = cx.entity().downgrade();
    let chosen = pop_up_control(
        format!("{pane}-space"),
        "Space",
        choices(list),
        &current,
        roles,
        move |space, cx| {
            let space = space.to_owned();
            let _ = this.update(cx, |this, cx| {
                this.data.space.insert(pane, space);
                cx.notify();
            });
        },
    );
    Some(chosen.into_any_element())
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
    crate::controls::remember_field(&field);
    cx.subscribe(&field, |_, _, _: &TextChanged, cx| cx.notify())
        .detach();
    field
}

/// A label over a sheet's control, with help under it.
pub fn labelled(roles: &Roles, label: &str, control: AnyElement, help: Option<&str>) -> AnyElement {
    let help = help.map(|help| help.to_owned().into());
    bay_widgets::ui::labelled(roles, label.to_owned(), control, help)
        .mt(px(space::ROW))
        .into_any_element()
}

/// A labelled text field in a sheet: the label over the field's box.
pub fn labelled_field(roles: &Roles, label: &str, input: &Entity<TextInput>) -> AnyElement {
    labelled(roles, label, field_box(roles, input, None), None)
}

/// A field of several lines in its box, `height` tall, its edge red while what's in it can't be used.
pub fn text_area(input: &Entity<TextInput>, height: f32, problem: bool, roles: &Roles) -> Div {
    let edge = if problem {
        roles.problem
    } else {
        roles.field_edge
    };
    div()
        .h(px(height))
        .p(px(space::LABEL))
        .rounded(px(corner::CONTROL))
        .bg(ink(roles.field))
        .border(px(1.))
        .border_color(ink(edge))
        .child(input.clone())
}

/// A sheet's panel `width` wide; a click in it stays in it. It's never taller than the window, so what's on it scrolls.
pub fn sheet_panel(
    id: &'static str,
    probe: &str,
    width: f32,
    roles: &Roles,
    body: Vec<AnyElement>,
) -> Stateful<Div> {
    let look = SurfaceLook {
        role: SurfaceRole::Sheet,
        tint: None,
        roles: *roles,
    };
    let surface = Surface::new(SharedString::from(format!("{id}-surface")), &look).child(
        div()
            .min_h_0()
            .p(px(space::GROUP))
            .flex()
            .flex_col()
            .children(body),
    );
    div()
        .id(id)
        .relative()
        .child(crate::controls::probe(format!("sheet-{probe}")))
        .w(px(width))
        .max_h(gpui::relative(0.9))
        .flex()
        .flex_col()
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(surface)
}

/// A sheet's panel over the dimmed window, a click on which closes it (`close`).
pub fn sheet_over(
    id: &str,
    roles: &Roles,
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
                .bg(bay_widgets::ui::dim(roles))
                .on_click(cx.listener(move |this, _, _, cx| {
                    close(this, cx);
                    cx.notify();
                })),
        )
        .child(centered().absolute().inset_0().child(panel))
        .into_any_element()
}

/// A sheet over the settings (Sheet): its panel `width` wide over a dimmed window; a click outside closes it.
pub fn sheet(
    id: &'static str,
    width: f32,
    roles: &Roles,
    body: Vec<AnyElement>,
    close: impl Fn(&mut SettingsWindow, &mut Context<SettingsWindow>) + 'static,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    sheet_over(
        id,
        roles,
        sheet_panel(id, id, width, roles, body),
        close,
        cx,
    )
}

/// A sheet of the engine-backed panes (`data.sheet`), which a click outside closes.
pub fn sheet_frame(
    id: &'static str,
    width: f32,
    roles: &Roles,
    body: Vec<AnyElement>,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    sheet(id, width, roles, body, |this, _| this.data.sheet = None, cx)
}

/// What a sheet holds between its title and its buttons, scrolling when the window hasn't room for it.
pub fn scrolling(id: &'static str, body: Vec<AnyElement>) -> AnyElement {
    div()
        .id(id)
        .mt(px(space::ROW))
        .min_h_0()
        .overflow_y_scroll()
        .children(body)
        .into_any_element()
}

/// A sheet's title line.
pub fn sheet_title(title: impl Into<SharedString>) -> AnyElement {
    ui::typed(div(), TextRole::PanelTitle)
        .child(title.into())
        .into_any_element()
}

/// A line of support text (a sheet's note, a status).
pub fn note(text: &str, color: Rgba) -> Div {
    ui::text(TextRole::Support, color, text.to_owned())
}

/// A row of a sheet's buttons: `left` first, then the rest at the end.
pub fn buttons(left: Vec<AnyElement>, right: Vec<AnyElement>) -> AnyElement {
    noted_buttons(left, div(), right)
}

/// A row of a sheet's buttons with words between its two ends.
pub fn noted_buttons(left: Vec<AnyElement>, note: Div, right: Vec<AnyElement>) -> AnyElement {
    div()
        .mt(px(space::GROUP))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(space::SMALL))
        .children(left)
        .child(note.flex_1().min_w_0())
        .children(right)
        .into_any_element()
}

/// The sheet's Done (or any closing button).
pub fn close_button(
    id: &'static str,
    title: &str,
    kind: Kind,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let close = cx.listener(|this, _, _, cx| {
        this.data.sheet = None;
        cx.notify();
    });
    sheet_action(id, title, kind, true, roles, close)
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
        .bg(color(swatch));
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

/// A local counterpart of the inbox avatar. GPUI gradients have two stops.
pub fn diagnostic_avatar(id: &str) -> AnyElement {
    use gpui::{linear_color_stop, linear_gradient, rgb};
    let [a, b, c] = bay_telemetry::disclosure::colors(id);
    let band = |from, to| {
        div().w_full().h(px(14.)).bg(linear_gradient(
            180.,
            linear_color_stop(rgb(from), 0.),
            linear_color_stop(rgb(to), 1.),
        ))
    };
    div()
        .size(px(28.))
        .rounded_full()
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(band(a, b))
        .child(band(b, c))
        .into_any_element()
}
