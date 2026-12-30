//! Rows: a setting or a listed thing in a group, a menu's row, and the heading over a group.

use bay_theme::design::{Roles, TextRole, corner, space};
use gpui::{
    AnyElement, App, Div, ElementId, IntoElement, ParentElement, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::*, px,
};

use super::choice::check_box;
use super::{Click, DISABLED, Ring, ink, key_hint, pressable, text, typed};
use crate::Icon;

/// A heading over a group, with what the group is for under it and an action at its end. It starts where the group's
/// rows do. The words stop before the action, which is on the title's line and adds no height, so every heading is as
/// far from its group.
pub fn section_header(
    roles: &Roles,
    title: impl Into<SharedString>,
    detail: Option<AnyElement>,
    action: Option<AnyElement>,
) -> Div {
    div()
        .px(px(space::ROW))
        .pb(px(space::SMALL))
        .flex()
        .items_start()
        .gap(px(space::ROW))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(space::HAIR))
                .child(text(TextRole::Section, roles.text, title))
                .children(detail.map(|detail| {
                    typed(div(), TextRole::Support)
                        .text_color(ink(roles.text_second))
                        .child(detail)
                })),
        )
        .children(action.map(|action| {
            div()
                .flex_none()
                .h(px(TextRole::Section.line()))
                .flex()
                .items_center()
                .child(action)
        }))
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
        // What's cut to its corners could otherwise be squeezed shorter than its rows.
        .flex_shrink_0()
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

/// The tint over what a search led to, `strength` from 0 to 1. It stands in from the edge of what it's in, so it keeps
/// inside a group's corners.
pub fn found_tint(roles: &Roles, inset: f32, strength: f32) -> Div {
    let accent = bay_theme::Rgba {
        a: FOUND * strength,
        ..roles.accent
    };
    div()
        .absolute()
        .inset(px(inset))
        .rounded(px(corner::nested(corner::CARD, inset)))
        .bg(ink(accent))
}

/// The tick's size at the end of a list's chosen row.
const TICK: f32 = 12.;

fn tick(roles: &Roles) -> Icon {
    Icon::new("checkmark")
        .size(TICK)
        .weight(600)
        .color(ink(roles.accent))
}

/// How strong the tint over a found row is.
const FOUND: f32 = 0.18;

/// A row in a group: an icon, a title over what it says, and a control at its end. One that opens something takes a
/// click and can be the chosen one of a list.
#[derive(IntoElement)]
pub struct Row {
    title: SharedString,
    content: Option<AnyElement>,
    detail: Option<AnyElement>,
    icon: Option<AnyElement>,
    control: Option<AnyElement>,
    found: f32,
    status: Option<SharedString>,
    opens: bool,
    truncate: bool,
    chosen: Option<bool>,
    checked: Option<bool>,
    selected: bool,
    disabled: bool,
    roles: Roles,
    click: Option<(ElementId, Click)>,
}

impl Row {
    const HEIGHT: f32 = 40.;
    /// As tall as a row is whose title and detail are a line each.
    pub const TWO_LINES: f32 =
        2. * space::SMALL + TextRole::Body.line() + space::HAIR + TextRole::Support.line();

    pub fn new(title: impl Into<SharedString>, roles: &Roles) -> Self {
        Self {
            title: title.into(),
            content: None,
            detail: None,
            icon: None,
            control: None,
            found: 0.,
            status: None,
            opens: false,
            truncate: false,
            chosen: None,
            checked: None,
            selected: false,
            disabled: false,
            roles: *roles,
            click: None,
        }
    }

    /// Keep the title and detail on one line each, so a two-line row stays at `TWO_LINES`.
    pub fn truncate(mut self) -> Self {
        self.truncate = true;
        self
    }

    /// What's drawn for the title when it's more than words.
    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }

    /// Words under the title, or an element of them.
    pub fn detail(mut self, detail: impl IntoElement) -> Self {
        self.detail = Some(detail.into_any_element());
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

    /// How strongly it's marked as what a search led to, from 0 to 1.
    pub fn found(mut self, strength: f32) -> Self {
        self.found = strength;
        self
    }

    /// How things stand, for a screen reader, in a row whose control doesn't say it.
    pub fn status(mut self, status: impl Into<SharedString>) -> Self {
        self.status = Some(status.into());
        self
    }

    /// It leads somewhere: a chevron at its end.
    pub fn opens(mut self) -> Self {
        self.opens = true;
        self
    }

    /// One of a list of which one is chosen: a tick at the end of that one. For a row that takes a click.
    pub fn choice(mut self, chosen: bool) -> Self {
        self.chosen = Some(chosen);
        self
    }

    /// On or off with the others in its list: a checkbox at its end. For a row that takes a click.
    pub fn check(mut self, on: bool) -> Self {
        self.checked = Some(on);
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
        let title = match self.content {
            Some(content) => typed(div(), TextRole::Body)
                .text_color(ink(r.text))
                .child(content),
            None => text(TextRole::Body, r.text, self.title.clone()),
        };
        let words = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::HAIR))
            .child(title.when(self.truncate, |title| title.truncate()))
            .children(self.detail.map(|detail| {
                typed(div(), TextRole::Support)
                    .when(self.truncate, |detail| detail.truncate())
                    .text_color(ink(r.text_second))
                    .child(detail)
            }));
        let found = (self.found > 0.).then(|| found_tint(&r, space::TIGHT, self.found));
        // A row that takes a click fades whole.
        let faded = self.disabled && self.click.is_none();
        // The words have the room above and below, so a taller control doesn't make its row taller than the others.
        let lead = move |inset: f32| {
            div()
                .flex_1()
                .min_w_0()
                .py(px(space::SMALL - inset))
                .flex()
                .items_center()
                .gap(px(space::ITEM))
                .when(faded, |d| d.opacity(DISABLED))
                .children(self.icon)
                .child(words)
        };
        let line = |inset: f32| {
            div()
                .relative()
                .min_h(px(Self::HEIGHT - 2. * inset))
                .px(px(space::ROW - inset))
                .flex()
                .items_center()
                .gap(px(space::ROW))
        };
        let chevron = self.opens.then(|| {
            div().flex_none().child(
                Icon::new("chevron.right")
                    .size(TextRole::Badge.size())
                    .weight(600)
                    .color(ink(r.text_faint)),
            )
        });
        let tick = self.chosen.map(|chosen| {
            div()
                .flex_none()
                .size(px(TICK))
                .when(chosen, |d| d.child(tick(&r)))
        });
        let check = self.checked.map(|on| check_box(on.into(), &r));
        let Some((id, click)) = self.click else {
            let row = line(0.)
                .children(found)
                .child(lead(0.))
                .children(self.control)
                .children(chevron);
            return match self.status {
                Some(status) => row
                    .id(self.title.clone())
                    .role(gpui::Role::Group)
                    .aria_label(self.title)
                    .aria_description(status)
                    .into_any_element(),
                None => row.into_any_element(),
            };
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
            match (self.chosen, self.checked) {
                (Some(_), _) => gpui::Role::RadioButton,
                (_, Some(_)) => gpui::Role::CheckBox,
                _ => gpui::Role::Button,
            },
            self.title,
            Ring::Within(radius),
            self.disabled,
            &r,
            Some(click),
        )
        .when_some(self.status, |d, status| d.aria_description(status))
        .when_some(self.chosen.or(self.checked), |d, on| {
            d.aria_toggled(on.into())
        })
        .children(found.map(|tint| tint.inset_0()))
        .child(lead(space::TIGHT))
        .children(self.control)
        .children(tick)
        .children(check)
        .children(chevron)
        .into_any_element()
    }
}

/// A row in a menu, a popover, a palette or a sidebar: a symbol, a title, and its shortcut or a word about it at the
/// end.
#[derive(IntoElement)]
pub struct MenuRow {
    id: ElementId,
    title: SharedString,
    role: gpui::Role,
    lead: Option<AnyElement>,
    under: Option<SharedString>,
    detail: Option<SharedString>,
    keys: Option<SharedString>,
    control: Option<AnyElement>,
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
            role: gpui::Role::MenuItem,
            lead: None,
            under: None,
            detail: None,
            keys: None,
            control: None,
            selected: false,
            disabled: false,
            roles: *roles,
            click: None,
        }
    }

    pub fn icon(self, icon: impl Into<SharedString>) -> Self {
        let color = self.roles.icon;
        self.symbol(icon, color)
    }

    /// An icon in a colour that says something, as a warning does.
    pub fn symbol(self, icon: impl Into<SharedString>, color: bay_theme::Rgba) -> Self {
        let symbol = Icon::new(icon.into()).size(13.).color(ink(color));
        self.lead(
            div()
                .size(px(space::BLOCK))
                .flex()
                .items_center()
                .justify_center()
                .child(symbol),
        )
    }

    /// What stands before the title when it's more than a symbol.
    pub fn lead(mut self, lead: impl IntoElement) -> Self {
        self.lead = Some(lead.into_any_element());
        self
    }

    /// What it is to a screen reader when it isn't in a menu.
    pub fn role(mut self, role: gpui::Role) -> Self {
        self.role = role;
        self
    }

    /// A line under the title: where it is. The title takes the lines it needs.
    pub fn under(mut self, under: impl Into<SharedString>) -> Self {
        self.under = Some(under.into());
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

    /// A switch or a button at its end. A row that has one and takes no click itself is only its words.
    pub fn control(mut self, control: impl IntoElement) -> Self {
        self.control = Some(control.into_any_element());
        self
    }

    /// Only its words, for what can't be pressed.
    pub fn words(self) -> Self {
        self.control(div())
    }

    /// Whether it's the chosen one of a list: that one has a tick.
    pub fn chosen(self, chosen: bool) -> Self {
        let mark = tick(&self.roles);
        self.selected(chosen).when(chosen, |row| row.control(mark))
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
        let one_line = self.under.is_none();
        let label_only = self.control.is_some() && self.click.is_none();
        let frame = div()
            .id(self.id)
            .flex_none()
            .when(one_line, |d| d.h(px(Self::HEIGHT)))
            .when(!one_line, |d| d.py(px(space::LABEL)))
            .px(px(space::SMALL))
            .flex()
            .items_center()
            .gap(px(space::SMALL))
            .rounded(px(corner::SMALL));
        let row = if label_only {
            frame.when(self.disabled, |d| d.opacity(DISABLED))
        } else {
            pressable(
                frame
                    .when(self.selected, |d| d.bg(ink(r.selected)))
                    .when(!self.selected && !self.disabled, |d| {
                        d.hover(move |d| d.bg(ink(r.hovered)))
                    })
                    .aria_selected(self.selected),
                self.role,
                self.title.clone(),
                Ring::Within(corner::SMALL),
                self.disabled,
                &r,
                self.click,
            )
        };
        row.children(self.lead.map(|lead| div().flex_none().child(lead)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        text(TextRole::Body, r.text, self.title).when(one_line, |d| d.truncate()),
                    )
                    .children(
                        self.under
                            .map(|under| text(TextRole::Support, r.text_second, under)),
                    ),
            )
            .children(
                self.detail
                    .map(|detail| text(TextRole::Support, r.text_second, detail).flex_none()),
            )
            .children(self.keys.map(|keys| key_hint(&r, &keys)))
            .children(self.control)
    }
}
