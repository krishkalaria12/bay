//! The box round a text field, and a search field's with its magnifier.

use bay_theme::design::{Roles, TextRole, corner, space};
use gpui::{
    AnyElement, App, Div, Entity, Focusable, IntoElement, ParentElement, RenderOnce, SharedString,
    Styled, Window, div, prelude::*, px,
};

use super::{ButtonSize, DISABLED, ink, text};
use crate::Icon;
use crate::text_input::TextInput;

/// Gives a field its text size and colours, and a place in Tab's order. Call it when the field is made and when its colours change.
pub fn style_field(field: &Entity<TextInput>, roles: &Roles, cx: &mut App) {
    let r = *roles;
    field.update(cx, |field, cx| {
        field.style(ink(r.text_faint).into(), TextRole::Body.size(), cx);
        // A field of several lines sets its own height and padding.
        if !field.is_multiline() {
            field.set_metrics(TextRole::Body.line(), 0., cx);
            field.set_tab_navigation(true, cx);
        }
        field.set_ink(ink(r.text).into(), selection(r.accent), cx);
    });
}

/// What's behind selected text.
pub(crate) fn selection(accent: bay_theme::Rgba) -> gpui::Hsla {
    ink(bay_theme::Rgba { a: 0.3, ..accent }).into()
}

/// A control under its label, with a word of help below it.
pub fn labelled(
    roles: &Roles,
    label: impl Into<SharedString>,
    control: impl IntoElement,
    help: Option<SharedString>,
) -> Div {
    let words = |words: SharedString| text(TextRole::Support, roles.text_second, words);
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(space::TIGHT))
        .child(words(label.into()))
        .child(control)
        .children(help.map(words))
}

/// A field's box, `trailing` at its end. Its edge is the accent while it has the keyboard, and red while what's typed
/// can't be used.
#[derive(IntoElement)]
pub struct Field {
    input: Entity<TextInput>,
    roles: Roles,
    icon: Option<&'static str>,
    trailing: Option<AnyElement>,
    problem: Option<SharedString>,
    disabled: bool,
}

impl Field {
    pub fn new(input: &Entity<TextInput>, roles: &Roles) -> Self {
        Self {
            input: input.clone(),
            roles: *roles,
            icon: None,
            trailing: None,
            problem: None,
            disabled: false,
        }
    }

    /// A field that searches: a magnifier before the text.
    pub fn search(input: &Entity<TextInput>, roles: &Roles) -> Self {
        Self {
            icon: Some("magnifyingglass"),
            ..Self::new(input, roles)
        }
    }

    pub fn trailing(mut self, trailing: impl IntoElement) -> Self {
        self.trailing = Some(trailing.into_any_element());
        self
    }

    /// What's wrong with what's typed, under the box.
    pub fn problem(mut self, problem: Option<SharedString>) -> Self {
        self.problem = problem;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for Field {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let r = self.roles;
        let focused = !self.disabled
            && window.is_window_active()
            && self.input.focus_handle(cx).is_focused(window);
        let (width, edge) = if self.problem.is_some() {
            (1., r.destructive)
        } else if focused {
            (2., r.accent)
        } else {
            (1., r.field_edge)
        };
        // The edge lies over the box, so a thicker one doesn't move the text.
        let edge = div()
            .absolute()
            .inset_0()
            .rounded(px(corner::CONTROL))
            .border(px(width))
            .border_color(ink(edge));
        let input = if self.disabled {
            let words = SharedString::from(self.input.read(cx).shown_text());
            text(TextRole::Body, r.text, words)
                .truncate()
                .into_any_element()
        } else {
            self.input.into_any_element()
        };
        let frame: Div = div()
            .relative()
            .w_full()
            .h(px(ButtonSize::Regular.height()))
            .pl(px(space::ITEM))
            .pr(px(if self.trailing.is_some() {
                space::TIGHT
            } else {
                space::ITEM
            }))
            .flex()
            .items_center()
            .gap(px(space::LABEL))
            .rounded(px(corner::CONTROL))
            .bg(ink(r.field))
            .when(self.disabled, |d| d.opacity(DISABLED))
            .children(self.icon.map(|icon| {
                Icon::new(icon)
                    .size(TextRole::Support.size())
                    .color(ink(r.icon))
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(TextRole::Body.size()))
                    .child(input),
            )
            .children(self.trailing)
            .child(edge);
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::TIGHT))
            .child(frame)
            .children(self.problem.map(|problem| {
                div()
                    .px(px(space::HAIR))
                    .child(text(TextRole::Support, r.problem, problem))
            }))
    }
}
