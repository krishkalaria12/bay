//! What a page lists: a row of history, a bookmark, a download, a tab. It has a click, and buttons at its end that show
//! while the pointer or the keyboard is on it.

use bay_theme::design::{Roles, TextRole, corner, space};
use gpui::{
    AnyElement, App, Div, ElementId, FocusHandle, IntoElement, MouseButton, ParentElement,
    RenderOnce, SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div,
    prelude::*, px,
};

use super::{Click, Ring, ink, pressable, text, typed};

type Menu = Box<dyn Fn(&mut Window, &mut App)>;
type Dress = Box<dyn FnOnce(Stateful<Div>) -> Stateful<Div>>;

/// The bar under a row of something under way.
const BAR: f32 = 3.;
/// How far below the words it is.
const BAR_GAP: f32 = 5.;
/// The most of a row's line that what's beside its title takes, so a long title is cut before a site is.
const BESIDE: f32 = 0.4;

/// How far something has got, for the bar along the foot of its row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Progress {
    /// From 0 to 1.
    pub share: f32,
    pub paused: bool,
}

#[derive(IntoElement)]
pub struct ListRow {
    id: ElementId,
    title: SharedString,
    name: Option<SharedString>,
    role: gpui::Role,
    height: f32,
    lead: Vec<AnyElement>,
    mark: Option<AnyElement>,
    beside: Option<SharedString>,
    under: Option<SharedString>,
    progress: Option<Progress>,
    controls: Vec<AnyElement>,
    keep_mark: bool,
    keep_controls: bool,
    gone: bool,
    selected: bool,
    current: Option<bool>,
    aimed: bool,
    roles: Roles,
    click: Option<Click>,
    menu: Option<Menu>,
    dress: Option<Dress>,
}

impl ListRow {
    /// A row of one line, in a group (`group_slice`) or in a list with no lines between.
    pub const HEIGHT: f32 = 32.;
    /// A row of two lines.
    pub const TALL: f32 = 48.;

    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>, roles: &Roles) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            name: None,
            role: gpui::Role::Button,
            height: Self::HEIGHT,
            lead: Vec::new(),
            mark: None,
            beside: None,
            under: None,
            progress: None,
            controls: Vec::new(),
            keep_mark: false,
            keep_controls: false,
            gone: false,
            selected: false,
            current: None,
            aimed: false,
            roles: *roles,
            click: None,
            menu: None,
            dress: None,
        }
    }

    /// What a screen reader calls it, where that's more than the title.
    pub fn name(mut self, name: impl Into<SharedString>) -> Self {
        self.name = Some(name.into());
        self
    }

    pub fn role(mut self, role: gpui::Role) -> Self {
        self.role = role;
        self
    }

    /// What stands before the title: an icon, a time. They're in the order they're given.
    pub fn lead(mut self, lead: impl IntoElement) -> Self {
        self.lead.push(lead.into_any_element());
        self
    }

    /// A checkbox before everything else. It shows as the controls do.
    pub fn mark(mut self, mark: impl IntoElement) -> Self {
        self.mark = Some(mark.into_any_element());
        self
    }

    /// Words after the title, on its line: a site.
    pub fn beside(mut self, beside: impl Into<SharedString>) -> Self {
        self.beside = Some(beside.into());
        self
    }

    /// Words under the title.
    pub fn under(mut self, under: impl Into<SharedString>) -> Self {
        self.under = Some(under.into());
        self.height = Self::TALL;
        self
    }

    pub fn progress(mut self, progress: Option<Progress>) -> Self {
        self.progress = progress;
        self
    }

    /// A button at its end, seen while the pointer or the keyboard is on the row.
    pub fn control(mut self, control: impl IntoElement) -> Self {
        self.controls.push(control.into_any_element());
        self
    }

    /// The checkbox shows always, as while rows are being picked.
    pub fn keep_mark(mut self, keep: bool) -> Self {
        self.keep_mark = keep;
        self
    }

    /// Its controls show always.
    pub fn keep_controls(mut self, keep: bool) -> Self {
        self.keep_controls = keep;
        self
    }

    /// What it stands for isn't there any more: its title is struck through.
    pub fn gone(mut self, gone: bool) -> Self {
        self.gone = gone;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Whether the list's keyboard is on it, in a list that's one keyboard stop and moves through its rows itself. A
    /// row that isn't told is a stop of its own.
    pub fn current(mut self, current: bool) -> Self {
        self.current = Some(current);
        self
    }

    /// What's dragged would land in it.
    pub fn aimed(mut self, aimed: bool) -> Self {
        self.aimed = aimed;
        self
    }

    pub fn on_click(
        mut self,
        click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.click = Some(Box::new(click));
        self
    }

    /// Its menu, on a right click.
    pub fn on_menu(mut self, menu: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.menu = Some(Box::new(menu));
        self
    }

    /// What only one list's rows do: being dragged, a middle click.
    pub fn dress(mut self, dress: impl FnOnce(Stateful<Div>) -> Stateful<Div> + 'static) -> Self {
        self.dress = Some(Box::new(dress));
        self
    }
}

impl RenderOnce for ListRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        const GROUP: &str = "list-row";
        let r = self.roles;
        let radius = corner::nested(corner::CARD, space::TIGHT);
        // The controls stay while the keyboard is on one of them.
        let held = self.current.is_none().then(|| {
            let key = ElementId::from((self.id.clone(), "keyboard"));
            window
                .use_keyed_state(key, cx, |_, cx| cx.focus_handle().tab_stop(true))
                .read(cx)
                .clone()
        });
        let inside = held.as_ref().is_some_and(|focus: &FocusHandle| {
            window.last_input_was_keyboard() && focus.contains_focused(window, cx)
        });
        let on = self.current == Some(true) || inside;
        let shy = |d: Div, shown: bool| {
            d.when(!shown && !on, |d| {
                d.invisible().group_hover(GROUP, |d| d.visible())
            })
        };
        let accent = |a: f32| ink(bay_theme::Rgba { a, ..r.accent });
        let name = self.name.unwrap_or_else(|| self.title.clone());
        let frame = div()
            .id(self.id)
            .group(GROUP)
            .relative()
            .h(px(self.height))
            .px(px(space::SMALL))
            .flex()
            .items_center()
            .gap(px(space::ITEM))
            .rounded(px(radius))
            .when(self.selected, |d| d.bg(ink(r.selected)))
            .when(self.aimed, |d| d.bg(accent(0.25)))
            .when(!self.selected && !self.aimed, |d| {
                d.hover(move |d| d.bg(ink(r.hovered)))
            })
            .aria_selected(self.selected)
            .when_some(self.menu, |d, menu| {
                d.on_mouse_down(MouseButton::Right, move |_, window, cx| {
                    cx.stop_propagation();
                    menu(window, cx);
                })
            });
        let frame = match self.dress {
            Some(dress) => dress(frame),
            None => frame,
        };
        let frame = match (self.current, held) {
            (Some(current), _) => frame
                .role(self.role)
                .aria_label(name)
                .when(current, |d| d.aria_active_descendant())
                .when_some(self.click, |d, click| {
                    d.on_click(move |event, window, cx| click(event, window, cx))
                }),
            (None, held) => pressable(
                frame.when_some(held, |d, focus| d.track_focus(&focus)),
                self.role,
                name,
                Ring::Within(radius),
                false,
                &r,
                self.click,
            ),
        };
        let title = text(
            TextRole::Body,
            if self.gone { r.text_second } else { r.text },
            self.title,
        )
        .min_w_0()
        .truncate()
        .when(self.gone, |d| d.line_through());
        let words = match self.under {
            None => div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(space::SMALL))
                .child(title)
                .children(self.beside.map(|beside| {
                    text(TextRole::Support, r.text_faint, beside)
                        .flex_none()
                        .max_w(gpui::relative(BESIDE))
                        .truncate()
                })),
            Some(under) => div()
                .relative()
                .flex_1()
                .min_w_0()
                .child(title)
                .child(text(TextRole::Support, r.text_second, under).truncate())
                .children(self.progress.map(|progress| {
                    bar(&r, progress)
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom(px(-BAR_GAP))
                })),
        };
        let ring = (self.current == Some(true) && window.is_window_active()).then(|| {
            div()
                .absolute()
                .inset(px(super::FOCUS_GAP))
                .rounded(px(corner::nested(radius, super::FOCUS_GAP)))
                .border(px(super::FOCUS_WIDTH))
                .border_color(ink(r.accent))
        });
        frame
            .children(
                self.mark
                    .map(|mark| shy(div().flex_none(), self.keep_mark).child(mark)),
            )
            .children(self.lead)
            .child(words)
            .when(!self.controls.is_empty(), |d| {
                d.child(
                    shy(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(space::TIGHT)),
                        self.keep_controls,
                    )
                    .children(self.controls),
                )
            })
            .children(ring)
    }
}

/// How far something has got: the accent, or grey while it's paused.
fn bar(roles: &Roles, progress: Progress) -> Div {
    let fill = if progress.paused {
        roles.text_faint
    } else {
        roles.accent
    };
    div()
        .h(px(BAR))
        .rounded(px(super::round(BAR)))
        .bg(ink(roles.track))
        .child(
            div()
                .h_full()
                .w(gpui::relative(progress.share.clamp(0.03, 1.)))
                .rounded(px(super::round(BAR)))
                .bg(ink(fill)),
        )
}

/// One row's part of a group (`group`) whose rows are drawn only while they're in view: the group's sides, its ends
/// on the first and last row, and the line over each but the first.
pub fn group_slice(roles: &Roles, first: bool, last: bool, row: impl IntoElement) -> Div {
    let line = (!first).then(|| {
        div()
            .absolute()
            .top_0()
            .left(px(space::ROW))
            .right(px(space::ROW))
            .h(px(1.))
            .bg(ink(roles.separator))
    });
    div()
        .relative()
        .size_full()
        .px(px(space::TIGHT))
        .flex()
        .flex_col()
        .justify_center()
        .bg(ink(roles.group))
        .border_l(px(1.))
        .border_r(px(1.))
        .border_color(ink(roles.group_edge))
        .when(first, |d| d.border_t(px(1.)).rounded_t(px(corner::CARD)))
        .when(last, |d| d.border_b(px(1.)).rounded_b(px(corner::CARD)))
        .children(line)
        .child(row)
}

/// One of a page's or a sidebar's sections: its symbol and title, the shown one filled.
#[derive(IntoElement)]
pub struct Tab {
    id: ElementId,
    icon: SharedString,
    title: SharedString,
    chosen: bool,
    stacked: bool,
    roles: Roles,
    click: Option<Click>,
}

impl Tab {
    const SYMBOL: f32 = 17.;

    pub fn new(
        id: impl Into<ElementId>,
        icon: impl Into<SharedString>,
        title: impl Into<SharedString>,
        chosen: bool,
        roles: &Roles,
    ) -> Self {
        Self {
            id: id.into(),
            icon: icon.into(),
            title: title.into(),
            chosen,
            stacked: false,
            roles: *roles,
            click: None,
        }
    }

    /// The title is under the symbol, for a rail.
    pub fn stacked(mut self) -> Self {
        self.stacked = true;
        self
    }

    pub fn on_click(
        mut self,
        click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.click = Some(Box::new(click));
        self
    }
}

impl RenderOnce for Tab {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let r = self.roles;
        let color = if self.chosen { r.text } else { r.text_second };
        let (role, symbol) = if self.stacked {
            (TextRole::Badge, Self::SYMBOL)
        } else {
            (TextRole::Label, TextRole::Label.size())
        };
        let frame = typed(div().id(self.id), role)
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(corner::CONTROL))
            .text_color(ink(color))
            .map(|d| {
                if self.stacked {
                    d.w_full()
                        .flex_col()
                        .py(px(space::SMALL))
                        .px(px(space::HAIR))
                        .gap(px(space::TIGHT))
                        .text_center()
                } else {
                    d.h(px(super::ButtonSize::Regular.height()))
                        .px(px(space::ITEM))
                        .gap(px(space::LABEL))
                        .whitespace_nowrap()
                }
            })
            .when(self.chosen, |d| d.bg(ink(r.selected)))
            .when(!self.chosen, |d| d.hover(move |d| d.bg(ink(r.hovered))))
            .aria_selected(self.chosen);
        pressable(
            frame,
            gpui::Role::Tab,
            self.title.clone(),
            Ring::Within(corner::CONTROL),
            false,
            &r,
            self.click,
        )
        .child(
            crate::Icon::new(self.icon)
                .size(symbol)
                .color(ink(if self.chosen { r.text } else { r.icon })),
        )
        .child(self.title)
    }
}
