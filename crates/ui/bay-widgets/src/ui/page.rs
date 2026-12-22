//! A page's header, and what it shows with nothing to list.

use bay_theme::design::{Roles, TextRole, space};
use gpui::{
    AnyElement, App, Div, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window,
    div, prelude::*, px,
};

use super::{Spinner, ink, text};
use crate::Icon;

/// The room each side of a page header's search field, so the field stays in the middle.
const HEADER_SIDE: f32 = 200.;
/// The widest a search field or a message gets.
const SEARCH_WIDTH: f32 = 480.;
const MESSAGE_WIDTH: f32 = 360.;

/// A page's title, its search field in the middle, and its actions at the end.
pub fn page_header(
    roles: &Roles,
    title: impl Into<SharedString>,
    search: Option<AnyElement>,
    actions: impl IntoIterator<Item = AnyElement>,
) -> Div {
    div()
        .flex_none()
        .h(px(64.))
        .px(px(space::PAGE))
        .flex()
        .items_center()
        .gap(px(space::BLOCK))
        .child(
            text(TextRole::PageTitle, roles.text, title)
                .w(px(HEADER_SIDE))
                .truncate(),
        )
        .child(
            div().flex_1().min_w_0().flex().justify_center().children(
                search.map(|search| div().w_full().max_w(px(SEARCH_WIDTH)).child(search)),
            ),
        )
        .child(
            div()
                .w(px(HEADER_SIDE))
                .flex()
                .items_center()
                .justify_end()
                .gap(px(space::SMALL))
                .children(actions),
        )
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
