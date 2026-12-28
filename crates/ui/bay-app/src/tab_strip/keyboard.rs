//! The strip under the keyboard: ←→, Home and End move along it, Return and Space open a tab or fold a group, Delete
//! closes, M mutes, ⌘Return goes back to a pinned tab's page, Shift-F10 opens the menu, and Escape gives the keyboard
//! back to the page. What it's on is `SidebarState::keyboard_row`, which one bar of tabs has at a time.

use std::cell::Cell;

use bay_runtime::tab_strip::{Layout, Step, Target, after_closing, lay_out, step};
use gpui::{
    Bounds, Context, IntoElement, KeyDownEvent, Keystroke, Modifiers, Pixels, Styled, Window,
    canvas,
};

use crate::app::update_store;
use crate::window::BrowserWindow;

thread_local! {
    /// Where the outline was last drawn: what the keyboard's menu opens at.
    static OUTLINE: Cell<Option<Bounds<Pixels>>> = const { Cell::new(None) };
}

/// Notes where the outline it's put in is drawn.
pub(super) fn frame() -> impl IntoElement {
    canvas(|bounds, _, _| OUTLINE.set(Some(bounds)), |_, _, _, _| {})
        .absolute()
        .inset_0()
}

/// What a key does to the tab or group the keyboard is on.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    Go(Step),
    Open,
    Close,
    Mute,
    BackToPin,
    Menu,
    Leave,
}

/// `secondary` is what a shortcut's key is held with: ⌘ on a Mac, Ctrl elsewhere.
fn act(stroke: &Keystroke, secondary: Modifiers) -> Option<Act> {
    // A Mac's arrow keys say fn is held.
    let held = Modifiers {
        function: false,
        ..stroke.modifiers
    };
    let key = stroke.key.as_str();
    if !held.modified() {
        return Some(match key {
            "left" => Act::Go(Step::Back),
            "right" => Act::Go(Step::On),
            "home" => Act::Go(Step::First),
            "end" => Act::Go(Step::Last),
            "enter" | "space" => Act::Open,
            "backspace" | "delete" => Act::Close,
            "m" => Act::Mute,
            "menu" => Act::Menu,
            "escape" => Act::Leave,
            _ => return None,
        });
    }
    match key {
        "enter" if held == secondary => Some(Act::BackToPin),
        "enter" if held == Modifiers::control() => Some(Act::Menu),
        "f10" if held == Modifiers::shift() => Some(Act::Menu),
        _ => None,
    }
}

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
    if !view.strip_focus.is_focused(window) {
        return;
    }
    let Some(act) = act(&event.keystroke, Modifiers::secondary_key(cx)) else {
        return;
    };
    cx.stop_propagation();
    if act == Act::Leave {
        return leave(view, window, cx);
    }
    let (entries, active) = super::entries(view, None, cx);
    let row = lay_out(&entries, &active, 0., |_| 0.);
    let at = view.sidebar.keyboard_row.clone().unwrap_or_default();
    if let Act::Go(go) = act {
        view.sidebar.keyboard_row = step(&row.stops, &at, go).map(|to| to.key());
        return cx.notify();
    }
    let Some(target) = row.stop(&at).map(|stop| stop.target) else {
        return;
    };
    if crate::feature_metrics::counted(&view.shell.read(cx).store, &view.id) {
        crate::diagnostics::hit("strip_keyboard_actions");
    }
    let (shell, w) = (view.shell.clone(), view.id.clone());
    match (act, target) {
        (Act::Open, Target::Group(id)) => update_store(&shell, cx, |b| super::fold(b, id)),
        (Act::Open, Target::Tab(id)) => {
            crate::sidebar::rows::click_tab(&shell, &w, id, Modifiers::default(), cx);
            leave(view, window, cx);
        }
        (Act::Mute, target) => update_store(&shell, cx, |b| toggle_mute(b, target)),
        (Act::BackToPin, Target::Tab(id)) => crate::prompts::pin_home(id, &w, cx),
        (Act::Menu, target) => {
            let below = OUTLINE.get().map(|outline| outline.bottom_left());
            bay_platform::menus::open_at(
                below.map(|point| point * window.interface_scale()),
                || match target {
                    Target::Tab(id) => crate::sidebar::menus::tab_menu(&shell, &w, id, cx),
                    Target::Group(id) => crate::sidebar::menus::group_menu(&shell, &w, id, cx),
                },
            );
        }
        (Act::Close, target) => {
            let next = after_closing(&row.stops, target).map(|to| to.key());
            let gone = next.is_none();
            view.sidebar.keyboard_row = next;
            update_store(&shell, cx, |b| {
                b.record_sidebar_edit(Some(&w), |b| match target {
                    Target::Tab(id) => bay_runtime::sidebar::close_tab_target(b, &w, id),
                    Target::Group(id) => b.close_group(id),
                })
            });
            if gone {
                leave(view, window, cx);
            }
        }
        (Act::BackToPin, Target::Group(_)) | (Act::Go(_) | Act::Leave, _) => {}
    }
}

/// A tab's site, or every tab of a group: silent unless all of it already is.
fn toggle_mute(b: &mut bay_state::Browser, target: Target) {
    let muted = |b: &bay_state::Browser, id: &str| b.tabs.get(id).is_some_and(|t| t.muted);
    match target {
        Target::Tab(id) => b.set_site_muted(id, !muted(b, id)),
        Target::Group(id) => {
            let Some(tabs) = b.groups.get(id).map(|group| group.tab_ids.clone()) else {
                return;
            };
            let all = tabs.iter().all(|id| muted(b, id));
            b.set_muted(&tabs, !all);
        }
    }
}

fn leave(view: &mut BrowserWindow, window: &mut Window, cx: &mut Context<BrowserWindow>) {
    view.sidebar.keyboard_row = None;
    window.focus(&view.focus_handle_for_page(cx), cx);
    cx.notify();
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMMAND: Modifiers = Modifiers {
        control: false,
        alt: false,
        shift: false,
        platform: true,
        function: false,
    };

    fn pressed(keys: &'static str, secondary: Modifiers) -> Option<Act> {
        act(&Keystroke::parse(keys).unwrap(), secondary)
    }

    #[test]
    fn keys_reach_what_a_tabs_buttons_and_menu_do() {
        for secondary in [COMMAND, Modifiers::control()] {
            assert_eq!(pressed("left", secondary), Some(Act::Go(Step::Back)));
            assert_eq!(pressed("fn-left", secondary), Some(Act::Go(Step::Back)));
            assert_eq!(pressed("m", secondary), Some(Act::Mute));
            assert_eq!(pressed("shift-f10", secondary), Some(Act::Menu));
            assert_eq!(pressed("menu", secondary), Some(Act::Menu));
        }
    }

    #[test]
    fn return_with_control_is_the_menu_on_a_mac_and_the_pin_elsewhere() {
        assert_eq!(pressed("cmd-enter", COMMAND), Some(Act::BackToPin));
        assert_eq!(pressed("ctrl-enter", COMMAND), Some(Act::Menu));
        assert_eq!(
            pressed("ctrl-enter", Modifiers::control()),
            Some(Act::BackToPin)
        );
    }

    #[test]
    fn a_shortcut_stays_the_windows() {
        assert_eq!(pressed("cmd-m", COMMAND), None);
        assert_eq!(pressed("shift-left", COMMAND), None);
        assert_eq!(pressed("alt-enter", COMMAND), None);
    }
}
