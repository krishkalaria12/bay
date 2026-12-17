//! The Spaces overview owns scroll handles, never page views. All images come from already painted tabs.
use super::{KeyboardControl, menus, space_glyph, tab_pictures, tab_title};
use crate::{app::update_store, window::BrowserWindow};
use bay_theme::Theme;
use bay_widgets::{Icon, MenuItem, color};
use gpui::{
    AnyElement, App, AppContext, Context, FocusHandle, Render, Role, ScrollHandle, SharedString,
    Window, div, prelude::*, px,
};
use std::collections::HashMap;

#[derive(Default)]
pub(crate) struct Overview {
    focus: Option<FocusHandle>,
    previous: Option<FocusHandle>,
    columns: ScrollHandle,
    lists: HashMap<String, ScrollHandle>,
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
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(188.))
            .p(px(10.))
            .rounded(px(10.))
            .shadow_lg()
            .bg(gpui::rgb(0x25262a))
            .text_color(gpui::white())
            .text_size(px(13.))
            .truncate()
            .child(self.title.clone())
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
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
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
                .view_tab_ids(&self.id, Some(id))
                .into_iter()
                .filter_map(|key| b.tabs.get(&key))
                .filter(|tab| {
                    tab.space_id == *id && !bay_state::store::is_incognito_space(&tab.space_id)
                })
                .collect::<Vec<_>>();
            cards.sort_by(|a, b| {
                b.pinned_page()
                    .cmp(&a.pinned_page())
                    .then_with(|| b.last_active_at.0.total_cmp(&a.last_active_at.0))
            });
            let mut rows = Vec::new();
            for tab in cards {
                let title: SharedString = tab_title(tab).into();
                let card = Card {
                    id: tab.id.clone(),
                    space: id.clone(),
                    title: title.clone(),
                    window: self.id.clone(),
                };
                let open = card.clone();
                let menu = card.clone();
                let picture = tab_pictures::last_picture(&tab.id);
                let has_picture = picture.is_some();
                let selected = win.active_tab_ids.get(id) == Some(&tab.id);
                let page = div()
                    .id(SharedString::from(format!("overview-tab:{}", tab.id)))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .py(px(7.))
                    .pl(px(8.))
                    .role(Role::Button)
                    .keyboard_control(theme.dark)
                    .aria_label(title.clone())
                    .child(
                        div()
                            .w(px(58.))
                            .h(px(40.))
                            .flex_none()
                            .rounded(px(6.))
                            .bg(color(&theme.tab_hover))
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .justify_center()
                            .when_some(picture, |d, pic| {
                                d.child(
                                    gpui::img(pic.image)
                                        .size_full()
                                        .object_fit(gpui::ObjectFit::Cover),
                                )
                            })
                            .when(!has_picture, |d| {
                                d.child(
                                    Icon::new(if tab.pinned_page() { "pin" } else { "globe" })
                                        .size(15.)
                                        .color(color(&theme.icon)),
                                )
                            }),
                    )
                    .child(div().flex_1().min_w_0().line_clamp(2).child(title.clone()))
                    .when(tab.pinned_page(), |d| {
                        d.child(
                            Icon::new("pin.fill")
                                .size(10.)
                                .color(color(&theme.text_secondary)),
                        )
                    })
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.hide_overview(window, cx);
                        update_store(&view.shell, cx, |b| {
                            if b.tabs
                                .get(&open.id)
                                .is_some_and(|t| t.space_id == open.space)
                            {
                                b.switch_space(&open.window, &open.space);
                                b.activate(&open.id, Some(&open.window));
                            }
                        });
                    }))
                    .drag_threshold(5.)
                    .on_drag(card, |card, _, _, cx| cx.new(|_| card.clone()));
                let shell = self.shell.clone();
                let button = div()
                    .id(SharedString::from(format!("overview-move:{}", tab.id)))
                    .role(Role::Button)
                    .aria_label(SharedString::from(format!("Move {title} to Space")))
                    .keyboard_control(theme.dark)
                    .flex_none()
                    .p(px(7.))
                    .rounded(px(6.))
                    .hover(|d| d.bg(color(&theme.toolbar_hover)))
                    .tooltip(bay_widgets::tooltip("Move to Space"))
                    .child(Icon::new("ellipsis").size(13.).color(color(&theme.icon)))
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
                        .flex_none()
                        .flex()
                        .items_center()
                        .rounded(px(8.))
                        .pr(px(4.))
                        .when(selected, |d| d.bg(color(&theme.tab_pressed)))
                        .hover(|d| d.bg(color(&theme.tab_hover)))
                        .child(page)
                        .when(b.space_order.len() > 1, |d| d.child(button)),
                );
            }
            let count = rows.len();
            columns.push(
                div()
                    .id(SharedString::from(format!("overview-column:{id}")))
                    .flex_none()
                    .w(px(260.))
                    .h_full()
                    .flex()
                    .flex_col()
                    .rounded(px(14.))
                    .p(px(8.))
                    .gap(px(6.))
                    .border(px(1.))
                    .border_color(if current {
                        swatch
                    } else {
                        color(&theme.panel_border)
                    })
                    .bg(color(&theme.panel))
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
                            .keyboard_control(theme.dark)
                            .aria_label(SharedString::from(space.name.clone()))
                            .gap(px(9.))
                            .p(px(8.))
                            .rounded(px(8.))
                            .hover(|d| d.bg(color(&theme.tab_hover)))
                            .child(div().w(px(4.)).h(px(22.)).rounded(px(2.)).bg(swatch))
                            .child(space_glyph(space.icon.as_deref(), &space.name, 17., theme))
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(SharedString::from(space.name.clone())),
                            )
                            .child(
                                div()
                                    .text_color(color(&theme.text_secondary))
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
                                        .p(px(10.))
                                        .text_color(color(&theme.text_secondary))
                                        .child("No open tabs"),
                                )
                            })
                            .children(rows),
                    ),
            );
        }
        Some(
            div()
                .id("spaces-overview")
                .absolute()
                .inset_0()
                .occlude()
                .track_focus(&focus)
                .bg(gpui::rgba(0x101319ad))
                .flex()
                .flex_col()
                .p(px(28.))
                .gap(px(16.))
                .text_size(px(13.))
                .text_color(color(&theme.text_primary))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(14.))
                        .text_color(gpui::white())
                        .child(
                            div()
                                .text_size(px(20.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child("All Spaces"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .truncate()
                                .child("Drag a tab to another Space to move it."),
                        )
                        .child(
                            div()
                                .id("overview-close")
                                .role(Role::Button)
                                .keyboard_control(theme.dark)
                                .aria_label("Close overview")
                                .px(px(14.))
                                .py(px(7.))
                                .rounded(px(9.))
                                .bg(gpui::rgba(0xffffff30))
                                .hover(|d| d.bg(gpui::rgba(0xffffff50)))
                                .child("Done")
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
                        .gap(px(14.))
                        .overflow_x_scroll()
                        .track_scroll(&self.sidebar.overview.columns)
                        .children(columns),
                )
                .into_any_element(),
        )
    }
}
