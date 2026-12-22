//! One pane menu for the focused toolbar, the command bar and the keyboard. Menu answers are
//! scoped to the exact window, active tab and split that showed the menu.
use bay_runtime::{
    layout::drop::merge, sharing::collections::CollectionSource, sidebar::DragSource,
};
use bay_state::{
    Browser,
    store::{MAX_SPLIT_PANES, OpenPane, SplitSide},
};
use bay_theme::Theme;
use bay_widgets::{MenuItem, color};
use gpui::{AnyElement, App, MouseButton, WindowHandle, div, prelude::*, px};

use super::split_drop::{commit, metric};
use crate::{
    app::update_store,
    sidebar::{SidebarDrag, tab_title},
    window::BrowserWindow,
};

pub(super) fn button(view: &BrowserWindow, theme: &Theme, tab: &str) -> AnyElement {
    let id = tab.to_owned();
    let drag = SidebarDrag {
        window_id: view.id.clone(),
        source: DragSource::Tabs {
            ids: vec![id.clone()],
            tile: false,
            split: false,
        },
    };
    let shell = view.shell.clone();
    let w = view.id.clone();
    super::toolbar_button("toolbar-split-menu", "rectangle.split.2x1", theme, true, 0.)
        .relative()
        .left_0()
        .top_0()
        .bg(color(&theme.toolbar_hover))
        .aria_label("Split View actions")
        .tooltip(bay_widgets::tooltip(
            "Split View actions · Drag to swap or detach",
        ))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_drag(drag, move |_, _, window, cx| {
            crate::motion::prepare_drag(shell.read(cx), &w, window);
            cx.new(|_| super::NoPreview)
        })
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            open(window.window_handle(), id.clone(), cx);
        })
        .into_any_element()
}

/// Short title strip for the sidebar-address layout. It participates in layout, so no control
/// covers a site's content, the caption buttons or the resize divider.
pub(super) fn header(
    view: &BrowserWindow,
    theme: &Theme,
    tab: &bay_state::model::Tab,
    geometry: &super::ToolbarGeometry,
    focused: bool,
) -> AnyElement {
    let leading = if geometry.toolbar {
        // The first available navigation button already accounts for traffic lights.
        (geometry.back - super::TOOLBAR_BUTTON_MID).max(8.)
    } else {
        geometry.url_left
    };
    let trailing = geometry.caption_room + if geometry.sidebar_button_end { 40. } else { 8. };
    div()
        .relative()
        .h(px(super::TOOLBAR_HEIGHT))
        .w_full()
        .flex_none()
        .flex()
        .items_center()
        .pl(px(leading + 4.))
        .pr(px(trailing))
        .when_some(geometry.sidebar_button, |d, center| {
            d.child(super::sidebar_toggle(
                view,
                theme,
                "toolbar-sidebar",
                "sidebar.left",
                center,
            ))
        })
        .when(geometry.sidebar_button_end, |d| {
            d.child(
                super::sidebar_toggle(view, theme, "toolbar-sidebar-end", "sidebar.right", 0.)
                    .left_auto()
                    .right(px(8. + geometry.caption_room)),
            )
        })
        .gap(px(6.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(12.))
                .text_color(color(if focused {
                    &theme.text_primary
                } else {
                    &theme.text_secondary
                }))
                .child(tab_title(tab)),
        )
        .when(focused, |d| d.child(button(view, theme, &tab.id)))
        .into_any_element()
}

const SIDES: [(SplitSide, &str); 4] = [
    (SplitSide::Left, "Left"),
    (SplitSide::Right, "Right"),
    (SplitSide::Top, "Above"),
    (SplitSide::Bottom, "Below"),
];

fn items(b: &Browser, w: &str, tab: &str, size: (f64, f64)) -> Vec<MenuItem> {
    let split = b.split_of(tab);
    let full = split.is_some_and(|s| s.tab_ids.len() >= MAX_SPLIT_PANES);
    let horizontal = split.is_none_or(|s| s.orientation == "horizontal");
    let mut items = vec![];
    if let Some(split) = split {
        let index = split.tab_ids.iter().position(|id| id == tab).unwrap_or(0);
        let others = split
            .tab_ids
            .iter()
            .enumerate()
            .filter(|(_, id)| id.as_str() != tab)
            .filter_map(|(i, id)| {
                Some(MenuItem::action(
                    format!("swap:{i}"),
                    tab_title(b.tabs.get(id)?),
                ))
            })
            .collect();
        items.push(MenuItem::submenu("Swap Pane With", others).symbol("arrow.left.arrow.right"));
        let (before, after) = if split.stack.is_some() {
            ("Move Pane Earlier", "Move Pane Later")
        } else if horizontal {
            ("Move Pane Left", "Move Pane Right")
        } else {
            ("Move Pane Up", "Move Pane Down")
        };
        items.push(MenuItem::action("before", before).enabled(index > 0));
        items.push(MenuItem::action("after", after).enabled(index + 1 < split.tab_ids.len()));
        items.push(
            MenuItem::action("detach", "Detach Pane to Tab").symbol("rectangle.split.2x1.slash"),
        );
        items.push(MenuItem::separator());
    }
    if !full {
        let choices: Vec<_> = b
            .visible_tab_ids(w, None)
            .into_iter()
            .filter_map(|id| {
                let sides: Vec<_> = SIDES
                    .iter()
                    .enumerate()
                    .filter_map(|(i, &(side, label))| {
                        merge(b, w, &id, tab, side, size)?;
                        Some(MenuItem::action(format!("merge:{i}:{id}"), label))
                    })
                    .collect();
                if sides.is_empty() {
                    return None;
                }
                Some(MenuItem::submenu(tab_title(b.tabs.get(&id)?), sides))
            })
            .collect();
        if !choices.is_empty() {
            items.push(MenuItem::submenu("Split With Tab", choices).symbol("rectangle.split.2x1"));
        }
        items.push(MenuItem::action(
            "add",
            if horizontal {
                "Add Right Split"
            } else {
                "Add Bottom Split"
            },
        ));
        items.push(MenuItem::action(
            "cross",
            if horizontal {
                "Add Bottom Split"
            } else {
                "Add Right Split"
            },
        ));
    }
    if split.is_some() {
        items.push(MenuItem::action("flip", "Flip Split View"));
        items.push(MenuItem::action(
            "convert",
            if horizontal {
                "Convert to Vertical Split View"
            } else {
                "Convert to Horizontal Split View"
            },
        ));
        if !b.windows[w].incognito {
            items
                .push(MenuItem::action("share", "Share Split View…").symbol("square.and.arrow.up"));
        }
        items.push(MenuItem::action("separate", "Separate All Tabs"));
        items.push(MenuItem::separator());
        items.push(MenuItem::action("close", "Close Pane").symbol("xmark"));
    }
    items
}

pub(crate) fn open(origin: gpui::AnyWindowHandle, tab: String, cx: &mut App) {
    let Some(handle) = origin.downcast::<BrowserWindow>() else {
        return;
    };
    cx.defer(move |cx| {
        let Ok(view) = handle.read(cx) else { return };
        let shell = view.shell.read(cx);
        let b = &shell.store;
        let w = view.id.clone();
        if b.active_tab_id_ref(&w, None) != Some(tab.as_str())
            || shell.pages_fullscreen(&tab)
            || b.shown_peek(&w).is_some()
        {
            return;
        }
        let Some(parent) = shell.menu_parent(&w) else {
            return;
        };
        let split = b.split_of(&tab).cloned();
        let choices = items(b, &w, &tab, view.card_size);
        parent.show(choices, cx, move |answer, cx| {
            let Ok(view) = handle.read(cx) else { return };
            let shell = view.shell.clone();
            let size = view.card_size;
            let b = &shell.read(cx).store;
            if b.active_tab_id_ref(&w, None) != Some(tab.as_str())
                || b.split_of(&tab) != split.as_ref()
                || b.shown_peek(&w).is_some()
            {
                return;
            }
            focus_page(handle, cx);
            let Ok(Some(choice)) = answer else { return };
            if choice == "share" {
                if let Some(split) = split {
                    crate::sharing::share_collection(
                        &crate::library_host::host(&shell),
                        &w,
                        CollectionSource::Split(split.id),
                        cx,
                    );
                }
                return;
            }
            update_store(&shell, cx, |b| apply(b, &w, &tab, size, &choice));
        });
    });
}

fn focus_page(handle: WindowHandle<BrowserWindow>, cx: &mut App) {
    let _ = handle.update(cx, |view, window, cx| {
        if window.is_window_active()
            && !view
                .shell
                .read(cx)
                .store
                .window_ui
                .get(&view.id)
                .is_some_and(|ui| ui.panel.open)
        {
            window.focus(&view.focus_handle_for_page(cx), cx);
        }
    });
}

fn apply(b: &mut Browser, w: &str, tab: &str, size: (f64, f64), choice: &str) {
    if let Some((side, source)) = choice
        .strip_prefix("merge:")
        .and_then(|s| s.split_once(':'))
    {
        if let Some(&(side, _)) = side.parse::<usize>().ok().and_then(|i| SIDES.get(i))
            && let Some(plan) = merge(b, w, source, tab, side, size)
        {
            commit(b, w, plan);
        }
        return;
    }
    b.record_sidebar_edit(Some(w), |b| {
        let split = b.split_of(tab).cloned();
        if matches!(choice, "add" | "cross") {
            let horizontal = split.is_none_or(|s| s.orientation == "horizontal");
            let side = if horizontal == (choice == "add") {
                SplitSide::Right
            } else {
                SplitSide::Bottom
            };
            let _ = crate::feature_metrics::split(
                b,
                "card",
                w,
                OpenPane {
                    anchor_tab_id: Some(tab.into()),
                    side,
                    ..Default::default()
                },
            );
            return;
        }
        let Some(split) = split else { return };
        match choice {
            "flip" => b.flip_split(&split.id),
            "convert" => b.toggle_split_orientation(&split.id),
            "separate" => b.separate_split(&split.id),
            "detach" => {
                b.remove_tab_from_split(tab);
                metric(b, w, "split_detached");
            }
            "close" => {
                b.close_pane(w, tab);
                metric(b, w, "split_pane_closed");
            }
            _ => {
                let Some(index) = split.tab_ids.iter().position(|id| id == tab) else {
                    return;
                };
                let to = match choice {
                    "before" => index.checked_sub(1),
                    "after" => index.checked_add(1),
                    _ => choice.strip_prefix("swap:").and_then(|s| s.parse().ok()),
                };
                if let Some(to) = to.filter(|&i| i < split.tab_ids.len() && i != index) {
                    b.move_pane(tab, to as isize - index as isize);
                    metric(b, w, "split_reordered");
                }
            }
        }
    });
}
