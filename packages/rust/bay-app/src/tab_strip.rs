//! The top tab strip (components/tabStrip/TabStrip.tsx TopTabStrip), for windows that show tabs on top: the
//! Essentials in a dock, then the tabs, groups (their chip, then their members; a collapsed one shows its shown tab) and
//! splits, a New Tab button, and the Downloads button at the end. Tabs share the width, as Chrome's, from 173 pt down to
//! a favicon's room. The traffic lights centre on the strip's middle.

use bay_state::store::StripEntry;
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, Context, Div, MouseButton, Role, SharedString, Stateful, Window, div, img,
    prelude::*, px, rgb,
};

use crate::app::update_store;
use crate::sidebar::tab_title;
use crate::tokens::group_color;
use crate::window::{BrowserWindow, layout};

const STRIP_MID: f32 = 21.;
const ITEM_HEIGHT: f32 = 32.;
const PINNED_CELL: f32 = 34.;
const PINNED_SPACING: f32 = 2.;
const DOCK_GAP: f32 = 4.5;
const MIN_CHIP: f32 = 28.;
const COMPACT_CHIP: f32 = 72.;
const MAX_CHIP: f32 = 173.;
const GAP: f32 = 4.;
/// The traffic lights' room: the first item starts 8 pt after the zoom button.
const LIGHTS_ROOM: f32 = 78.;
const DOWNLOADS_BOX: f32 = 34.;
pub const LIGHTS_CENTER: (f64, f64) = (20.75, 20.75);

pub fn render(
    view: &BrowserWindow,
    theme: &Theme,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let width = f32::from(window.viewport_size().width);
    let left = LIGHTS_ROOM + 8.;
    let right = DOWNLOADS_BOX + 16.;
    let page_width = (width - left - right).max(1.);
    let items = page_items(view, theme, None, window, cx);
    let offset = view.motion.pager_offset();
    let row = |items: Vec<AnyElement>| {
        div()
            .id("strip-page-items")
            .size_full()
            .flex()
            .gap(px(GAP))
            .overflow_x_scroll()
            .children(items)
    };
    let mut pages = div().relative().size_full().overflow_hidden().child(
        div()
            .id("strip-current")
            .absolute()
            .top_0()
            .bottom_0()
            .w(px(page_width))
            .left(px(-offset as f32 * page_width))
            .child(row(items)),
    );
    if offset.abs() > 0.001 {
        let neighbours: Vec<(isize, String)> = {
            let b = &view.shell.read(cx).store;
            [-1isize, 1]
                .into_iter()
                .filter(|d| (offset - *d as f64).abs() < 1.)
                .filter_map(|d| {
                    view.motion
                        .pager
                        .selected
                        .checked_add_signed(d)
                        .and_then(|i| b.space_order.get(i))
                        .map(|id| (d, id.clone()))
                })
                .collect()
        };
        for (d, space) in neighbours {
            let neighbour_theme = view.space_theme(&space, window, cx);
            let items = page_items(view, &neighbour_theme, Some(&space), window, cx);
            pages = pages.child(
                div()
                    .id(SharedString::from(format!("strip-page-{space}")))
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .w(px(page_width))
                    .left(px((d as f32 - offset as f32) * page_width))
                    .child(row(items)),
            );
        }
    }
    let shell_dl = view.shell.clone();
    let w_dl = view.id.clone();
    div()
        .id("tab-strip")
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(layout::TOP_STRIP_HEIGHT))
        .role(Role::TabList)
        .aria_label("Tabs")
        .on_mouse_down(MouseButton::Left, |event, window, _| {
            if event.click_count == 2 {
                window.zoom_window();
            } else {
                window.start_window_move();
            }
        })
        .on_scroll(cx.listener(|this, event: &gpui::ScrollEvent, _, cx| this.swipe(event, cx)))
        .child(
            div()
                .id("strip-items")
                .absolute()
                .left(px(left))
                .right(px(right))
                .top_0()
                .bottom_0()
                .child(pages),
        )
        .child(
            div()
                .id("strip-downloads")
                .absolute()
                .right(px(8.))
                .top(px(STRIP_MID - DOWNLOADS_BOX / 2.))
                .size(px(DOWNLOADS_BOX))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(10.))
                .role(Role::Button)
                .aria_label("Downloads")
                .hover(|b| b.bg(color(&theme.toolbar_hover)))
                .child(
                    Icon::new("arrow.down.circle")
                        .size(16.)
                        .color(color(&theme.icon)),
                )
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    let w = w_dl.clone();
                    update_store(&shell_dl, cx, |b| {
                        let open = b.window_ui.get(&w).is_some_and(|ui| ui.downloads_open);
                        b.set_downloads_open(&w, !open);
                    });
                }),
        )
        .into_any_element()
}

fn page_items(
    view: &BrowserWindow,
    theme: &Theme,
    space: Option<&str>,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> Vec<AnyElement> {
    let (entries, active, split_names) = {
        let b = &view.shell.read(cx).store;
        let entries = b.strip_entries(&view.id, space);
        let names: Vec<String> = entries
            .iter()
            .map(|e| match e {
                StripEntry::Split { tab_ids, .. } => tab_ids
                    .iter()
                    .filter_map(|t| b.tabs.get(t))
                    .map(tab_title)
                    .collect::<Vec<_>>()
                    .join("  |  "),
                _ => String::new(),
            })
            .collect();
        (
            entries,
            b.active_tab_id(&view.id, space).unwrap_or_default(),
            names,
        )
    };
    let width = f32::from(window.viewport_size().width);
    let left = LIGHTS_ROOM + 8.;
    let right = DOWNLOADS_BOX + 16.;
    let page_width = (width - left - right).max(0.);
    let pinned: Vec<String> = entries
        .iter()
        .filter_map(|e| {
            if let StripEntry::Pinned(id) = e {
                Some(id.clone())
            } else {
                None
            }
        })
        .collect();
    let dock_width = if pinned.is_empty() {
        0.
    } else {
        pinned.len() as f32 * (PINNED_CELL + PINNED_SPACING) - PINNED_SPACING + DOCK_GAP
    };
    // A collapsed group shows only its shown tab; a split takes two tabs' room.
    let mut units = 0.;
    let mut collapsed: Option<String> = None;
    for e in &entries {
        match e {
            StripEntry::Group { id, collapsed: c } => collapsed = c.then(|| id.clone()),
            StripEntry::Tab { id, group } if group.is_some() && *group == collapsed => {
                units += if *id == active { 1. } else { 0. }
            }
            StripEntry::Tab { .. } => units += 1.,
            StripEntry::Split { tab_ids, .. } => units += tab_ids.len().min(2) as f32,
            StripEntry::Pinned(_) => {}
        }
    }
    let groups = entries
        .iter()
        .filter(|e| matches!(e, StripEntry::Group { .. }))
        .count() as f32;
    let free = page_width - dock_width - ITEM_HEIGHT - GAP * (units + groups) - groups * 90.;
    let chip = if units > 0. {
        (free / units).clamp(MIN_CHIP, MAX_CHIP)
    } else {
        MAX_CHIP
    };

    let mut items: Vec<AnyElement> = Vec::new();
    if !pinned.is_empty() {
        items.push(
            div()
                .h(px(ITEM_HEIGHT))
                .mt(px(STRIP_MID - ITEM_HEIGHT / 2.))
                .mr(px(DOCK_GAP))
                .flex()
                .gap(px(PINNED_SPACING))
                .children(
                    pinned
                        .iter()
                        .map(|id| pinned_cell(view, theme, id, *id == active, cx))
                        .collect::<Vec<_>>(),
                )
                .into_any_element(),
        );
    }
    let mut collapsed: Option<String> = None;
    for (i, e) in entries.iter().enumerate() {
        match e {
            StripEntry::Pinned(_) => {}
            StripEntry::Group { id, collapsed: c } => {
                collapsed = c.then(|| id.clone());
                items.push(group_chip(view, theme, id, *c, cx));
            }
            StripEntry::Tab { id, group } => {
                if group.is_some() && *group == collapsed && *id != active {
                    continue;
                }
                items.push(tab_chip(
                    view,
                    theme,
                    id,
                    chip,
                    *id == active,
                    group.is_some(),
                    cx,
                ));
            }
            StripEntry::Split { tab_ids, .. } => {
                let shown = tab_ids.contains(&active);
                let first = tab_ids.first().cloned().unwrap_or_default();
                items.push(split_chip(
                    view,
                    theme,
                    &first,
                    &split_names[i],
                    chip * tab_ids.len().min(2) as f32,
                    shown,
                ));
            }
        }
    }
    let shell_new = view.shell.clone();
    let w_new = view.id.clone();
    items.push(
        div()
            .id("strip-new-tab")
            .size(px(ITEM_HEIGHT))
            .mt(px(STRIP_MID - ITEM_HEIGHT / 2.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(9.))
            .role(Role::Button)
            .aria_label("New Tab")
            .hover(|b| b.bg(color(&theme.tab_hover)))
            .child(Icon::new("plus").size(14.).color(color(&theme.icon)))
            .on_click(move |_, _, cx| {
                let w = w_new.clone();
                update_store(&shell_new, cx, |b| b.open_new_tab_panel(&w, None));
            })
            .into_any_element(),
    );
    items
}

fn favicon(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    size: f32,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let (profile, url, icon) = {
        let b = &view.shell.read(cx).store;
        match b.tabs.get(tab_id) {
            Some(t) => (
                b.engine_profile(&t.space_id),
                t.url.clone(),
                t.favicon.clone(),
            ),
            None => return div().into_any_element(),
        }
    };
    let image = view.shell.update(cx, |shell, _| {
        shell.engine.favicon(&profile, &url, icon.as_deref())
    });
    let icon = match image {
        Some(image) => img(image).size(px(size)).rounded(px(3.)).into_any_element(),
        None => Icon::new(if url.is_empty() {
            "plus.square.dashed"
        } else {
            "globe"
        })
        .size(size - 2.)
        .color(color(&theme.icon))
        .into_any_element(),
    };
    let Some(mark) = crate::page_engines::view::mark(view.shell.read(cx), theme, tab_id, size)
    else {
        return icon;
    };
    div()
        .relative()
        .size(px(size))
        .flex()
        .items_center()
        .justify_center()
        .child(icon)
        .child(mark)
        .into_any_element()
}

fn chip_frame(id: SharedString, width: f32, selected: bool, theme: &Theme) -> Stateful<Div> {
    div()
        .id(id)
        .group("strip-chip")
        .w(px(width))
        .h(px(ITEM_HEIGHT))
        .mt(px(STRIP_MID - ITEM_HEIGHT / 2.))
        .px(px(8.))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(7.))
        .rounded(px(9.))
        .text_size(px(12.5))
        .text_color(color(&theme.text_tab))
        .role(Role::Tab)
        .when(selected, |c| {
            c.bg(color(&theme.tab_selected))
                .text_color(color(&theme.tab_selected_text))
                .shadow_sm()
        })
        .when(!selected, |c| c.hover(|c| c.bg(color(&theme.tab_hover))))
}

fn tab_chip(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    width: f32,
    selected: bool,
    in_group: bool,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let title = view
        .shell
        .read(cx)
        .store
        .tabs
        .get(tab_id)
        .map(tab_title)
        .unwrap_or_default();
    let compact = width < COMPACT_CHIP;
    let icon = favicon(view, theme, tab_id, 16., cx);
    let icon = crate::media::badged(icon, view.shell.read(cx), tab_id, 16., false, theme.dark);
    let (activate, close) = (view.shell.clone(), view.shell.clone());
    let (t1, t2, w) = (tab_id.to_owned(), tab_id.to_owned(), view.id.clone());
    chip_frame(
        SharedString::from(format!("strip:{tab_id}")),
        width,
        selected,
        theme,
    )
    .when(compact, |c| c.justify_center().px(px(0.)))
    .when(in_group, |c| c.opacity(0.95))
    .aria_label(SharedString::from(title.clone()))
    .child(
        div()
            .size(px(16.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .child(icon),
    )
    .when(!compact, |c| {
        c.child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(SharedString::from(title)),
        )
        .child(
            div()
                .id(SharedString::from(format!("strip-close:{tab_id}")))
                .size(px(18.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .invisible()
                .when(selected, |b| b.visible())
                .group_hover("strip-chip", |b| b.visible())
                .hover(|b| b.bg(color(&theme.toolbar_hover)))
                .role(Role::Button)
                .aria_label("Close Tab")
                .child(Icon::new("xmark").size(9.).color(color(&theme.icon)))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    let t = t2.clone();
                    update_store(&close, cx, |b| b.close_tab(&t));
                }),
        )
    })
    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    .on_click(move |_, _, cx| {
        let (t, w) = (t1.clone(), w.clone());
        update_store(&activate, cx, |b| b.activate(&t, Some(&w)));
    })
    .on_mouse_down(MouseButton::Middle, {
        let shell = view.shell.clone();
        let tab = tab_id.to_owned();
        move |_, _, cx| {
            let t = tab.clone();
            update_store(&shell, cx, |b| b.close_tab(&t));
        }
    })
    .into_any_element()
}

fn pinned_cell(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    selected: bool,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let icon = favicon(view, theme, tab_id, 16., cx);
    let icon = crate::media::badged(icon, view.shell.read(cx), tab_id, 16., false, theme.dark);
    let shell = view.shell.clone();
    let (t, w) = (tab_id.to_owned(), view.id.clone());
    div()
        .id(SharedString::from(format!("strip-pinned:{tab_id}")))
        .w(px(PINNED_CELL))
        .h(px(ITEM_HEIGHT))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(9.))
        .role(Role::Tab)
        .when(selected, |c| c.bg(color(&theme.tab_selected)).shadow_sm())
        .when(!selected, |c| c.hover(|c| c.bg(color(&theme.tab_hover))))
        .child(icon)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            let (t, w) = (t.clone(), w.clone());
            update_store(&shell, cx, |b| b.activate(&t, Some(&w)));
        })
        .into_any_element()
}

fn group_chip(
    view: &BrowserWindow,
    _theme: &Theme,
    group_id: &str,
    collapsed: bool,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let (name, hex) = {
        let b = &view.shell.read(cx).store;
        let Some(g) = b.groups.get(group_id) else {
            return div().into_any_element();
        };
        (
            b.group_label(g),
            g.color.as_deref().and_then(group_color).unwrap_or(0x8e8e93),
        )
    };
    let shell = view.shell.clone();
    let id = group_id.to_owned();
    div()
        .id(SharedString::from(format!("strip-group:{group_id}")))
        .h(px(24.))
        .mt(px(STRIP_MID - 12.))
        .ml(px(3.5))
        .px(px(9.))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(5.))
        .rounded(px(7.))
        .bg(rgb(hex))
        .text_size(px(12.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(gpui::white())
        .role(Role::Button)
        .aria_label(SharedString::from(format!(
            "{name}, {}",
            if collapsed { "collapsed" } else { "expanded" }
        )))
        .child(SharedString::from(name))
        .when(collapsed, |c| {
            c.child(
                Icon::new("chevron.right")
                    .size(8.)
                    .color(gpui::white().into()),
            )
        })
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            let patch = bay_state::store::GroupPatch {
                collapsed: Some(!collapsed),
                ..Default::default()
            };
            let g = id.clone();
            update_store(&shell, cx, |b| b.update_group(&g, patch));
        })
        .into_any_element()
}

fn split_chip(
    view: &BrowserWindow,
    theme: &Theme,
    first: &str,
    names: &str,
    width: f32,
    selected: bool,
) -> AnyElement {
    let shell = view.shell.clone();
    let (t, w) = (first.to_owned(), view.id.clone());
    chip_frame(
        SharedString::from(format!("strip-split:{first}")),
        width,
        selected,
        theme,
    )
    .aria_label(SharedString::from(names.to_owned()))
    .child(
        Icon::new("rectangle.split.2x1")
            .size(13.)
            .color(color(&theme.icon)),
    )
    .child(
        div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .child(SharedString::from(names.to_owned())),
    )
    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    .on_click(move |_, _, cx| {
        let (t, w) = (t.clone(), w.clone());
        update_store(&shell, cx, |b| b.activate(&t, Some(&w)));
    })
    .into_any_element()
}
