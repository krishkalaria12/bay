//! The settings' form pieces (components/settings/controls.tsx): section headers, grouped rows with separators, the
//! switch, and rows that change one of the store's settings.

use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::{Icon, MenuItem, color, show_menu};
use gpui::{
    AnyElement, App, Div, Entity, InteractiveElement, IntoElement, ParentElement, SharedString,
    Stateful, StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};
use serde_json::Value;

use crate::app::{Shell, update_store};

thread_local! {
    /// The setting the sidebar's search chose, by title, and where its row was last drawn (useSearchHighlight).
    static MARK: std::cell::RefCell<Option<(String, Option<gpui::Bounds<gpui::Pixels>>)>> =
        const { std::cell::RefCell::new(None) };
}

/// Marks the setting with this title for a moment (None: none).
pub fn set_mark(title: Option<String>) {
    MARK.with_borrow_mut(|m| *m = title.map(|t| (t, None)));
}

/// Where the marked setting's row was drawn, once it has been.
pub fn mark_bounds() -> Option<gpui::Bounds<gpui::Pixels>> {
    MARK.with_borrow(|m| m.as_ref().and_then(|(_, b)| *b))
}

fn marked(title: &str) -> bool {
    MARK.with_borrow(|m| m.as_ref().is_some_and(|(t, _)| t == title))
}

/// Records where the marked row is drawn, so the pane can scroll to it.
fn mark_probe() -> AnyElement {
    gpui::canvas(
        |bounds, _, _| {
            MARK.with_borrow_mut(|m| {
                if let Some((_, b)) = m.as_mut() {
                    *b = Some(bounds);
                }
            })
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
    .into_any_element()
}

/// A section's title over its group, with what it's for under it (SectionHeader).
pub fn section_header(theme: &Theme, title: &str, description: Option<&str>) -> AnyElement {
    let text = description.map(|text| SharedString::from(text.to_owned()).into_any_element());
    section_header_with(theme, title, text)
}

/// A section's title over a description that's more than plain text.
pub fn section_header_with(
    theme: &Theme,
    title: &str,
    description: Option<AnyElement>,
) -> AnyElement {
    let mark = marked(title);
    div()
        .relative()
        .when(mark, |d| d.child(mark_probe()))
        .mt(px(22.))
        .mb(px(8.))
        .px(px(2.))
        .flex()
        .flex_col()
        .child(
            div()
                .text_size(px(13.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(if mark {
                    color(form_colors(theme.dark).accent)
                } else {
                    color(&theme.text_primary)
                })
                .child(SharedString::from(title.to_owned())),
        )
        .when_some(description, |d, text| {
            d.child(
                div()
                    .mt(px(3.))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(color(&theme.text_secondary))
                    .child(text),
            )
        })
        .into_any_element()
}

/// Rows in a rounded box, a hairline between each (Group).
pub fn group(theme: &Theme, rows: Vec<AnyElement>) -> AnyElement {
    let form = form_colors(theme.dark);
    let count = rows.len();
    div()
        .rounded(px(12.))
        .bg(color(form.group))
        .border(px(1.))
        .border_color(color(form.group_border))
        .overflow_hidden()
        .children(rows.into_iter().enumerate().flat_map(move |(i, row)| {
            let line = (i > 0 && i < count).then(|| {
                div()
                    .h(px(1.))
                    .mx(px(12.))
                    .bg(color(form.separator))
                    .into_any_element()
            });
            line.into_iter().chain([row])
        }))
        .into_any_element()
}

/// A row: its title and what it does on the left, its control on the right (Row).
pub fn row(
    theme: &Theme,
    title: &str,
    description: Option<&str>,
    control: Option<AnyElement>,
) -> AnyElement {
    let mark = marked(title);
    div()
        .relative()
        .when(mark, |d| {
            d.bg(color(&format!("{}2E", form_colors(theme.dark).accent)))
                .child(mark_probe())
        })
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
                        .child(SharedString::from(title.to_owned())),
                )
                .when_some(description, |d, text| {
                    d.child(
                        div()
                            .mt(px(2.))
                            .text_size(px(11.5))
                            .line_height(px(15.))
                            .text_color(color(&theme.text_secondary))
                            .child(SharedString::from(text.to_owned())),
                    )
                }),
        )
        .children(control)
        .into_any_element()
}

/// A row with an icon before its title (Row's `icon`).
pub fn icon_row(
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
        .child(
            div()
                .flex_none()
                .size(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .child(icon),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(row(theme, title, description, control)),
        )
        .into_any_element()
}

/// The switch (Toggle).
pub fn toggle(
    id: impl Into<gpui::ElementId>,
    on: bool,
    disabled: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let form = form_colors(theme.dark);
    div()
        .id(id.into())
        .flex_none()
        .w(px(32.))
        .h(px(18.))
        .p(px(1.5))
        .rounded(px(9.))
        .bg(color(if on { form.accent } else { form.switch_off }))
        .when(disabled, |d| d.opacity(0.45))
        .flex()
        .when(on, |d| d.justify_end())
        .role(gpui::Role::Switch)
        .aria_toggled(if on {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        })
        .child(
            div()
                .size(px(15.))
                .rounded(px(7.5))
                .bg(gpui::white())
                .border(px(0.5))
                .border_color(color("rgba(0,0,0,0.12)")),
        )
}

/// A setting's value as a switch reads it.
pub fn setting_on(shell: &Entity<Shell>, key: &str, cx: &App) -> bool {
    shell
        .read(cx)
        .store
        .settings
        .value(key)
        .is_some_and(|v| v.as_bool() == Some(true))
}

/// Writes a setting (updateSettings).
pub fn set_setting(shell: &Entity<Shell>, key: &str, value: Value, cx: &mut App) {
    let key = key.to_owned();
    update_store(shell, cx, |b| b.update_settings([(key, value)]));
}

/// A row whose switch turns a setting on and off (SettingToggle).
pub fn setting_toggle(
    shell: &Entity<Shell>,
    theme: &Theme,
    key: &'static str,
    title: &str,
    description: Option<&str>,
    cx: &App,
) -> AnyElement {
    let on = setting_on(shell, key, cx);
    let shell = shell.clone();
    let switch = toggle(
        SharedString::from(format!("setting-{key}")),
        on,
        false,
        theme,
    )
    .on_click(move |_, _, cx| set_setting(&shell, key, Value::Bool(!on), cx))
    .into_any_element();
    row(theme, title, description, Some(switch))
}

/// A row with a pop-up of choices for a setting (PopUp): `options` are (value, title).
pub fn setting_pop_up(
    shell: &Entity<Shell>,
    theme: &Theme,
    key: &'static str,
    title: &str,
    description: Option<&str>,
    options: &'static [(&'static str, &'static str)],
    cx: &App,
) -> AnyElement {
    let current = shell
        .read(cx)
        .store
        .settings
        .str(key)
        .unwrap_or_default()
        .to_owned();
    pop_up_row(theme, title, description, options, &current, 190., {
        let shell = shell.clone();
        move |value, cx| set_setting(&shell, key, Value::String(value.to_owned()), cx)
    })
}

/// A row with a pop-up of `options`, `current` chosen; `chosen` hears a different one.
pub fn pop_up_row(
    theme: &Theme,
    title: &str,
    description: Option<&str>,
    options: &'static [(&'static str, &'static str)],
    current: &str,
    min_width: f32,
    chosen: impl Fn(&str, &mut App) + 'static,
) -> AnyElement {
    let shown = options
        .iter()
        .find(|(v, _)| *v == current)
        .map_or("", |(_, t)| *t);
    let current = current.to_owned();
    let control = crate::pages::pop_up(
        SharedString::from(format!("popup-{title}")),
        shown,
        min_width,
        theme,
    )
    .on_click(move |_, _, cx| {
        let items: Vec<MenuItem> = options
            .iter()
            .map(|(v, t)| MenuItem::action(*v, *t).checked(*v == current))
            .collect();
        if let Some(choice) = show_menu(&items).filter(|c| *c != current) {
            chosen(&choice, cx);
        }
    })
    .into_any_element();
    row(theme, title, description, Some(control))
}

/// A pane not drawn yet: what it holds, and that it comes later.
pub fn not_yet(theme: &Theme, icon: &str, title: &str) -> AnyElement {
    div()
        .mt(px(80.))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(8.))
        .child(Icon::new(icon).size(30.).color(color(&theme.text_tertiary)))
        .child(
            div()
                .text_size(px(15.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(color(&theme.text_secondary))
                .child(SharedString::from(title.to_owned())),
        )
        .child(
            div()
                .text_size(px(13.))
                .text_color(color(&theme.text_tertiary))
                .child("This pane comes with a later part of the GPUI app."),
        )
        .into_any_element()
}
