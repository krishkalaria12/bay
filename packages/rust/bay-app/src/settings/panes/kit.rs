//! Pieces the engine-backed panes share (settings/controls.tsx): a section header with an action, the space pop-up,
//! buttons that can be off, clickable rows, small icon buttons, and the sheet's frame and fields.

use std::sync::Arc;

use base64::Engine as _;
use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::text_input::TextInput;
use bay_widgets::{Icon, MenuItem, color};
use gpui::{
    AnyElement, App, AppContext, Context, Div, Entity, Image, ImageFormat, InteractiveElement,
    IntoElement, ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled, div,
    prelude::FluentBuilder, px,
};

use crate::settings::SettingsWindow;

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

/// A push button, primary, destructive or plain; one that's off is dimmed (and its caller leaves it without a click).
pub fn button(
    id: impl Into<gpui::ElementId>,
    title: &str,
    kind: Kind,
    enabled: bool,
    theme: &Theme,
) -> Stateful<Div> {
    use crate::settings::controls::ButtonKind;
    let kind = match kind {
        Kind::Plain => ButtonKind::Default,
        Kind::Primary => ButtonKind::Primary,
        Kind::Destructive => ButtonKind::Destructive,
        Kind::Link => ButtonKind::Link,
    };
    crate::settings::controls::button(id, title, kind, None, enabled, theme)
}

/// A button's kind: `Plain` is React's "default", `Link` its "plain" (accent text without a box).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Plain,
    Primary,
    Destructive,
    Link,
}

/// A row that opens something: its hover fill and the chevron at its end (Row's `onPress`).
pub fn pressable_row(
    id: impl Into<gpui::ElementId>,
    theme: &Theme,
    row: AnyElement,
) -> Stateful<Div> {
    let form = form_colors(theme.dark);
    div()
        .id(id.into())
        .flex()
        .items_center()
        .pr(px(12.))
        .hover(|d| d.bg(color(form.selected)))
        .role(gpui::Role::Button)
        .focusable()
        .tab_stop(true)
        .keyboard_click_on_key_down()
        .on_focus_visible_paint(crate::settings::focus_ring::painter(theme.dark))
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

/// A small icon button with its tooltip (IconButton).
pub fn icon_button(
    id: impl Into<gpui::ElementId>,
    icon: &str,
    tip: &'static str,
    theme: &Theme,
) -> Stateful<Div> {
    let hover = color(&theme.toolbar_hover);
    let pressed = color(&theme.toolbar_pressed);
    div()
        .id(id.into())
        .flex_none()
        .size(px(24.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .hover(move |d| d.bg(hover))
        .active(move |d| d.bg(pressed))
        .role(gpui::Role::Button)
        .focusable()
        .tab_stop(true)
        .keyboard_click_on_key_down()
        .on_focus_visible_paint(crate::settings::focus_ring::painter(theme.dark))
        .aria_label(tip)
        .tooltip(bay_widgets::tooltip(tip))
        .child(Icon::new(icon).size(11.).color(color(&theme.icon)))
}

/// A pop-up of owned `options` (value, title), `current` chosen; `chosen` hears a different one.
pub fn pop_up(
    id: impl Into<gpui::ElementId>,
    options: Vec<(String, String)>,
    current: &str,
    min_width: f32,
    theme: &Theme,
    chosen: impl Fn(&str, &mut App) + 'static,
) -> AnyElement {
    let chosen = std::rc::Rc::new(chosen);
    let shown = options
        .iter()
        .find(|(v, _)| v == current)
        .map_or(String::new(), |(_, t)| t.clone());
    let current = current.to_owned();
    crate::settings::controls::pop_up(id, &shown, min_width, theme)
        .on_click(move |_, window, cx| {
            let items: Vec<MenuItem> = options
                .iter()
                .map(|(v, t)| MenuItem::action(v.clone(), t.clone()).checked(*v == current))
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
        .into_any_element()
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
        SharedString::from(format!("{pane}-space")),
        list,
        &current,
        120.,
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

/// A sheet over Settings: the dimmed window behind, a click on which closes it, and the panel (Sheet).
pub fn sheet_frame(
    id: &'static str,
    width: f32,
    theme: &Theme,
    body: Vec<AnyElement>,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let panel = div()
        .id(SharedString::from(format!("{id}-panel")))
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
        .text_color(color(&theme.text_primary))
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
                .on_click(cx.listener(|this, _, _, cx| {
                    this.data.sheet = None;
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

/// A sheet's title.
pub fn sheet_title(text: &str) -> AnyElement {
    div()
        .text_size(px(15.))
        .line_height(px(18.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(SharedString::from(text.to_owned()))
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

/// A text field's box (TextField), `width` wide or the row's.
pub fn field(input: &Entity<TextInput>, width: Option<f32>, theme: &Theme) -> AnyElement {
    crate::settings::controls::field_box(theme, input, width)
}

/// A labelled field in a sheet: the label over the box.
pub fn labelled(label: &str, input: &Entity<TextInput>, theme: &Theme) -> AnyElement {
    div()
        .mt(px(12.))
        .flex()
        .flex_col()
        .child(
            note(label, 11.5, &theme.text_secondary)
                .line_height(px(13.))
                .mb(px(5.)),
        )
        .child(field(input, None, theme))
        .into_any_element()
}

/// A text field that redraws Settings as it's typed in, with `text` in it.
pub fn new_field(
    placeholder: &'static str,
    text: &str,
    cx: &mut Context<SettingsWindow>,
) -> Entity<TextInput> {
    let text = text.to_owned();
    let input = cx.new(|cx| {
        let mut f = TextInput::new(placeholder, cx);
        f.set_text_size(13., cx);
        f.set_text(text, cx);
        f.move_to_end(cx);
        f
    });
    crate::settings::controls::remember_field(&input);
    cx.subscribe(
        &input,
        |_, _, _: &bay_widgets::text_input::TextChanged, cx| cx.notify(),
    )
    .detach();
    input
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
    div()
        .flex()
        .items_center()
        .pl(px(12.))
        .child(div().flex_none().child(icon))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(crate::settings::controls::row(
                    theme,
                    title,
                    description,
                    control,
                )),
        )
        .into_any_element()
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
