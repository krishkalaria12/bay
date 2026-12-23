//! Controls that hold a choice: a switch, a checkbox, cards to pick from, and a row of segments.

use std::rc::Rc;

use bay_theme::design::{Depth, Roles, TextRole, corner, motion, space};
use gpui::{
    AnyElement, App, ElementId, IntoElement, ParentElement, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Toggled, Window, div, prelude::*, px,
};

use super::{Click, Ring, blend, explained, ink, pressable, progress, round, text, typed};
use crate::Icon;

const fn toggled(on: bool) -> Toggled {
    if on { Toggled::True } else { Toggled::False }
}

/// An on and off switch. Its label is its row's title.
#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    name: SharedString,
    about: Option<SharedString>,
    on: bool,
    roles: Roles,
    disabled: bool,
    click: Option<Click>,
}

impl Switch {
    pub const WIDTH: f32 = 32.;
    pub const HEIGHT: f32 = 18.;
    const INSET: f32 = 2.;

    pub fn new(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        on: bool,
        roles: &Roles,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            about: None,
            on,
            roles: *roles,
            disabled: false,
            click: None,
        }
    }

    /// What it does, for a screen reader.
    pub fn about(mut self, about: Option<SharedString>) -> Self {
        self.about = about;
        self
    }

    press_builders!();
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let r = self.roles;
        let key = ElementId::from(SharedString::from(format!("{}-face", self.id)));
        let t = progress(key, self.on, motion::SWITCH, window, cx);
        let knob = Self::HEIGHT - 2. * Self::INSET;
        let frame = div()
            .id(self.id)
            .flex_none()
            .w(px(Self::WIDTH))
            .h(px(Self::HEIGHT))
            .p(px(Self::INSET))
            .rounded(px(round(Self::HEIGHT)))
            .bg(blend(r.track, r.accent, t))
            .aria_toggled(toggled(self.on));
        pressable(
            explained(frame, self.about),
            gpui::Role::Switch,
            self.name,
            Ring::Around(round(Self::HEIGHT)),
            self.disabled,
            &r,
            self.click,
        )
        .child(
            div()
                .ml(px((Self::WIDTH - Self::HEIGHT) * t))
                .size(px(knob))
                .rounded(px(round(knob)))
                .bg(ink(r.on_accent))
                .shadow(super::shadow(Depth::Knob, r.dark)),
        )
    }
}

/// How much of what a checkbox stands for is chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    Off,
    /// Some of what's under it.
    Some,
    On,
}

impl From<bool> for Check {
    fn from(on: bool) -> Self {
        if on { Self::On } else { Self::Off }
    }
}

/// A checkbox's box, `check` in it.
pub(super) fn check_box(check: Check, r: &Roles) -> gpui::Div {
    let mark = match check {
        Check::Off => None,
        Check::Some => Some("minus"),
        Check::On => Some("checkmark"),
    };
    div()
        .flex_none()
        .size(px(Checkbox::SIDE))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(corner::MARK))
        .map(|d| match mark {
            Some(mark) => d.bg(ink(r.accent)).child(
                Icon::new(mark)
                    .size(10.)
                    .weight(700)
                    .color(ink(r.on_accent)),
            ),
            None => d
                .bg(ink(r.field))
                .border(px(1.))
                .border_color(ink(r.mark_edge)),
        })
}

/// A checkbox with its words, which click it too.
#[derive(IntoElement)]
pub struct Checkbox {
    id: ElementId,
    title: SharedString,
    check: Check,
    mark_only: bool,
    roles: Roles,
    disabled: bool,
    click: Option<Click>,
}

impl Checkbox {
    const SIDE: f32 = 16.;

    pub fn new(
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        check: impl Into<Check>,
        roles: &Roles,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            check: check.into(),
            mark_only: false,
            roles: *roles,
            disabled: false,
            click: None,
        }
    }

    /// The box alone, in a row that says what it's for. Its title is what a screen reader says.
    pub fn mark_only(mut self) -> Self {
        self.mark_only = true;
        self
    }

    press_builders!();
}

impl RenderOnce for Checkbox {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let r = self.roles;
        let square = check_box(self.check, &r);
        let frame = div()
            .id(self.id)
            .flex()
            .items_center()
            .rounded(px(corner::MARK))
            .when(!self.mark_only, |d| {
                d.gap(px(space::SMALL)).pr(px(space::HAIR))
            })
            .aria_toggled(match self.check {
                Check::Off => Toggled::False,
                Check::Some => Toggled::Mixed,
                Check::On => Toggled::True,
            });
        pressable(
            frame,
            gpui::Role::CheckBox,
            self.title.clone(),
            Ring::Around(corner::MARK),
            self.disabled,
            &r,
            self.click,
        )
        .child(square)
        .when(!self.mark_only, |d| {
            d.child(text(TextRole::Body, r.text, self.title).min_w_0())
        })
    }
}

/// One of a few pictured choices: its picture, its name, and a tick on the chosen one. Choosing it moves nothing.
#[derive(IntoElement)]
pub struct RadioCard {
    id: ElementId,
    title: SharedString,
    detail: Option<SharedString>,
    chosen: bool,
    roles: Roles,
    picture: Option<AnyElement>,
    disabled: bool,
    click: Option<Click>,
}

impl RadioCard {
    pub fn new(
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        chosen: bool,
        roles: &Roles,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            detail: None,
            chosen,
            roles: *roles,
            picture: None,
            disabled: false,
            click: None,
        }
    }

    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn picture(mut self, picture: impl IntoElement) -> Self {
        self.picture = Some(picture.into_any_element());
        self
    }

    press_builders!();
}

impl RenderOnce for RadioCard {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let r = self.roles;
        let chosen = self.chosen;
        let frame = div()
            .id(self.id)
            .relative()
            .flex_1()
            .min_w_0()
            .p(px(space::ROW))
            .flex()
            .flex_col()
            .gap(px(space::ITEM))
            .rounded(px(corner::CARD))
            .bg(ink(r.group))
            .when(!self.disabled && !chosen, |d| {
                d.hover(move |d| d.bg(ink(r.hovered)))
                    .active(move |d| d.bg(ink(r.selected)))
            })
            .aria_toggled(toggled(chosen));
        // The edge lies over the card, so a thicker one pushes nothing.
        let edge = div()
            .absolute()
            .inset_0()
            .rounded(px(corner::CARD))
            .border(px(if chosen { 2. } else { 1. }))
            .border_color(ink(if chosen { r.accent } else { r.group_edge }));
        let tick = div()
            .flex_none()
            .size(px(16.))
            .rounded(px(round(16.)))
            .flex()
            .items_center()
            .justify_center()
            .map(|d| {
                if chosen {
                    d.bg(ink(r.accent)).child(
                        Icon::new("checkmark")
                            .size(9.)
                            .weight(700)
                            .color(ink(r.on_accent)),
                    )
                } else {
                    d.border(px(1.)).border_color(ink(r.mark_edge))
                }
            });
        pressable(
            frame,
            gpui::Role::RadioButton,
            self.title.clone(),
            Ring::Around(corner::CARD),
            self.disabled,
            &r,
            self.click,
        )
        .children(self.picture)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::SMALL))
                .child(tick)
                .child(
                    div()
                        .min_w_0()
                        .child(text(TextRole::Label, r.text, self.title))
                        .children(
                            self.detail
                                .map(|detail| text(TextRole::Support, r.text_second, detail)),
                        ),
                ),
        )
        .child(edge)
    }
}

type Pick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// Two to five short choices side by side, one of them chosen.
#[derive(IntoElement)]
pub struct Segmented {
    id: SharedString,
    name: SharedString,
    options: Vec<SharedString>,
    chosen: usize,
    roles: Roles,
    pick: Option<Pick>,
}

impl Segmented {
    const INSET: f32 = 2.;

    pub fn new(
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        options: impl IntoIterator<Item = impl Into<SharedString>>,
        chosen: usize,
        roles: &Roles,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            options: options.into_iter().map(Into::into).collect(),
            chosen,
            roles: *roles,
            pick: None,
        }
    }

    pub fn on_pick(mut self, pick: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.pick = Some(Rc::new(pick));
        self
    }
}

impl RenderOnce for Segmented {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let r = self.roles;
        let radius = corner::nested(corner::CONTROL, Self::INSET);
        div()
            .id(self.id.clone())
            .role(gpui::Role::RadioGroup)
            .aria_label(self.name)
            .flex_none()
            .h(px(super::ButtonSize::Regular.height()))
            .p(px(Self::INSET))
            .flex()
            .rounded(px(corner::CONTROL))
            .bg(ink(r.control))
            .children(self.options.into_iter().enumerate().map(|(index, title)| {
                let chosen = index == self.chosen;
                let face = if r.dark { r.control_pressed } else { r.panel };
                let frame = typed(
                    div().id(SharedString::from(format!("{}-{index}", self.id))),
                    TextRole::Label,
                )
                .h_full()
                .px(px(space::ROW))
                .flex()
                .items_center()
                .rounded(px(radius))
                .text_color(ink(if chosen { r.text } else { r.text_second }))
                .when(chosen, |d| {
                    d.bg(ink(face)).shadow(super::shadow(Depth::Knob, r.dark))
                })
                .when(!chosen, |d| d.hover(move |d| d.text_color(ink(r.text))))
                .aria_toggled(toggled(chosen));
                let click = self.pick.clone().map(|pick| -> Click {
                    Box::new(move |_, window, cx| pick(index, window, cx))
                });
                pressable(
                    frame,
                    gpui::Role::RadioButton,
                    title.clone(),
                    Ring::Around(radius),
                    false,
                    &r,
                    click,
                )
                .child(title)
            }))
    }
}
