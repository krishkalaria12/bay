//! Rows: a setting or a listed thing in a group, a menu's row, and the heading over a group.

use bay_theme::design::{Roles, TextRole, corner, space};
use gpui::{
    AnyElement, App, Div, ElementId, IntoElement, ParentElement, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::*, px,
};

use super::{Click, DISABLED, Ring, ink, key_hint, pressable, text};
use crate::Icon;

/// A heading over a group, with what the group is for under it and an action at its end.
pub fn section_header(
    roles: &Roles,
    title: impl Into<SharedString>,
    detail: Option<SharedString>,
    action: Option<AnyElement>,
) -> Div {
    div()
        .px(px(space::HAIR))
        .pb(px(space::SMALL))
        .flex()
        .items_end()
        .gap(px(space::ROW))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(space::HAIR))
                .child(text(TextRole::Section, roles.text, title))
                .children(detail.map(|detail| text(TextRole::Support, roles.text_second, detail))),
        )
        .children(action)
}

/// Rows in one rounded box, a line between each two.
pub fn group(roles: &Roles, rows: impl IntoIterator<Item = AnyElement>) -> Div {
    let r = *roles;
    div()
        .rounded(px(corner::CARD))
        .bg(ink(r.group))
        .border(px(1.))
        .border_color(ink(r.group_edge))
        .overflow_hidden()
        .children(rows.into_iter().enumerate().flat_map(move |(index, row)| {
            let line = (index > 0).then(|| {
                div()
                    .h(px(1.))
                    .mx(px(space::ROW))
                    .bg(ink(r.separator))
                    .into_any_element()
            });
            line.into_iter().chain([row])
        }))
}

/// A row in a group: an icon, a title over what it says, and a control at its end. One that opens something takes a
/// click and can be the chosen one of a list.
#[derive(IntoElement)]
pub struct Row {
    title: SharedString,
    detail: Option<SharedString>,
    icon: Option<AnyElement>,
    control: Option<AnyElement>,
    selected: bool,
    disabled: bool,
    roles: Roles,
    click: Option<(ElementId, Click)>,
}

impl Row {
    const HEIGHT: f32 = 40.;

    pub fn new(title: impl Into<SharedString>, roles: &Roles) -> Self {
        Self {
            title: title.into(),
            detail: None,
            icon: None,
            control: None,
            selected: false,
            disabled: false,
            roles: *roles,
            click: None,
        }
    }

    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn icon(mut self, icon: impl IntoElement) -> Self {
        self.icon = Some(icon.into_any_element());
        self
    }

    pub fn control(mut self, control: impl IntoElement) -> Self {
        self.control = Some(control.into_any_element());
        self
    }

    /// The chosen one of a list; for a row that takes a click.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Its words fade; its control is told on its own.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_click(
        mut self,
        id: impl Into<ElementId>,
        click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.click = Some((id.into(), Box::new(click)));
        self
    }
}

impl RenderOnce for Row {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let r = self.roles;
        let words = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::HAIR))
            .child(text(TextRole::Body, r.text, self.title.clone()).truncate())
            .children(
                self.detail
                    .map(|detail| text(TextRole::Support, r.text_second, detail)),
            );
        let lead = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(space::ITEM))
            .when(self.disabled, |d| d.opacity(DISABLED))
            .children(self.icon)
            .child(words);
        let line = |inset: f32| {
            div()
                .min_h(px(Self::HEIGHT - 2. * inset))
                .px(px(space::ROW - inset))
                .py(px(space::SMALL - inset))
                .flex()
                .items_center()
                .gap(px(space::ROW))
        };
        let Some((id, click)) = self.click else {
            return line(0.)
                .child(lead)
                .children(self.control)
                .into_any_element();
        };
        // The fill stands in from the group's edge, so the first and last rows keep inside its corners.
        let radius = corner::nested(corner::CARD, space::TIGHT);
        let frame = line(space::TIGHT)
            .id(id)
            .m(px(space::TIGHT))
            .rounded(px(radius))
            .when(self.selected, |d| d.bg(ink(r.selected)))
            .when(!self.selected && !self.disabled, |d| {
                d.hover(move |d| d.bg(ink(r.hovered)))
            })
            .aria_selected(self.selected);
        pressable(
            frame,
            gpui::Role::Button,
            self.title,
            Ring::Within(radius),
            self.disabled,
            &r,
            Some(click),
        )
        .child(lead)
        .children(self.control)
        .into_any_element()
    }
}

/// A row in a menu, a popover or a palette: a symbol, a title, and its shortcut or a word about it at the end.
#[derive(IntoElement)]
pub struct MenuRow {
    id: ElementId,
    title: SharedString,
    icon: Option<SharedString>,
    detail: Option<SharedString>,
    keys: Option<SharedString>,
    selected: bool,
    disabled: bool,
    roles: Roles,
    click: Option<Click>,
}

impl MenuRow {
    pub const HEIGHT: f32 = 30.;

    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>, roles: &Roles) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            icon: None,
            detail: None,
            keys: None,
            selected: false,
            disabled: false,
            roles: *roles,
            click: None,
        }
    }

    pub fn icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// Its shortcut, as "⌘T" or "Ctrl+T".
    pub fn keys(mut self, keys: impl Into<SharedString>) -> Self {
        self.keys = Some(keys.into());
        self
    }

    /// The one Return picks.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    press_builders!();
}

impl RenderOnce for MenuRow {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let r = self.roles;
        let frame = div()
            .id(self.id)
            .h(px(Self::HEIGHT))
            .px(px(space::SMALL))
            .flex()
            .items_center()
            .gap(px(space::SMALL))
            .rounded(px(corner::SMALL))
            .when(self.selected, |d| d.bg(ink(r.selected)))
            .when(!self.selected && !self.disabled, |d| {
                d.hover(move |d| d.bg(ink(r.hovered)))
            })
            .aria_selected(self.selected);
        pressable(
            frame,
            gpui::Role::MenuItem,
            self.title.clone(),
            Ring::Around(corner::SMALL),
            self.disabled,
            &r,
            self.click,
        )
        .children(self.icon.map(|icon| {
            div()
                .flex_none()
                .size(px(space::BLOCK))
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(icon).size(13.).color(ink(r.icon)))
        }))
        .child(
            text(TextRole::Body, r.text, self.title)
                .flex_1()
                .min_w_0()
                .truncate(),
        )
        .children(
            self.detail
                .map(|detail| text(TextRole::Support, r.text_second, detail).flex_none()),
        )
        .children(self.keys.map(|keys| key_hint(&r, &keys)))
    }
}
