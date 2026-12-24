//! The sidebar's line under its pinned content (Sidebar.tsx PinnedDivider) with Tidy and Clear at its end, and the wave
//! it becomes while the model sorts the tabs (TidySquiggleView).

use std::cell::RefCell;
use std::collections::HashMap;

use bay_runtime::sidebar::{DIVIDER_HEIGHT, ROW_GAP, RowKind, SidebarLayout};
use bay_runtime::tidy_tabs::{DividerWave, Wave};
use bay_state::Browser;
use bay_theme::design::{Roles, TextRole, corner, space};
use bay_widgets::ui::{Ring, ink, text};
use gpui::{
    AnyElement, App, Entity, PathBuilder, Rgba, Role, SharedString, Window, canvas, div, point,
    prelude::*, px,
};

use super::STATE;
use crate::app::{Shell, update_store};
use crate::sidebar::{KeyboardControl, LEAD, TRAIL};
use crate::window::BrowserWindow;

/// The room Tidy and Clear add round the line.
const BUTTONS_GAP: f64 = 12.;
/// The room they add with nothing pinned: they're a line of their own, as far from the space's title as from New Tab.
const BARE_GAP: f64 = 21.;
/// The line's own room, above and below (PINNED_DIVIDER_PAD), and what Clear and Tidy take at its end.
const PAD: f32 = 6.;
const CLEAR_WIDTH: f32 = 44.;
const TIDY_WIDTH: f32 = 42.;
/// How tall Tidy and Clear are to press.
const BUTTON: f32 = 20.;

thread_local! {
    /// Each space's wave.
    static WAVES: RefCell<HashMap<String, DividerWave>> = RefCell::default();
}

/// Whether the space's divider offers Tidy, and whether its tabs are being sorted.
pub fn offer(b: &Browser, window_id: &str, space_id: &str) -> (bool, bool) {
    STATE.with_borrow(|s| {
        (
            s.tabs.offered(b, window_id, space_id),
            s.tabs.is_running(space_id),
        )
    })
}

fn shown_space(b: &Browser, window_id: &str, space_id: Option<&str>) -> Option<String> {
    space_id
        .map(str::to_owned)
        .or_else(|| Some(b.windows.get(window_id)?.space_id.clone()))
}

/// Whether the divider has Tidy or Clear at its end.
pub fn has_buttons(b: &Browser, window_id: &str, space_id: Option<&str>) -> bool {
    let Some(space) = shown_space(b, window_id, space_id) else {
        return false;
    };
    let (offered, running) = offer(b, window_id, &space);
    offered || running || b.has_clearable_tabs(window_id, Some(&space))
}

/// Gives the divider the room Tidy and Clear need.
pub fn make_room(layout: &mut SidebarLayout) {
    let bare = layout
        .row("divider")
        .is_some_and(|d| d.kind == RowKind::Divider { parts: false });
    layout.add_room_under("divider", if bare { BARE_GAP } else { BUTTONS_GAP });
}

/// Whether the window's divider is moving: it keeps asking for frames.
pub fn waving(b: &Browser, window_id: &str, cx: &App) -> bool {
    let now = crate::motion::now();
    b.windows.get(window_id).is_some_and(|w| {
        WAVES.with_borrow(|waves| waves.get(&w.space_id).is_some_and(|wave| wave.shown(now)))
            || (!cx.reduce_motion() && STATE.with_borrow(|s| s.tabs.is_running(&w.space_id)))
    })
}

/// The space's wave as it is now, following whether its tabs are being sorted.
fn wave(space_id: &str, running: bool, reduced: bool) -> Option<Wave> {
    let now = crate::motion::now();
    WAVES.with_borrow_mut(|waves| {
        let out = waves
            .entry(space_id.to_owned())
            .or_default()
            .update(running, reduced, now);
        if out.is_none() {
            waves.remove(space_id);
        }
        out
    })
}

fn wave_line(wave: Wave, ink: Rgba) -> AnyElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let middle = f32::from(bounds.size.height) / 2.;
            let mut path = PathBuilder::stroke(px(1.));
            for (i, (x, y)) in wave
                .points(
                    f64::from(f32::from(bounds.size.width)),
                    crate::motion::now(),
                )
                .into_iter()
                .enumerate()
            {
                let at = bounds.origin + point(px(x as f32), px(middle + y as f32));
                if i == 0 {
                    path.move_to(at);
                } else {
                    path.line_to(at);
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, ink);
            }
        },
    )
    .size_full()
    .into_any_element()
}

/// The line, there when it `parts` something pinned from the tabs, and at its end Tidy (it sorts the loose tabs) and
/// Clear (it puts away every tab but the one shown).
pub fn divider(
    shell: &Entity<Shell>,
    window_id: &str,
    space_id: Option<&str>,
    parts: bool,
    roles: &Roles,
    cx: &App,
) -> AnyElement {
    let line = ink(roles.separator);
    let b = &shell.read(cx).store;
    let Some(space) = shown_space(b, window_id, space_id) else {
        return div().into_any_element();
    };
    let (offered, running) = offer(b, window_id, &space);
    let tidy_shown = offered || running;
    let clearable = b.has_clearable_tabs(window_id, Some(&space));
    let wave = wave(&space, running, cx.reduce_motion());
    let buttons =
        if clearable { CLEAR_WIDTH } else { 0. } + if tidy_shown { TIDY_WIDTH } else { 0. };
    let inset = if buttons > 0. { TRAIL + buttons } else { LEAD };
    // As far from the row above as from New Tab below. With nothing pinned there's a row's gap above it already.
    let middle = match (parts, buttons > 0.) {
        (true, true) => PAD + BUTTONS_GAP as f32 / 2.,
        (true, false) => PAD,
        (false, _) => ((DIVIDER_HEIGHT + BARE_GAP - ROW_GAP) / 2.) as f32,
    };
    // The words end where the glyphs at the rows' ends do.
    let label = |id: &'static str, words: &'static str, lit: bool| {
        let (rest, hover) = if lit {
            (roles.text, roles.text)
        } else {
            (roles.text_second, roles.text)
        };
        text(TextRole::Support, rest, words)
            .id(id)
            .h(px(BUTTON))
            .px(px(space::LABEL))
            .flex()
            .items_center()
            .rounded(px(corner::SMALL))
            .hover(move |d| d.text_color(ink(hover)))
            .role(Role::Button)
    };
    let tidy = tidy_shown.then(|| {
        let w = window_id.to_owned();
        label("tidy-tabs", "Tidy", running)
            .aria_label(SharedString::from(if running {
                "Tidying tabs"
            } else {
                "Tidy Tabs"
            }))
            .tooltip(bay_widgets::tooltip("Sort these tabs into groups"))
            .aria_disabled(running)
            .when(!running, |d| {
                d.keyboard_stop(Ring::Within(corner::SMALL), roles)
                    .on_click(move |_, _, cx| super::tidy_tabs(&w, cx))
            })
    });
    let clear = clearable.then(|| {
        let (shell, w) = (shell.clone(), window_id.to_owned());
        label("clear-tabs", "Clear", false)
            .aria_label("Clear")
            .keyboard_stop(Ring::Within(corner::SMALL), roles)
            .tooltip(bay_widgets::tooltip("Put away every tab but this one"))
            .on_click(move |_, window, cx| clear_tabs(&shell, &w, window, cx))
    });
    div()
        .relative()
        .size_full()
        .when(parts && wave.is_none(), |d| {
            d.child(
                div()
                    .absolute()
                    .left(px(LEAD))
                    .right(px(inset))
                    .top(px(middle))
                    .h(px(1.))
                    .bg(line),
            )
        })
        .children(wave.map(|wave| {
            div()
                .absolute()
                .left(px(LEAD))
                .right(px(inset))
                .top(px(middle - 5.))
                .h(px(11.))
                .overflow_hidden()
                .child(wave_line(wave, line))
        }))
        .child(
            div()
                .absolute()
                .right(px(TRAIL))
                .top(px(middle - BUTTON / 2.))
                .h(px(BUTTON))
                .flex()
                .items_center()
                .children(tidy)
                .when(tidy_shown && clearable, |d| {
                    d.child(div().w(px(1.)).h(px(TextRole::Support.size())).bg(line))
                })
                .children(clear),
        )
        .into_any_element()
}

/// Clear (clearTabs.ts): every tab but the one shown is put away, as Clean Up does, and Recently Cleaned has them.
/// Their rows break into pixels as they go.
fn clear_tabs(shell: &Entity<Shell>, window_id: &str, window: &Window, cx: &mut App) {
    if crate::feature_metrics::counted(&shell.read(cx).store, window_id) {
        crate::diagnostics::hit("tabs_cleared");
    }
    // From the window itself: its handle can't be read while it runs this click.
    if let Some(view) = window.root::<BrowserWindow>().flatten() {
        view.update(cx, |view, cx| {
            crate::sidebar::clear::start(view, window, cx)
        });
    }
    update_store(shell, cx, |b| {
        b.record_sidebar_edit(Some(window_id), |b| {
            b.clean_up_tabs(window_id, Some(0.), None);
        })
    });
}
