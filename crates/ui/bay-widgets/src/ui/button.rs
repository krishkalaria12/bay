//! Buttons with words, buttons with a symbol, and the pop-up button that shows a choice.

use bay_theme::design::{Roles, TextRole, corner, space};
use gpui::{
    App, ElementId, IntoElement, ParentElement, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::*, px,
};

use super::{Click, Ring, Spinner, ink, pressable, typed};
use crate::Icon;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonKind {
    /// The one thing the screen is for: one to a screen.
    Main,
    #[default]
    Normal,
    /// Words alone until the pointer is on it: Reset, Learn More.
    Plain,
    /// It can't be undone.
    Destructive,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonSize {
    /// Inside a row.
    Small,
    /// As tall as a field.
    #[default]
    Regular,
    /// Setup.
    Large,
}

impl ButtonSize {
    pub const fn height(self) -> f32 {
        match self {
            Self::Small => 24.,
            Self::Regular => 30.,
            Self::Large => 36.,
        }
    }

    const fn padding(self) -> f32 {
        match self {
            Self::Small => space::ITEM,
            Self::Regular => space::ROW,
            Self::Large => space::GROUP,
        }
    }

    const fn corner(self) -> f32 {
        match self {
            Self::Small => corner::SMALL,
            Self::Regular => corner::CONTROL,
            Self::Large => corner::CARD,
        }
    }
}

/// A button with words.
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    title: SharedString,
    roles: Roles,
    kind: ButtonKind,
    size: ButtonSize,
    icon: Option<SharedString>,
    disabled: bool,
    busy: bool,
    click: Option<Click>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>, roles: &Roles) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            roles: *roles,
            kind: ButtonKind::default(),
            size: ButtonSize::default(),
            icon: None,
            disabled: false,
            busy: false,
            click: None,
        }
    }

    pub fn kind(mut self, kind: ButtonKind) -> Self {
        self.kind = kind;
        self
    }

    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    /// A symbol before the title.
    pub fn icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// What it started is still going: it spins and takes no clicks, at the same width.
    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    press_builders!();
}

impl RenderOnce for Button {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let r = self.roles;
        let clear = bay_theme::Rgba { a: 0., ..r.control };
        let (rest, hover, pressed, words) = match self.kind {
            ButtonKind::Main => (r.action, r.action_hover, r.action_pressed, r.on_action),
            ButtonKind::Normal => (r.control, r.control_hover, r.control_pressed, r.text),
            ButtonKind::Plain => (clear, r.control, r.control_hover, r.text),
            ButtonKind::Destructive => (
                r.destructive,
                r.destructive_hover,
                r.destructive_pressed,
                r.on_destructive,
            ),
        };
        let idle = !self.disabled && !self.busy;
        let radius = self.size.corner();
        let frame = typed(div().id(self.id.clone()), TextRole::Label)
            .relative()
            .flex_none()
            .h(px(self.size.height()))
            .px(px(self.size.padding()))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(radius))
            .bg(ink(rest))
            .text_color(ink(words))
            .when(idle, |d| {
                d.hover(move |d| d.bg(ink(hover)))
                    .active(move |d| d.bg(ink(pressed)))
            });
        let content = div()
            .flex()
            .items_center()
            .gap(px(space::LABEL))
            .whitespace_nowrap()
            .when(self.busy, |d| d.opacity(0.))
            .children(self.icon.map(|icon| {
                Icon::new(icon)
                    .size(TextRole::Label.size())
                    .color(ink(words))
            }))
            .child(self.title.clone());
        let click = if self.busy { None } else { self.click };
        pressable(
            frame,
            gpui::Role::Button,
            self.title,
            Ring::Around(radius),
            self.disabled,
            &r,
            click,
        )
        .child(content)
        .when(self.busy, |d| {
            d.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Spinner::new(words)),
            )
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IconButtonSize {
    /// Inside a row.
    Small,
    /// The toolbar, headers and beside a field.
    #[default]
    Regular,
}

impl IconButtonSize {
    pub const fn side(self) -> f32 {
        match self {
            Self::Small => 24.,
            Self::Regular => 30.,
        }
    }
}

/// A button with a symbol alone. Its name is its tooltip and what a screen reader says.
#[derive(IntoElement)]
pub struct IconButton {
    id: ElementId,
    icon: SharedString,
    name: SharedString,
    roles: Roles,
    size: IconButtonSize,
    open: bool,
    disabled: bool,
    click: Option<Click>,
}

impl IconButton {
    pub fn new(
        id: impl Into<ElementId>,
        icon: impl Into<SharedString>,
        name: impl Into<SharedString>,
        roles: &Roles,
    ) -> Self {
        Self {
            id: id.into(),
            icon: icon.into(),
            name: name.into(),
            roles: *roles,
            size: IconButtonSize::default(),
            open: false,
            disabled: false,
            click: None,
        }
    }

    pub fn size(mut self, size: IconButtonSize) -> Self {
        self.size = size;
        self
    }

    /// Its panel or menu is showing.
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    press_builders!();
}

impl RenderOnce for IconButton {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let r = self.roles;
        let (radius, symbol) = match self.size {
            IconButtonSize::Small => (corner::SMALL, 12.),
            IconButtonSize::Regular => (corner::CONTROL, 14.),
        };
        let frame = div()
            .id(self.id)
            .flex_none()
            .size(px(self.size.side()))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(radius))
            .when(self.open, |d| d.bg(ink(r.control_pressed)))
            .when(!self.disabled, |d| {
                d.hover(move |d| d.bg(ink(r.control)))
                    .active(move |d| d.bg(ink(r.control_pressed)))
            })
            .tooltip(crate::tooltip(self.name.clone()));
        pressable(
            frame,
            gpui::Role::Button,
            self.name,
            Ring::Around(radius),
            self.disabled,
            &r,
            self.click,
        )
        .child(Icon::new(self.icon).size(symbol).color(ink(r.icon)))
    }
}

/// A pop-up button: the choice it holds, and chevrons. The caller shows the choices on a click.
#[derive(IntoElement)]
pub struct Select {
    id: ElementId,
    /// What it chooses, for a screen reader.
    name: SharedString,
    value: SharedString,
    roles: Roles,
    disabled: bool,
    click: Option<Click>,
}

impl Select {
    pub fn new(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        value: impl Into<SharedString>,
        roles: &Roles,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            value: value.into(),
            roles: *roles,
            disabled: false,
            click: None,
        }
    }

    press_builders!();
}

impl RenderOnce for Select {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let r = self.roles;
        let frame = typed(div().id(self.id), TextRole::Body)
            .min_w_0()
            .h(px(ButtonSize::Regular.height()))
            .pl(px(space::ROW))
            .pr(px(space::SMALL))
            .flex()
            .items_center()
            .gap(px(space::LABEL))
            .rounded(px(corner::CONTROL))
            .bg(ink(r.control))
            .text_color(ink(r.text))
            .when(!self.disabled, |d| {
                d.hover(move |d| d.bg(ink(r.control_hover)))
                    .active(move |d| d.bg(ink(r.control_pressed)))
            })
            .aria_value(self.value.clone());
        pressable(
            frame,
            gpui::Role::Button,
            self.name,
            Ring::Around(corner::CONTROL),
            self.disabled,
            &r,
            self.click,
        )
        .child(div().flex_1().min_w_0().truncate().child(self.value))
        .child(
            Icon::new("chevron.up.chevron.down")
                .size(TextRole::Badge.size())
                .color(ink(r.icon)),
        )
    }
}
