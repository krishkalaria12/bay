//! A page's header, and what it shows with nothing to list.

use bay_theme::design::{Roles, TextRole, space};
use gpui::{
    AnyElement, App, Div, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window,
    canvas, div, prelude::*, px,
};

use super::{ButtonSize, Spinner, ink, text};
use crate::Icon;

/// The widest a search field or a message gets.
const SEARCH_WIDTH: f32 = 480.;
const MESSAGE_WIDTH: f32 = 360.;
/// The narrowest page whose search still fits beside its title and actions.
const ONE_LINE: f32 = 560.;

/// How wide a page's content gets. Grids take the whole page.
const COLUMN: f32 = 760.;

/// The page's column, in the middle of it.
pub fn column(content: impl IntoElement) -> Div {
    div()
        .size_full()
        .px(px(space::PAGE))
        .flex()
        .justify_center()
        .child(
            div()
                .w_full()
                .max_w(px(COLUMN))
                .h_full()
                .min_w_0()
                .child(content),
        )
}

/// The room each side of the column on a page `width` wide, for a list whose scroll bar stays at the page's edge.
pub fn column_margin(width: f32) -> f32 {
    ((width - COLUMN) / 2.).max(space::PAGE)
}

/// Draws a page for the width it turns out to have.
pub fn by_width(
    draw: impl FnOnce(f32, &mut Window, &mut App) -> AnyElement + 'static,
) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            let mut page = draw(f32::from(bounds.size.width), window, cx);
            page.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
            page
        },
        |_, mut page, window, cx| page.paint(window, cx),
    )
    .size_full()
}

/// The top of a page `width` wide: its title, its search field in the middle, and its actions at the end. On a narrow
/// page the search goes under them.
pub fn page_header(
    roles: &Roles,
    width: f32,
    title: impl Into<SharedString>,
    search: Option<AnyElement>,
    actions: impl IntoIterator<Item = AnyElement>,
) -> Div {
    let (beside, under) = if width < ONE_LINE {
        (None, search)
    } else {
        (search, None)
    };
    let line = div()
        .h(px(ButtonSize::Regular.height()))
        .flex()
        .items_center()
        .gap(px(space::BLOCK))
        .child(
            text(TextRole::PageTitle, roles.text, title)
                .flex_1()
                .whitespace_nowrap(),
        )
        .children(beside.map(|search| {
            div()
                .flex_shrink_1()
                .flex_basis(px(SEARCH_WIDTH))
                .min_w_0()
                .child(search)
        }))
        .child(
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(space::SMALL))
                .children(actions),
        );
    div()
        .flex_none()
        .px(px(space::PAGE))
        .py(px(space::BLOCK))
        .flex()
        .flex_col()
        .gap(px(space::ROW))
        .child(line)
        .children(under)
}

/// How many of a page's rows are picked, beside what can be done with them.
pub fn picked_count(roles: &Roles, count: usize) -> Div {
    text(
        TextRole::Support,
        roles.text_second,
        format!("{count} selected"),
    )
    .whitespace_nowrap()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NoticeKind {
    Empty,
    Loading,
    Error,
}

/// A page's or panel's message in place of its content: nothing here yet, still loading, or what went wrong and what
/// to do about it.
#[derive(IntoElement)]
pub struct Notice {
    kind: NoticeKind,
    title: SharedString,
    detail: Option<SharedString>,
    icon: SharedString,
    action: Option<AnyElement>,
    roles: Roles,
}

impl Notice {
    fn new(
        kind: NoticeKind,
        icon: SharedString,
        title: impl Into<SharedString>,
        roles: &Roles,
    ) -> Self {
        Self {
            kind,
            title: title.into(),
            detail: None,
            icon,
            action: None,
            roles: *roles,
        }
    }

    pub fn empty(
        icon: impl Into<SharedString>,
        title: impl Into<SharedString>,
        roles: &Roles,
    ) -> Self {
        Self::new(NoticeKind::Empty, icon.into(), title, roles)
    }

    /// What a search shows when it finds nothing.
    pub fn no_matches(roles: &Roles) -> Self {
        Self::empty("magnifyingglass", "No matches", roles)
    }

    pub fn loading(title: impl Into<SharedString>, roles: &Roles) -> Self {
        Self::new(NoticeKind::Loading, SharedString::default(), title, roles)
    }

    pub fn error(title: impl Into<SharedString>, roles: &Roles) -> Self {
        Self::new(
            NoticeKind::Error,
            "exclamationmark.triangle".into(),
            title,
            roles,
        )
    }

    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }
}

impl RenderOnce for Notice {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let r = self.roles;
        let mark = match self.kind {
            NoticeKind::Loading => Spinner::new(r.icon).size(24.).into_any_element(),
            NoticeKind::Empty => Icon::new(self.icon)
                .size(28.)
                .color(ink(r.text_faint))
                .into_any_element(),
            NoticeKind::Error => Icon::new(self.icon)
                .size(28.)
                .color(ink(r.problem))
                .into_any_element(),
        };
        div()
            .id("notice")
            .role(if self.kind == NoticeKind::Error {
                gpui::Role::Alert
            } else {
                gpui::Role::Status
            })
            .aria_label(self.title.clone())
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(space::ROW))
            .p(px(space::PAGE))
            .child(mark)
            .child(
                div()
                    .max_w(px(MESSAGE_WIDTH))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(space::TIGHT))
                    .text_center()
                    .child(text(TextRole::PanelTitle, r.text, self.title))
                    .children(
                        self.detail
                            .map(|detail| text(TextRole::Body, r.text_second, detail)),
                    ),
            )
            .children(self.action)
    }
}
