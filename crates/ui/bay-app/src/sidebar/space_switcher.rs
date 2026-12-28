//! The footer's icon/dot morph and reorder gesture (SpaceSwitcher.tsx).

use bay_theme::Theme;
use bay_theme::design::{Roles, corner};
use bay_widgets::ui::{Ring, ink};
use gpui::{AnyElement, Context, MouseButton, Role, SharedString, Window, div, prelude::*, px};

use super::{
    DOT, DOTS_CELL, KeyboardControl, SPACE_CELL, SPACE_GAP, SPACE_PLUS, icon_window, space_glyph,
};
use crate::{app::update_store, window::BrowserWindow};

pub fn render(
    view: &mut BrowserWindow,
    theme: &Theme,
    roles: &Roles,
    width: f32,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let (spaces, current) = {
        let b = &view.shell.read(cx).store;
        (
            b.space_order
                .iter()
                .filter_map(|id| b.spaces.get(id))
                .map(|s| (s.id.clone(), s.name.clone(), s.icon.clone()))
                .collect::<Vec<_>>(),
            b.windows
                .get(&view.id)
                .map(|w| w.space_id.clone())
                .unwrap_or_default(),
        )
    };
    let room = width - 2. * (crate::window::layout::SIDEBAR_INSET + SPACE_PLUS + 4.);
    let now = crate::motion::now();
    let reduced = cx.reduce_motion();
    let current_slot = spaces.iter().position(|(id, _, _)| *id == current);
    let icons = icon_window(spaces.len(), current_slot, room);
    // The pager counts only this window's spaces: with one window per space, just the current one.
    let position = if view.shell.read(cx).store.one_window_per_space() {
        current_slot.unwrap_or_default() as f64
    } else {
        view.motion.pager.position
    };
    let dot = ink(roles.text);
    let mut left = 0.;
    let mut cells: Vec<_> = spaces
        .iter()
        .zip(&icons)
        .enumerate()
        .map(|(slot, ((id, name, icon), shows_icon))| {
            let grown = view.sidebar.spaces.grow(id, *shows_icon, now, reduced) as f32;
            let width = DOTS_CELL + (SPACE_CELL + SPACE_GAP - DOTS_CELL) * grown;
            let offset = view.sidebar.spaces.offset(id, now) as f32;
            let lifted = view.sidebar.spaces.lifted(id);
            let alpha = |rest, selected| {
                bay_runtime::space_switcher::opacity(position, slot, rest, selected)
            };
            let (press_id, click_id) = (id.clone(), id.clone());
            let cell_left = left + offset;
            left += width;
            let cell = div()
                .id(SharedString::from(format!("space:{id}")))
                .absolute()
                .left(px(cell_left))
                .top_0()
                .h(px(SPACE_CELL))
                .w(px(width))
                .scale(if lifted { 1.15 } else { 1. })
                .group("space-cell")
                .role(Role::Button)
                .rounded(px(corner::SMALL))
                .keyboard_stop(Ring::Within(corner::SMALL), roles)
                .aria_label(SharedString::from(if *id == current {
                    format!("{name}, current space")
                } else {
                    name.clone()
                }))
                .when(!lifted, |d| d.tooltip(bay_widgets::tooltip(name.clone())))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        let ids = &this.shell.read(cx).store.space_order;
                        this.sidebar.spaces.press(
                            &press_id,
                            f64::from(f32::from(event.position.x)),
                            ids,
                        );
                    }),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.sidebar.spaces.suppress_click {
                        return;
                    }
                    this.sync_pager(cx);
                    let target = this
                        .shell
                        .read(cx)
                        .store
                        .space_order
                        .iter()
                        .position(|id| *id == click_id);
                    if let Some(target) = target {
                        this.pager_select(target, cx);
                    }
                }))
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .id("dot-morph")
                                .opacity(1. - grown)
                                .scale(1. + grown)
                                .child(
                                    div()
                                        .size(px(DOT))
                                        .rounded_full()
                                        .bg(dot)
                                        .opacity(alpha(if lifted { 0.4 } else { 0.2 }, 0.85))
                                        .group_hover("space-cell", |d| d.opacity(alpha(0.4, 0.85))),
                                ),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .id("glyph-morph")
                                .opacity(grown)
                                .scale(0.4 + 0.6 * grown)
                                .child(
                                    div()
                                        .opacity(alpha(if lifted { 0.75 } else { 0.55 }, 0.95))
                                        .group_hover("space-cell", |d| d.opacity(alpha(0.75, 0.95)))
                                        .child(space_glyph(icon.as_deref(), name, 15., theme)),
                                ),
                        ),
                )
                .when_some(view.sidebar.hints.spaces.get(id), |cell, key| {
                    cell.child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(super::hints::badge(key, 16., theme)),
                    )
                })
                .into_any_element();
            (lifted, cell)
        })
        .collect();
    cells.sort_by_key(|(lifted, _)| *lifted);
    if view.sidebar.spaces.moving(now) {
        window.request_animation_frame();
    }
    super::dev::record(
        || serde_json::json!({"kind":"spaces", "at":now, "window":view.id, "width":left, "position":position, "cells":spaces.iter().zip(&icons).map(|((id, _, _), icon)| serde_json::json!({"id":id,"icon":icon,"grown":view.sidebar.spaces.grow(id,*icon,now,reduced),"offset":view.sidebar.spaces.offset(id,now),"lifted":view.sidebar.spaces.lifted(id)})).collect::<Vec<_>>() }),
    );
    div()
        .h(px(super::FOOTER - 3.))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .relative()
                .w(px(left))
                .h(px(SPACE_CELL))
                .children(cells.into_iter().map(|(_, cell)| cell)),
        )
        .into_any_element()
}

pub fn pointer_move(
    view: &mut BrowserWindow,
    event: &gpui::MouseMoveEvent,
    cx: &mut Context<BrowserWindow>,
) {
    if !view.sidebar.spaces.tracking() {
        return;
    }
    let ids = view.shell.read(cx).store.space_order.clone();
    let mut left = 0.;
    let centres: Vec<_> = ids
        .iter()
        .map(|id| {
            // Reading an existing run preserves its current target during a gesture.
            let grown = view.sidebar.spaces.grown_value(id, crate::motion::now());
            let width =
                f64::from(DOTS_CELL) + f64::from(SPACE_CELL + SPACE_GAP - DOTS_CELL) * grown;
            let centre = left + width / 2.;
            left += width;
            centre
        })
        .collect();
    if view.sidebar.spaces.drag(
        f64::from(f32::from(event.position.x)),
        &ids,
        &centres,
        crate::motion::now(),
        cx.reduce_motion(),
    ) {
        crate::platform::desktop::haptic("alignment");
    }
    if view.sidebar.spaces.dragging() {
        cx.stop_propagation();
        cx.notify();
    }
}

pub fn release(view: &mut BrowserWindow, commit: bool, cx: &mut Context<BrowserWindow>) {
    if !view.sidebar.spaces.tracking() {
        return;
    }
    let ids = view.shell.read(cx).store.space_order.clone();
    let order = view
        .sidebar
        .spaces
        .release(&ids, commit, crate::motion::now(), cx.reduce_motion());
    if let Some(order) = order {
        update_store(&view.shell, cx, |b| b.reorder_spaces(&order));
    }
    cx.notify();
}
