//! The Spaces overview owns scroll handles, never page views. All images come from already painted tabs.
use super::{KeyboardControl, menus, space_glyph, tab_pictures, tab_title};
use crate::{app::update_store, window::BrowserWindow};
use bay_runtime::site::address::own_page;
use bay_theme::Theme;
use bay_theme::design::{Depth, Ground, Roles, TextRole, corner, space};
use bay_widgets::ui::{Button, IconButton, IconButtonSize, Ring, ink, shadow, text, typed};
use bay_widgets::{Icon, MenuItem, color};
use gpui::{
    AnyElement, App, AppContext, Context, FocusHandle, FontWeight, Render, Role, ScrollHandle,
    SharedString, Window, div, prelude::*, px,
};
use std::collections::HashMap;

/// How wide a space's column is, how far what's in it is from its edge, and a tab's picture.
const COLUMN: f32 = 260.;
const PAD: f32 = space::SMALL;
const PICTURE: (f32, f32) = (58., 40.);
const ROW_HEIGHT: f32 = PICTURE.1 + 2. * space::LABEL;
/// The mark of a space's color before its name.
const MARK: (f32, f32) = (4., 22.);

#[derive(Default)]
pub(crate) struct Overview {
    focus: Option<FocusHandle>,
    previous: Option<FocusHandle>,
    columns: ScrollHandle,
    lists: HashMap<String, ScrollHandle>,
    #[cfg(feature = "harness")]
    pub(crate) rendered_cards: usize,
}

impl Overview {
    pub(crate) fn is_open(&self) -> bool {
        self.focus.is_some()
    }
}

#[derive(Clone)]
struct Card {
    id: String,
    space: String,
    title: SharedString,
    window: String,
    roles: Roles,
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let r = &self.roles;
        text(TextRole::Body, r.text, self.title.clone())
            .w(px(188.))
            .p(px(space::ITEM))
            .rounded(px(corner::CONTROL))
            .border(px(1.))
            .border_color(ink(r.panel_edge))
            .bg(ink(r.panel))
            .shadow(shadow(Depth::Floating, r.dark))
            .truncate()
    }
}

fn move_card(card: &Card, space: &str, window: &str, cx: &mut App) {
    if card.space != space && card.window == window {
        crate::prompts::move_tab_to_space(&card.id, space, window, cx);
    }
}

impl BrowserWindow {
    pub(crate) fn show_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let b = &self.shell.read(cx).store;
        if b.windows
            .get(&self.id)
            .is_none_or(|w| w.incognito || w.is_small())
        {
            return;
        }
        if self.sidebar.overview.focus.is_some() {
            return self.hide_overview(window, cx);
        }
        self.dismiss_hover(cx);
        let overview = &mut self.sidebar.overview;
        overview.previous = window.focused(cx);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        overview.focus = Some(focus);
        crate::telemetry::record(
            "browser_action",
            serde_json::json!({"action":"space_overview"}),
        );
        cx.notify();
    }

    pub(crate) fn hide_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let overview = &mut self.sidebar.overview;
        if overview.focus.take().is_none() {
            return;
        }
        let focus = overview
            .previous
            .take()
            .unwrap_or_else(|| self.focus_handle_for_page(cx));
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(crate) fn render_overview(
        &mut self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        #[cfg(feature = "harness")]
        {
            self.sidebar.overview.rendered_cards = 0;
        }
        let focus = self.sidebar.overview.focus.clone()?;
        let b = &self.shell.read(cx).store;
        let win = b.windows.get(&self.id)?;
        if win.incognito || win.is_small() {
            return None;
        }
        self.sidebar
            .overview
            .lists
            .retain(|id, _| b.spaces.contains_key(id));
        let frame = &theme.roles(Ground::Window);
        let roles = &theme.roles(Ground::Panel);
        let (hovered, selected_fill) = (ink(roles.hovered), ink(roles.selected));
        let row_corner = corner::nested(corner::CARD, PAD / 2.);
        // Keep every tab stop while navigating by keyboard or building the
        // accessibility tree. A focused button also survives a switch to mouse.
        let all_rows = window.is_a11y_active()
            || window.last_input_was_keyboard()
            || (focus.contains_focused(window, cx) && !focus.is_focused(window));
        let mut columns = Vec::new();
        for id in &b.space_order {
            let Some(space) = b.spaces.get(id) else {
                continue;
            };
            let scroll = self.sidebar.overview.lists.entry(id.clone()).or_default();
            let current = &win.space_id == id;
            let swatch = color(bay_theme::space_color(&space.color).swatch);
            let (select, drop_id, source, owner) =
                (id.clone(), id.clone(), id.clone(), self.id.clone());
            let mut cards = b
                .list_ids(id)
                .iter()
                .filter_map(|key| b.tabs.get(key))
                .filter(|tab| {
                    tab.space_id == *id && !bay_state::store::is_incognito_space(&tab.space_id)
                })
                .collect::<Vec<_>>();
            cards.sort_by(|a, b| {
                b.pinned_page()
                    .cmp(&a.pinned_page())
                    .then_with(|| b.last_active_at.0.total_cmp(&a.last_active_at.0))
            });
            let count = cards.len();
            let shown = if all_rows || count <= 40 {
                0..count
            } else {
                let layout =
                    bay_widgets::ListLayout::from_heights(std::iter::repeat_n(ROW_HEIGHT, count));
                bay_widgets::visible_range(&layout, scroll)
            };
            #[cfg(feature = "harness")]
            {
                self.sidebar.overview.rendered_cards += shown.len();
            }
            // Spacers retain the full scroll extent and column drop target.
            let spacer = |n: usize| div().flex_none().h(px(n as f32 * ROW_HEIGHT));
            let mut rows = Vec::with_capacity(shown.len() + 2);
            if shown.start > 0 {
                rows.push(spacer(shown.start));
            }
            for &tab in &cards[shown.clone()] {
                let title: SharedString = tab_title(tab).into();
                let card = Card {
                    id: tab.id.clone(),
                    space: id.clone(),
                    title: title.clone(),
                    window: self.id.clone(),
                    roles: *roles,
                };
                let open = card.clone();
                let menu = card.clone();
                let picture = tab_pictures::last_picture(&tab.id);
                let symbol = match own_page(&tab.url) {
                    Some(page) => page.symbol,
                    None if tab.pinned_page() => "pin",
                    None => "globe",
                };
                let selected = win.active_tab_ids.get(id) == Some(&tab.id);
                let page = div()
                    .id(SharedString::from(format!("overview-tab:{}", tab.id)))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(space::ITEM))
                    .py(px(space::LABEL))
                    .pl(px(PAD))
                    .rounded(px(row_corner))
                    .role(Role::Button)
                    .keyboard_stop(Ring::Within(row_corner), roles)
                    .aria_label(title.clone())
                    .child(
                        div()
                            .w(px(PICTURE.0))
                            .h(px(PICTURE.1))
                            .flex_none()
                            .rounded(px(corner::MARK))
                            .bg(ink(roles.control))
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(match picture {
                                Some(picture) => gpui::img(picture.image)
                                    .size_full()
                                    .object_fit(gpui::ObjectFit::Cover)
                                    .into_any_element(),
                                None => Icon::new(symbol)
                                    .size(TextRole::PanelTitle.size())
                                    .color(ink(roles.icon))
                                    .into_any_element(),
                            }),
                    )
                    .child(div().flex_1().min_w_0().line_clamp(2).child(title.clone()))
                    .when(tab.pinned_page(), |d| {
                        d.child(Icon::new("pin.fill").size(10.).color(ink(roles.icon)))
                    })
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.hide_overview(window, cx);
                        update_store(&view.shell, cx, |b| {
                            if b.tabs
                                .get(&open.id)
                                .is_some_and(|t| t.space_id == open.space)
                            {
                                b.show_tab(&open.id, &open.window);
                            }
                        });
                    }))
                    .drag_threshold(5.)
                    .on_drag(card, |card, _, _, cx| cx.new(|_| card.clone()));
                let shell = self.shell.clone();
                let button = IconButton::new(
                    SharedString::from(format!("overview-move:{}", tab.id)),
                    "ellipsis",
                    SharedString::from(format!("Move {title} to Space")),
                    roles,
                )
                .size(IconButtonSize::Small)
                .on_click(move |_, _, cx| {
                    let b = &shell.read(cx).store;
                    let items = b
                        .space_order
                        .iter()
                        .filter(|id| **id != menu.space)
                        .filter_map(|id| b.spaces.get(id))
                        .map(|s| MenuItem::action(s.id.clone(), s.name.clone()))
                        .collect();
                    let moving = menu.clone();
                    menus::open_popup(
                        &shell,
                        &menu.window,
                        items,
                        cx,
                        move |_, window, space, cx| move_card(&moving, &space, window, cx),
                    );
                });
                rows.push(
                    div()
                        .w_full()
                        .h(px(ROW_HEIGHT))
                        .flex_none()
                        .flex()
                        .items_center()
                        .rounded(px(row_corner))
                        .pr(px(space::TIGHT))
                        .when(selected, |d| d.bg(selected_fill))
                        .when(!selected, |d| d.hover(move |d| d.bg(hovered)))
                        .child(page)
                        .when(b.space_order.len() > 1, |d| d.child(button)),
                );
            }
            if shown.end < count {
                rows.push(spacer(count - shown.end));
            }
            columns.push(
                div()
                    .id(SharedString::from(format!("overview-column:{id}")))
                    .flex_none()
                    .w(px(COLUMN))
                    .h_full()
                    .flex()
                    .flex_col()
                    .rounded(px(corner::CARD))
                    .p(px(PAD))
                    .gap(px(space::LABEL))
                    .border(px(1.))
                    .border_color(if current {
                        swatch
                    } else {
                        ink(roles.panel_edge)
                    })
                    .bg(ink(roles.panel))
                    .drag_over::<Card>(move |style, card, _, _| {
                        if card.space != source && card.window == owner {
                            style.border(px(2.)).border_color(swatch)
                        } else {
                            style
                        }
                    })
                    .on_drop(cx.listener(move |view, card: &Card, _, cx| {
                        move_card(card, &drop_id, &view.id, cx)
                    }))
                    .child(
                        div()
                            .id(SharedString::from(format!("overview-space:{id}")))
                            .w_full()
                            .flex_none()
                            .flex()
                            .items_center()
                            .role(Role::Button)
                            .keyboard_stop(Ring::Within(row_corner), roles)
                            .aria_label(SharedString::from(space.name.clone()))
                            .gap(px(space::ITEM))
                            .p(px(PAD))
                            .rounded(px(row_corner))
                            .hover(move |d| d.bg(hovered))
                            .child(div().w(px(MARK.0)).h(px(MARK.1)).rounded_full().bg(swatch))
                            .child(space_glyph(space.icon.as_deref(), &space.name, 17., theme))
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .font_weight(FontWeight(f32::from(TextRole::Section.weight())))
                                    .child(SharedString::from(space.name.clone())),
                            )
                            .child(
                                div()
                                    .text_color(ink(roles.text_second))
                                    .child(count.to_string()),
                            )
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.hide_overview(window, cx);
                                update_store(&view.shell, cx, |b| {
                                    b.switch_space(&view.id, &select)
                                });
                            })),
                    )
                    .child(
                        div()
                            .id("overview-rows")
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .overflow_y_scroll()
                            .track_scroll(scroll)
                            .when(count == 0, |d| {
                                d.child(
                                    div()
                                        .p(px(space::ITEM))
                                        .text_color(ink(roles.text_second))
                                        .child("No open tabs"),
                                )
                            })
                            .children(rows),
                    ),
            );
        }
        Some(
            typed(div(), TextRole::Body)
                .id("spaces-overview")
                .absolute()
                .inset_0()
                .occlude()
                .track_focus(&focus)
                .bg(ink(frame.ground[0]))
                .flex()
                .flex_col()
                .p(px(space::PAGE))
                .gap(px(space::BLOCK))
                .text_color(ink(roles.text))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::BLOCK))
                        .child(text(TextRole::Title, frame.text, "All Spaces"))
                        .child(
                            text(
                                TextRole::Body,
                                frame.text_second,
                                "Drag a tab to another space to move it.",
                            )
                            .flex_1()
                            .truncate(),
                        )
                        .child(
                            Button::new("overview-close", "Done", frame)
                                .name("Close Overview")
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.hide_overview(window, cx)
                                })),
                        ),
                )
                .child(
                    div()
                        .id("overview-columns")
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .flex()
                        .gap(px(space::ROW))
                        .overflow_x_scroll()
                        .track_scroll(&self.sidebar.overview.columns)
                        .children(columns),
                )
                .into_any_element(),
        )
    }
}
