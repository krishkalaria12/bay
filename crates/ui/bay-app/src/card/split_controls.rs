//! One pane menu for the focused toolbar, the command bar and the keyboard. Menu answers are
//! scoped to the exact window, active tab and split that showed the menu.
use bay_runtime::{
    layout::{drop::merge, toolbar::Plan},
    sharing::collections::CollectionSource,
    sidebar::DragSource,
};
use bay_state::{
    Browser,
    store::{MAX_SPLIT_PANES, OpenPane, SplitSide},
};
use bay_theme::Theme;
use bay_theme::design::{Roles, TextRole};
use bay_widgets::MenuItem;
use bay_widgets::ui::{IconButton, IconButtonSize, text};
use gpui::{AnyElement, App, MouseButton, WindowHandle, div, prelude::*, px};

use super::split_drop::{commit, metric};
use crate::{
    app::update_store,
    sidebar::{SidebarDrag, tab_title},
    window::BrowserWindow,
};

/// The active pane's menu, which is also what the pane is dragged by.
pub(super) fn button(
    view: &BrowserWindow,
    r: &Roles,
    tab: &str,
    size: IconButtonSize,
    cx: &App,
) -> AnyElement {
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
    let b = &view.shell.read(cx).store;
    let name = b.split_of(tab).map_or_else(
        || "Split View Actions".to_owned(),
        |split| {
            let panes = split
                .tab_ids
                .iter()
                .enumerate()
                .filter_map(|(index, id)| {
                    let title = bay_runtime::sidebar::pane_name(b, b.tabs.get(id)?);
                    let active = if id == tab { " (active)" } else { "" };
                    Some(format!("{}. {title}{active}", index + 1))
                })
                .collect::<Vec<_>>()
                .join("\n");
            format!("Split View Actions · Drag to swap or detach\n{panes}")
        },
    );
    let menu = IconButton::new("toolbar-split-menu", "rectangle.split.2x1", name, r)
        .size(size)
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            // Let go over itself, a drag is no click.
            if !cx.has_active_drag() {
                open(window.window_handle(), id.clone(), cx);
            }
        });
    div()
        .id("toolbar-split-drag")
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_drag(drag, move |_, _, window, cx| {
            crate::motion::prepare_drag(shell.read(cx), &w, window);
            cx.new(|_| super::NoPreview)
        })
        .child(menu)
        .into_any_element()
}

/// Short title strip for the sidebar-address layout and a pane too narrow for an address. It participates in layout, so
/// no control covers a site's content, the caption buttons or the resize divider.
pub(super) fn header(
    view: &BrowserWindow,
    theme: &Theme,
    plan: &Plan,
    tab: &bay_state::model::Tab,
    focused: bool,
    cx: &App,
) -> AnyElement {
    let r = &crate::site::toolbar_roles(theme, &tab.url);
    let ink = if focused { r.text } else { r.text_second };
    div()
        .relative()
        .h(px(super::TOOLBAR_HEIGHT))
        .w_full()
        .flex_none()
        .flex()
        .items_center()
        .pl(px(plan.address))
        .children(super::sidebar_toggle(view, r, plan))
        .child(
            text(TextRole::Support, ink, tab_title(tab))
                .id("split-title")
                .tooltip(bay_widgets::tooltip(bay_runtime::sidebar::pane_name(
                    &view.shell.read(cx).store,
                    tab,
                )))
                .w(px(plan.address_width))
                .truncate(),
        )
        .children(super::split_button(view, r, plan, &tab.id, cx))
        .into_any_element()
}

const SIDES: [(SplitSide, &str); 4] = [
    (SplitSide::Left, "Left"),
    (SplitSide::Right, "Right"),
    (SplitSide::Top, "Above"),
    (SplitSide::Bottom, "Below"),
];

/// The native menu rejects the entire tree for a single title over 4096 UTF-8
/// bytes. Keep the distinguishing suffix and allow for the pane number.
fn menu_title(name: String) -> String {
    let name = name.replace(['\0', '\n', '\r'], " ");
    if name.len() <= 4080 {
        return name;
    }
    let start = name.floor_char_boundary(2038);
    let end = name.ceil_char_boundary(name.len() - 2038);
    format!("{}…{}", &name[..start], &name[end..])
}

fn items(b: &Browser, w: &str, tab: &str, size: (f64, f64)) -> Vec<MenuItem> {
    let split = b.split_of(tab);
    let full = split.is_some_and(|s| s.tab_ids.len() >= MAX_SPLIT_PANES);
    let horizontal = split.is_none_or(|s| s.orientation == "horizontal");
    let mut items = vec![];
    if let Some(split) = split {
        let index = split.tab_ids.iter().position(|id| id == tab).unwrap_or(0);
        let panes = split
            .tab_ids
            .iter()
            .enumerate()
            .filter_map(|(i, id)| {
                let title = bay_runtime::sidebar::pane_name(b, b.tabs.get(id)?);
                Some(
                    MenuItem::action(
                        format!("focus:{i}"),
                        format!("{}. {}", i + 1, menu_title(title)),
                    )
                    .checked(id == tab),
                )
            })
            .collect();
        items.push(MenuItem::submenu("Switch to Pane", panes));
        let others = split
            .tab_ids
            .iter()
            .enumerate()
            .filter(|(_, id)| id.as_str() != tab)
            .filter_map(|(i, id)| {
                Some(MenuItem::action(
                    format!("swap:{i}"),
                    menu_title(bay_runtime::sidebar::pane_name(b, b.tabs.get(id)?)),
                ))
            })
            .collect();
        items.push(MenuItem::submenu("Swap Pane With", others).symbol("arrow.left.arrow.right"));
        let (before, after) = if !split.stacks.is_empty() {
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
                Some(MenuItem::submenu(
                    menu_title(tab_title(b.tabs.get(&id)?)),
                    sides,
                ))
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
            let Ok(Some(choice)) = answer else {
                return focus_page(handle, cx);
            };
            if choice == "share" {
                focus_page(handle, cx);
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
            focus_page(handle, cx);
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
    if let Some(index) = choice
        .strip_prefix("focus:")
        .and_then(|n| n.parse::<usize>().ok())
    {
        if let Some(id) = b
            .split_of(tab)
            .and_then(|split| split.tab_ids.get(index))
            .cloned()
        {
            b.activate(&id, Some(w));
        }
        return;
    }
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

#[cfg(test)]
mod tests {
    #[test]
    fn native_pane_title_preserves_unicode_and_the_distinguishing_address() {
        let long = format!("Report\n{} — docs.example/2", "📄".repeat(2000));
        let title = super::menu_title(long);
        assert!(title.starts_with("Report 📄"));
        assert!(title.ends_with("docs.example/2"));
        assert!(format!("1. {title}").len() <= 4096);
    }
}
