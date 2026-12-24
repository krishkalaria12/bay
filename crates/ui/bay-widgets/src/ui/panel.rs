//! What floats beside its button or in the middle of the window, and what's on it: a popover, a dialog, the question
//! either asks, and the tiles and lines of a panel of tools.

use std::rc::Rc;

use bay_theme::Theme;
use bay_theme::design::{Roles, TextRole, corner, space};
use bay_theme::surface::{GlassState, SurfaceLook, SurfaceRole};
use gpui::{
    AnyElement, App, Div, ElementId, Entity, FocusHandle, IntoElement, MouseButton, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::*, px,
};

use super::{
    Click, IconButton, IconButtonSize, Ring, Surface, ink, pressable, surface_presence, text, typed,
};
use crate::Icon;

/// How far a popover moves as it opens.
const SLIDE: f32 = space::TIGHT;
/// The tallest a question's message gets before it scrolls.
const MESSAGE_HEIGHT: f32 = 260.;

/// The look of what's solid even where Glass is on: questions, and what holds text to read.
pub fn solid_look(role: SurfaceRole, theme: &Theme) -> SurfaceLook {
    theme.surface(role, GlassState::Off)
}

type Dismiss = Rc<dyn Fn(&mut Window, &mut App)>;

/// The keyboard, while something floating has it.
struct Held {
    focus: FocusHandle,
    before: Option<FocusHandle>,
}

/// Gives what floats the keyboard as it first shows, on `start` if there's one. It goes back to what had it once this is
/// gone, unless something else took it since.
fn hold_keyboard(
    id: &ElementId,
    start: Option<FocusHandle>,
    window: &mut Window,
    cx: &mut App,
) -> FocusHandle {
    let key = ElementId::from((id.clone(), "keyboard"));
    let held: Entity<Held> = window.use_keyed_state(key, cx, |window, cx| {
        let held = Held {
            focus: cx.focus_handle(),
            before: window.focused(cx),
        };
        window.focus(start.as_ref().unwrap_or(&held.focus), cx);
        cx.on_release_in(window, move |held: &mut Held, window, cx| {
            let ours = window
                .focused(cx)
                .is_none_or(|focused| focused == held.focus || start.as_ref() == Some(&focused));
            if ours && let Some(before) = &held.before {
                window.focus(before, cx);
            }
        })
        .detach();
        held
    });
    held.read(cx).focus.clone()
}

/// Keeps Tab inside `element`, and lets Esc put it away.
fn keyboard<E: InteractiveElement>(element: E, focus: FocusHandle, dismiss: Dismiss) -> E {
    let scope = focus.clone();
    element
        .track_focus(&focus)
        .on_key_down(move |event, window, cx| {
            let modifiers = event.keystroke.modifiers;
            if modifiers.platform || modifiers.control || modifiers.alt {
                return;
            }
            match event.keystroke.key.as_str() {
                "escape" => dismiss(window, cx),
                "tab" => window.focus_next_in(&scope, modifiers.shift, cx),
                _ => return,
            }
            cx.stop_propagation();
        })
}

/// Where a popover hangs in its pane, in points from that side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side {
    Left(f32),
    Right(f32),
}

/// Tools or a question beside what opened it. It fades in and settles into place.
#[derive(IntoElement)]
pub struct Popover {
    id: ElementId,
    name: SharedString,
    look: SurfaceLook,
    width: Option<f32>,
    side: Side,
    top: f32,
    rises: bool,
    behind: Option<bay_theme::Rgba>,
    dismiss: Option<Dismiss>,
    start: Option<FocusHandle>,
    escape: Option<Dismiss>,
    children: Vec<AnyElement>,
}

impl Popover {
    /// `name` is what a screen reader calls it.
    pub fn new(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        look: &SurfaceLook,
        side: Side,
        top: f32,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            look: *look,
            width: None,
            side,
            top,
            rises: false,
            behind: None,
            dismiss: None,
            start: None,
            escape: None,
            children: Vec::new(),
        }
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// It's above what opened it, so it comes up from there.
    pub fn rises(mut self, rises: bool) -> Self {
        self.rises = rises;
        self
    }

    /// The colour of the page the app draws behind it (`Surface::behind`).
    pub fn behind(mut self, color: Option<bay_theme::Rgba>) -> Self {
        self.behind = color;
        self
    }

    /// It has the keyboard while it's open, and Esc or a click anywhere else puts it away. Without this the page
    /// behind stays in use.
    pub fn on_dismiss(mut self, dismiss: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.dismiss = Some(Rc::new(dismiss));
        self
    }

    /// Where the keyboard starts, for one with a field.
    pub fn starts_on(mut self, start: &FocusHandle) -> Self {
        self.start = Some(start.clone());
        self
    }

    /// What Esc does while the keyboard is on one of its controls. It doesn't take the keyboard from the page.
    pub fn on_escape(mut self, escape: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.escape = Some(Rc::new(escape));
        self
    }
}

fn is_escape(event: &gpui::KeyDownEvent) -> bool {
    event.keystroke.key == "escape" && !event.keystroke.modifiers.modified()
}

impl ParentElement for Popover {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Popover {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = ElementId::from((self.id.clone(), "shown"));
        let shown = surface_presence(key, self.look.role, true, window, cx).unwrap_or(1.);
        let slide = SLIDE * (1. - shown) * if self.rises { 1. } else { -1. };
        let mut surface = Surface::new("surface", &self.look).shown(shown);
        if let Some(behind) = self.behind {
            surface = surface.behind(behind);
        }
        let card = div()
            .id(self.id.clone())
            .absolute()
            .top(px(self.top + slide))
            .map(|d| match self.side {
                Side::Left(x) => d.left(px(x)),
                Side::Right(x) => d.right(px(x)),
            })
            .when_some(self.width, |d, width| d.w(px(width)))
            .occlude()
            .role(gpui::Role::Dialog)
            .aria_label(self.name)
            .child(surface.children(self.children));
        let Some(dismiss) = self.dismiss else {
            return card
                .when_some(self.escape, |d, escape| {
                    d.on_key_down(move |event, window, cx| {
                        if is_escape(event) {
                            cx.stop_propagation();
                            escape(window, cx);
                        }
                    })
                })
                .into_any_element();
        };
        let focus = hold_keyboard(&self.id, self.start, window, cx);
        let away = dismiss.clone();
        div()
            .absolute()
            .inset_0()
            .child(
                div()
                    .id("popover-away")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        away(window, cx);
                    }),
            )
            .child(keyboard(card, focus, dismiss))
            .into_any_element()
    }
}

/// How dark what's under a dialog gets.
pub fn dim(roles: &Roles) -> gpui::Rgba {
    gpui::Rgba {
        r: 0.,
        g: 0.,
        b: 0.,
        a: if roles.dark { 0.40 } else { 0.18 },
    }
}

/// A dialog or a sheet in the middle of what it's asked over, which dims.
#[derive(IntoElement)]
pub struct Modal {
    id: ElementId,
    name: SharedString,
    look: SurfaceLook,
    width: f32,
    alert: bool,
    dismiss: Option<Dismiss>,
    start: Option<FocusHandle>,
    children: Vec<AnyElement>,
}

impl Modal {
    pub fn new(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        look: &SurfaceLook,
        width: f32,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            look: *look,
            width,
            alert: false,
            dismiss: None,
            start: None,
            children: Vec::new(),
        }
    }

    /// It has to be answered before anything else.
    pub fn alert(mut self) -> Self {
        self.alert = true;
        self
    }

    /// It has the keyboard while it's open, and Esc or a click outside puts it away.
    pub fn on_dismiss(mut self, dismiss: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.dismiss = Some(Rc::new(dismiss));
        self
    }

    /// Where the keyboard starts, for one with a field.
    pub fn starts_on(mut self, start: &FocusHandle) -> Self {
        self.start = Some(start.clone());
        self
    }
}

impl ParentElement for Modal {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Modal {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = ElementId::from((self.id.clone(), "shown"));
        let shown = surface_presence(key, self.look.role, true, window, cx).unwrap_or(1.);
        let away = self.dismiss.clone();
        let frame = div()
            .id(self.id.clone())
            .absolute()
            .inset_0()
            .p(px(space::PAGE))
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .role(if self.alert {
                gpui::Role::AlertDialog
            } else {
                gpui::Role::Dialog
            })
            .aria_label(self.name)
            .child(
                div()
                    .id("modal-dim")
                    .absolute()
                    .inset_0()
                    .bg(dim(&self.look.roles))
                    .opacity(shown)
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        if let Some(away) = &away {
                            away(window, cx);
                        }
                    }),
            )
            .child(
                div()
                    .relative()
                    .w(px(self.width))
                    .max_w_full()
                    .max_h_full()
                    .flex()
                    .flex_col()
                    .child(
                        Surface::new("surface", &self.look)
                            .shown(shown)
                            .children(self.children),
                    ),
            );
        match self.dismiss {
            Some(dismiss) => {
                let focus = hold_keyboard(&self.id, self.start, window, cx);
                keyboard(frame, focus, dismiss).into_any_element()
            }
            None => frame.into_any_element(),
        }
    }
}

/// What a dialog or a prompt asks: its icons, its title and message, what it's about, and its answers with the main one
/// last. In a popover it's set smaller than in a dialog.
#[derive(IntoElement)]
pub struct Question {
    title: SharedString,
    message: Option<SharedString>,
    icons: Vec<AnyElement>,
    detail: Vec<AnyElement>,
    lead: Option<AnyElement>,
    answers: Vec<AnyElement>,
    close: Option<Click>,
    look: SurfaceLook,
}

impl Question {
    pub fn new(title: impl Into<SharedString>, look: &SurfaceLook) -> Self {
        Self {
            title: title.into(),
            message: None,
            icons: Vec::new(),
            detail: Vec::new(),
            lead: None,
            answers: Vec::new(),
            close: None,
            look: *look,
        }
    }

    pub fn message(mut self, message: impl Into<SharedString>) -> Self {
        let message = message.into();
        self.message = (!message.is_empty()).then_some(message);
        self
    }

    pub fn icon(mut self, icon: impl IntoElement) -> Self {
        self.icons.push(icon.into_any_element());
        self
    }

    /// What the answer is about, under the message.
    pub fn detail(mut self, detail: impl IntoElement) -> Self {
        self.detail.push(detail.into_any_element());
        self
    }

    /// An answer at the start of the line the others end.
    pub fn lead(mut self, lead: Option<impl IntoElement>) -> Self {
        self.lead = lead.map(IntoElement::into_any_element);
        self
    }

    /// An answer. They're in the order they're given: what declines first, what the question is for last.
    pub fn answer(mut self, answer: impl IntoElement) -> Self {
        self.answers.push(answer.into_any_element());
        self
    }

    /// Puts it away without an answer, from its corner.
    pub fn on_close(
        mut self,
        close: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.close = Some(Box::new(close));
        self
    }
}

impl RenderOnce for Question {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let r = self.look.roles;
        let beside = self.look.role == SurfaceRole::Popover;
        let (title_role, padding) = if beside {
            (TextRole::PanelTitle, space::BLOCK)
        } else {
            (TextRole::Title, space::GROUP)
        };
        let room_for_close = if self.close.is_some() && self.icons.is_empty() {
            IconButtonSize::Small.side()
        } else {
            0.
        };
        div()
            .relative()
            .min_h_0()
            .p(px(padding))
            .flex()
            .flex_col()
            .gap(px(space::ROW))
            .when(!self.icons.is_empty(), |d| {
                d.child(
                    div()
                        .flex_none()
                        .flex()
                        .gap(px(space::LABEL))
                        .children(self.icons),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(space::TIGHT))
                    .child(text(title_role, r.text, self.title).pr(px(room_for_close)))
                    .children(self.message.map(|message| {
                        typed(div().id("question-message"), TextRole::Body)
                            .max_h(px(MESSAGE_HEIGHT))
                            .overflow_y_scroll()
                            .text_color(ink(r.text_second))
                            .child(message)
                    })),
            )
            .children(self.detail)
            .when(self.lead.is_some() || !self.answers.is_empty(), |d| {
                d.child(
                    div()
                        .flex_none()
                        .pt(px(space::TIGHT))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::SMALL))
                        .children(self.lead)
                        // Its own width decides the row it's on: with no room beside the lead, the answers go under it
                        // together.
                        .child(
                            div()
                                .flex_auto()
                                .flex()
                                .flex_wrap()
                                .justify_end()
                                .gap(px(space::SMALL))
                                .children(self.answers),
                        ),
                )
            })
            .children(self.close.map(|close| {
                div()
                    .absolute()
                    .top(px(space::SMALL))
                    .right(px(space::SMALL))
                    .child(
                        IconButton::new("question-close", "xmark", "Close", &r)
                            .size(IconButtonSize::Small)
                            .on_click(close),
                    )
            }))
    }
}

/// The tile a question's symbol sits in.
pub fn icon_tile(roles: &Roles, icon: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .size(px(space::WIDE))
        .rounded(px(corner::CONTROL))
        .flex()
        .items_center()
        .justify_center()
        .bg(ink(roles.control))
        .child(
            Icon::new(icon.into())
                .size(TextRole::PanelTitle.size())
                .color(ink(roles.icon)),
        )
}

/// The sunken block a question shows what it saves in.
pub fn well(roles: &Roles) -> Div {
    div()
        .rounded(px(corner::CONTROL))
        .flex()
        .flex_col()
        .bg(ink(roles.group))
        .border(px(1.))
        .border_color(ink(roles.group_edge))
}

/// The line between two groups of a menu's or a panel's rows.
pub fn separator(roles: &Roles) -> Div {
    div()
        .flex_none()
        .h(px(1.))
        .mx(px(space::SMALL))
        .my(px(space::TIGHT))
        .bg(ink(roles.separator))
}

/// A heading over some of a panel's rows, with an action at its end. It starts where the rows' symbols do.
pub fn panel_heading(
    roles: &Roles,
    title: impl Into<SharedString>,
    action: Option<AnyElement>,
) -> Div {
    div()
        .flex_none()
        .min_h(px(30.))
        .px(px(space::SMALL))
        .flex()
        .items_center()
        .gap(px(space::SMALL))
        .child(
            text(TextRole::Section, roles.text, title)
                .flex_1()
                .min_w_0(),
        )
        .children(action)
}

/// One of a panel's actions as a tile: a symbol, or what's put on it. Its name is its tooltip and what a screen reader
/// says.
#[derive(IntoElement)]
pub struct Tile {
    id: ElementId,
    name: SharedString,
    face: AnyElement,
    width: Option<f32>,
    on: Option<bool>,
    disabled: bool,
    roles: Roles,
    click: Option<Click>,
}

impl Tile {
    const HEIGHT: f32 = 40.;

    pub fn new(
        id: impl Into<ElementId>,
        icon: impl Into<SharedString>,
        name: impl Into<SharedString>,
        roles: &Roles,
    ) -> Self {
        let icon = Icon::new(icon.into())
            .size(TextRole::Title.size())
            .color(ink(roles.icon));
        Self::showing(id, icon, name, roles)
    }

    /// A tile with something else than a symbol on it.
    pub fn showing(
        id: impl Into<ElementId>,
        face: impl IntoElement,
        name: impl Into<SharedString>,
        roles: &Roles,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            face: face.into_any_element(),
            width: None,
            on: None,
            disabled: false,
            roles: *roles,
            click: None,
        }
    }

    /// A width of its own; else it shares its line with the others.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// Whether what it stands for is on, as a bookmark is.
    pub fn on(mut self, on: bool) -> Self {
        self.on = Some(on);
        self
    }

    press_builders!();
}

impl RenderOnce for Tile {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let r = self.roles;
        let frame = div()
            .id(self.id)
            .relative()
            .h(px(Self::HEIGHT))
            .map(|d| match self.width {
                Some(width) => d.w(px(width)).flex_none(),
                None => d.flex_1().min_w_0(),
            })
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(corner::CONTROL))
            .bg(ink(r.control))
            .when(!self.disabled, |d| {
                d.hover(move |d| d.bg(ink(r.control_hover)))
                    .active(move |d| d.bg(ink(r.control_pressed)))
            })
            .when_some(self.on, |d, on| d.aria_toggled(on.into()))
            .tooltip(crate::tooltip(self.name.clone()));
        pressable(
            frame,
            gpui::Role::Button,
            self.name,
            Ring::Around(corner::CONTROL),
            self.disabled,
            &r,
            self.click,
        )
        .child(self.face)
    }
}
