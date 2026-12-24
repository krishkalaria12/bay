//! Buttons with words, buttons with a symbol, and the pop-up button that shows a choice.

use bay_theme::design::{Roles, TextRole, corner, space};
use gpui::{
    App, ElementId, IntoElement, ParentElement, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::*, px,
};

use super::{Click, Ring, Spinner, explained, ink, key_hint, pressable, typed};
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

    /// The room each side of its words.
    pub const fn padding(self) -> f32 {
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
    name: Option<SharedString>,
    roles: Roles,
    kind: ButtonKind,
    size: ButtonSize,
    icon: Option<SharedString>,
    disabled: bool,
    busy: bool,
    tip: Option<SharedString>,
    keys: Option<SharedString>,
    focus: Option<gpui::FocusHandle>,
    click: Option<Click>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>, roles: &Roles) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            name: None,
            roles: *roles,
            kind: ButtonKind::default(),
            size: ButtonSize::default(),
            icon: None,
            disabled: false,
            busy: false,
            tip: None,
            keys: None,
            focus: None,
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

    /// What a screen reader calls it, where that's more than the title.
    pub fn name(mut self, name: impl Into<SharedString>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// A tooltip that says more than the title does.
    pub fn tip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tip = Some(tip.into());
        self
    }

    /// Its shortcut after the title, in a panel that's worked from the keyboard. Only for a button with no fill.
    pub fn keys(mut self, keys: impl Into<SharedString>) -> Self {
        self.keys = Some(keys.into());
        self
    }

    /// How wide it is, for what has to be placed before it's drawn.
    pub fn width(&self, cx: &App) -> f32 {
        let mut font = gpui::font(crate::tokens::ui_font());
        font.weight = gpui::FontWeight(f32::from(TextRole::Label.weight()));
        let run = gpui::TextRun {
            len: self.title.len(),
            font,
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let title = gpui::WindowTextSystem::new(cx.text_system().clone()).shape_line(
            self.title.clone(),
            px(TextRole::Label.size()),
            &[run],
            None,
        );
        let icon = match &self.icon {
            Some(_) if self.title.is_empty() => TextRole::Label.size(),
            Some(_) => TextRole::Label.size() + space::LABEL,
            None => 0.,
        };
        (f32::from(title.width) + icon + self.size.padding() * 2.).ceil()
    }

    /// Its keyboard stop, for a view that says where the keyboard starts.
    pub fn focus(mut self, focus: &gpui::FocusHandle) -> Self {
        self.focus = Some(focus.clone());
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
            .when_some(self.focus, |d, focus| d.track_focus(&focus))
            .when_some(self.tip, |d, tip| d.tooltip(crate::tooltip(tip)))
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
            .when(!self.title.is_empty(), |d| d.child(self.title.clone()))
            .children(self.keys.map(|keys| key_hint(&r, &keys)));
        let click = if self.busy { None } else { self.click };
        pressable(
            frame,
            gpui::Role::Button,
            self.name.unwrap_or(self.title),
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
    open: Option<bool>,
    on: Option<bool>,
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
            open: None,
            on: None,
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
        self.open = Some(open);
        self
    }

    /// Whether what it switches is on, or it's the one picked of a few.
    pub fn on(mut self, on: bool) -> Self {
        self.on = Some(on);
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
        let lit = self.open == Some(true) || self.on == Some(true);
        let frame = div()
            .id(self.id)
            .flex_none()
            .size(px(self.size.side()))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(radius))
            .when(lit, |d| d.bg(ink(r.control_pressed)))
            .when_some(self.open, |d, open| d.aria_expanded(open))
            .when_some(self.on, |d, on| d.aria_toggled(on.into()))
            .when(!self.disabled, |d| {
                d.hover(move |d| d.bg(ink(if lit { r.control_pressed } else { r.control })))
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
    about: Option<SharedString>,
    value: SharedString,
    choices: Vec<SharedString>,
    roles: Roles,
    size: ButtonSize,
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
            about: None,
            value: value.into(),
            choices: Vec::new(),
            roles: *roles,
            size: ButtonSize::default(),
            disabled: false,
            click: None,
        }
    }

    /// What it does, for a screen reader.
    pub fn about(mut self, about: Option<SharedString>) -> Self {
        self.about = about;
        self
    }

    /// Everything it can hold: it's as wide as the longest, within `WIDEST`, whichever is chosen.
    pub fn choices(mut self, choices: impl IntoIterator<Item = SharedString>) -> Self {
        self.choices = choices.into_iter().collect();
        self
    }

    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    /// The chevrons at its end.
    const MARK: f32 = 12.;
    /// The widest it grows for its choices, leaving a row's title its room.
    const WIDEST: f32 = 300.;

    /// How wide it is to hold its longest choice.
    fn width(&self, window: &Window) -> Option<f32> {
        let mut style = window.text_style();
        style.font_weight = gpui::FontWeight(f32::from(TextRole::Body.weight()));
        let longest = self
            .choices
            .iter()
            .map(|choice| {
                let run = style.to_run(choice.len());
                let line = window.text_system().shape_line(
                    choice.clone(),
                    px(TextRole::Body.size()),
                    &[run],
                    None,
                );
                f32::from(line.width)
            })
            .reduce(f32::max)?;
        let room = self.size.padding() + space::LABEL + Self::MARK + space::SMALL;
        Some((longest + room).ceil().min(Self::WIDEST))
    }

    press_builders!();
}

impl RenderOnce for Select {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let r = self.roles;
        let width = self.width(window);
        let radius = self.size.corner();
        let frame = typed(div().id(self.id), TextRole::Body)
            .min_w_0()
            .when_some(width, |d, width| d.w(px(width)))
            .h(px(self.size.height()))
            .pl(px(self.size.padding()))
            .pr(px(space::SMALL))
            .flex()
            .items_center()
            .gap(px(space::LABEL))
            .rounded(px(radius))
            .bg(ink(r.control))
            .text_color(ink(r.text))
            .when(!self.disabled, |d| {
                d.hover(move |d| d.bg(ink(r.control_hover)))
                    .active(move |d| d.bg(ink(r.control_pressed)))
            })
            .aria_value(self.value.clone());
        pressable(
            explained(frame, self.about),
            gpui::Role::Button,
            self.name,
            Ring::Around(radius),
            self.disabled,
            &r,
            self.click,
        )
        .child(div().flex_1().min_w_0().truncate().child(self.value))
        .child(
            div().flex_none().w(px(Self::MARK)).child(
                Icon::new("chevron.up.chevron.down")
                    .size(TextRole::Badge.size())
                    .color(ink(r.icon)),
            ),
        )
    }
}
