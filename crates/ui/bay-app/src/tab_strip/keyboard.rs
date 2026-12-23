//! The strip under the keyboard: ←→, Home and End move along it, Return and Space open a tab or fold a group, Delete
//! closes, and Escape gives the keyboard back to the page. What it's on is `SidebarState::keyboard_row`, which one bar of
//! tabs has at a time.

use bay_runtime::tab_strip::{Layout, Step, Target, after_closing, lay_out, step};
use gpui::{Context, KeyDownEvent, Modifiers, Window};

use crate::app::update_store;
use crate::window::BrowserWindow;

/// Keeps the keyboard on something the strip has while it's in the strip: the active tab, to start with.
pub(super) fn settle(view: &mut BrowserWindow, row: &Layout, active: &str, window: &Window) {
    let at = &mut view.sidebar.keyboard_row;
    if !view.strip_focus.is_focused(window) {
        *at = None;
    } else if !at.as_deref().is_some_and(|key| row.stop(key).is_some()) {
        *at = row
            .stops
            .iter()
            .find(|stop| stop.target == Target::Tab(active))
            .or(row.stops.first())
            .map(|stop| stop.target.key());
    }
}

pub(super) fn key(
    view: &mut BrowserWindow,
    event: &KeyDownEvent,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) {
    let held = event.keystroke.modifiers;
    if !view.strip_focus.is_focused(window)
        || held.platform
        || held.control
        || held.alt
        || held.shift
    {
        return;
    }
    let go = match event.keystroke.key.as_str() {
        "left" => Some(Step::Back),
        "right" => Some(Step::On),
        "home" => Some(Step::First),
        "end" => Some(Step::Last),
        "enter" | "space" | "backspace" | "delete" => None,
        "escape" => {
            cx.stop_propagation();
            return leave(view, window, cx);
        }
        _ => return,
    };
    cx.stop_propagation();
    let (entries, active) = super::entries(view, None, cx);
    let row = lay_out(&entries, &active, 0., |_| 0.);
    let at = view.sidebar.keyboard_row.clone().unwrap_or_default();
    if let Some(go) = go {
        view.sidebar.keyboard_row = step(&row.stops, &at, go).map(|to| to.key());
        return cx.notify();
    }
    let Some(target) = row.stop(&at).map(|stop| stop.target) else {
        return;
    };
    crate::diagnostics::hit("strip_keyboard_actions");
    let w = view.id.clone();
    match (event.keystroke.key.as_str(), target) {
        ("enter" | "space", Target::Group(id)) => {
            update_store(&view.shell, cx, |b| super::fold(b, id));
        }
        ("enter" | "space", Target::Tab(id)) => {
            crate::sidebar::rows::click_tab(&view.shell, &w, id, Modifiers::default(), cx);
            leave(view, window, cx);
        }
        _ => {
            let next = after_closing(&row.stops, target).map(|to| to.key());
            let gone = next.is_none();
            view.sidebar.keyboard_row = next;
            update_store(&view.shell, cx, |b| {
                b.record_sidebar_edit(Some(&w), |b| match target {
                    Target::Tab(id) => b.close_tab(id),
                    Target::Group(id) => b.close_group(id),
                })
            });
            if gone {
                leave(view, window, cx);
            }
        }
    }
}

fn leave(view: &mut BrowserWindow, window: &mut Window, cx: &mut Context<BrowserWindow>) {
    view.sidebar.keyboard_row = None;
    window.focus(&view.focus_handle_for_page(cx), cx);
    cx.notify();
}
