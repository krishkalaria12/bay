//! PeekLayer.tsx's link arc, dismissal and focus retries.

use std::collections::HashMap;
use std::time::Duration;

use bay_runtime::layout::Rect;
use bay_runtime::peek_motion::{PeekMotion, frame};
use bay_state::store::Peek;
use bay_theme::Theme;
use bay_theme::design::{Depth, Ground, corner, space};
use bay_widgets::color;
use bay_widgets::ui::{Button, ButtonKind, ink, shadow};
use gpui::{AnyElement, App, Context, Focusable, Global, Role, Window, div, prelude::*, px};

use crate::app::{Shell, update_store};
use crate::window::{BrowserWindow, layout};

/// How much of the window's color is over the page a peek opened from.
const VEIL: f32 = 0.86;
/// The peek's edge.
const EDGE: f32 = 0.5;

/// The sidebar and tab strip each use one focus handle for many rows.
#[derive(Clone)]
struct Source {
    focus: gpui::FocusHandle,
    row: Option<String>,
    pane: Option<String>,
}

struct Entry {
    visible_in: Option<String>,
    motion: PeekMotion,
    origin: Option<(f64, f64)>,
    shell: Option<gpui::WeakEntity<Shell>>,
    source: Option<Source>,
}

#[derive(Default)]
struct Peeks(HashMap<String, Entry>);
impl Global for Peeks {}

/// Each live preview keeps its own animation clock and origin across parent changes.
pub fn follow(store: &bay_state::Browser, cx: &mut App) {
    cx.default_global::<Peeks>().0.retain(|tab, entry| {
        if entry.visible_in.as_deref().is_some_and(|window| {
            store
                .shown_peek(window)
                .is_none_or(|peek| peek.tab_id != *tab)
        }) {
            entry.visible_in = None;
        }
        store.tabs.get(tab).is_some_and(|tab| tab.peek_of.is_some())
    });
}

/// Whether a peek in the window still opens or closes: the window draws every frame until it lands.
pub fn moving(window_id: &str, cx: &App) -> bool {
    let (now, reduced) = (crate::motion::now(), cx.reduce_motion());
    cx.try_global::<Peeks>().is_some_and(|peeks| {
        peeks.0.values().any(|entry| {
            entry.visible_in.as_deref() == Some(window_id) && entry.motion.moving(now, reduced)
        })
    })
}

/// Closes a dismissed peek's tab once its card has gone.
fn close_when_gone(tab_id: &str, cx: &mut App) {
    let tab = tab_id.to_owned();
    let exit = if cx.reduce_motion() {
        Duration::ZERO
    } else {
        Duration::from_secs_f64(PeekMotion::LEAVE)
    };
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(exit).await;
            let done = cx.update(|cx| {
                let (now, reduced) = (crate::motion::now(), cx.reduce_motion());
                let Some(entry) = cx.default_global::<Peeks>().0.get(&tab) else {
                    return true;
                };
                if !entry.motion.gone(now, reduced) {
                    return false;
                }
                let shell = entry.shell.as_ref().and_then(gpui::WeakEntity::upgrade);
                let source = entry.source.clone();
                cx.default_global::<Peeks>().0.remove(&tab);
                close_tab(&tab, shell.as_ref(), source, cx);
                cx.refresh_windows();
                true
            });
            if done {
                break;
            }
        }
    })
    .detach();
}

/// Closes a peek's tab, and gives the page under it the keyboard.
fn close_tab(tab: &str, shell: Option<&gpui::Entity<Shell>>, source: Option<Source>, cx: &mut App) {
    let tab = tab.to_owned();
    let Some(shell) = shell else {
        crate::prompts::change_store(cx, move |b| {
            b.close_peek_tab(&tab);
        });
        return;
    };
    let mut from = None;
    update_store(shell, cx, |b| {
        if !b.parked_peek(&tab) {
            from = b.tabs.get(&tab).and_then(|tab| tab.peek_of.clone());
        }
        b.close_peek_tab(&tab);
    });
    let shell = shell.read(cx);
    if let Some(parent) = from.as_deref()
        && !shell.store.find.get(parent).is_some_and(|f| f.open)
        && let Some(tab) = shell.store.tabs.get(parent)
        && !shell
            .store
            .window_ui
            .get(&tab.window_id)
            .is_some_and(|ui| ui.panel.open)
        && let Some(handle) = shell
            .window_handle(&tab.window_id)
            .and_then(|h| h.downcast::<BrowserWindow>())
    {
        let _ = handle.update(cx, |view, window, cx| {
            if !window.is_window_active() {
                return;
            }
            let page = view.focus_handle_for_page(cx);
            let target = match source {
                // A temporary keyboard reveal can unmount while Peek owns focus.
                Some(source)
                    if source.focus == view.sidebar_focus || source.focus == view.strip_focus =>
                {
                    view.sidebar.keyboard_row = source.row;
                    view.sidebar.keyboard_pane = source.pane;
                    source.focus
                }
                Some(source) if view.focus_handle(cx).contains(&source.focus, window) => {
                    source.focus
                }
                _ => page.clone(),
            };
            window.focus(&target, cx);
            if target == page
                && let Some(live) = view.shell.read(cx).live(parent)
            {
                live.page().command("focus");
            }
        });
    }
}

/// Close from the dim, Close, Escape or Command-W, retaining its page through the 300 ms exit.
pub fn dismiss(window_id: &str, tab_id: &str, cx: &mut App) {
    let (now, reduced) = (crate::motion::now(), cx.reduce_motion());
    let entry = cx
        .default_global::<Peeks>()
        .0
        .entry(tab_id.to_owned())
        .or_insert_with(|| Entry {
            visible_in: Some(window_id.to_owned()),
            motion: PeekMotion::new(now),
            origin: None,
            shell: None,
            source: None,
        });
    if entry.visible_in.as_deref() != Some(window_id) {
        return;
    }
    entry.motion.dismiss(now, reduced);
    close_when_gone(tab_id, cx);
    cx.refresh_windows();
}

pub fn layer(
    view: &BrowserWindow,
    theme: &Theme,
    peek: &Peek,
    rect: Rect,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let initial_focus = window.focused(cx);
    let page = view
        .shell
        .read(cx)
        .live(&peek.tab_id)
        .map(|live| live.native.clone());
    let (now, reduced) = (crate::motion::now(), cx.reduce_motion());
    let entry = cx
        .default_global::<Peeks>()
        .0
        .entry(peek.tab_id.clone())
        .or_insert_with(|| Entry {
            visible_in: None,
            motion: PeekMotion::new(now),
            origin: None,
            shell: Some(view.shell.downgrade()),
            source: None,
        });
    if entry.visible_in.as_deref() != Some(&view.id) {
        entry.visible_in = Some(view.id.clone());
        if entry.motion.moving(now, reduced) {
            window.request_animation_frame();
        }
        let (shell, id, tab) = (view.shell.clone(), view.id.clone(), peek.tab_id.clone());
        let handle = window.window_handle();
        let peek_focus = view
            .shell
            .read(cx)
            .live(&peek.tab_id)
            .map(|live| live.native.focus_handle(cx));
        let source = initial_focus
            .clone()
            .filter(|focus| Some(focus) != peek_focus.as_ref())
            .map(|focus| Source {
                focus,
                row: view.sidebar.keyboard_row.clone(),
                pane: view.sidebar.keyboard_pane.clone(),
            });
        if let Some(entry) = cx.default_global::<Peeks>().0.get_mut(&tab) {
            entry.source = source;
        }
        cx.spawn(async move |_, cx| {
            for ms in [0, 120, 240] {
                cx.background_executor()
                    .timer(Duration::from_millis(ms))
                    .await;
                let keep_focus = cx.update(|cx| {
                    cx.update_window(handle, |_, window, cx| {
                        let shell = shell.read(cx);
                        let focused = window.focused(cx);
                        if !window.is_window_active()
                            || shell.store.ui.focused_window_id.as_deref() != Some(id.as_str())
                            || shell
                                .store
                                .window_ui
                                .get(&id)
                                .is_some_and(|ui| ui.panel.open)
                            || shell.store.find.get(&tab).is_some_and(|f| f.open)
                            || (focused != initial_focus && focused != peek_focus)
                            || !shell
                                .store
                                .shown_peek(&id)
                                .is_some_and(|peek| peek.tab_id == tab)
                        {
                            return false;
                        }
                        if let Some(live) = shell.live(&tab) {
                            live.page().command("focus");
                        }
                        true
                    })
                    .unwrap_or(false)
                });
                if !keep_focus {
                    break;
                }
            }
        })
        .detach();
    }
    let entry = &cx.default_global::<Peeks>().0[&peek.tab_id];
    let interface_scale = f64::from(window.interface_scale());
    let at = peek
        .at
        .zip(entry.origin)
        .map(|((x, y), (ox, oy))| ((x - ox) / interface_scale, (y - oy) / interface_scale));
    let [dx, dy, scale, opacity, dim_opacity, button_opacity] = frame(
        entry.motion.value(now, reduced),
        rect.width,
        rect.height,
        at,
    );
    // Page layers and the openings drawn for them reach the screen a frame or two apart, so a moving page would bare
    // the undimmed opener under it. The card moves alone; its page stays attached, loading, and shows once it rests.
    let page_opacity = if entry.motion.moving(now, reduced) {
        0.
    } else {
        1.
    };
    let width = rect.width as f32;
    let inset = (width * 0.09).max(48.).round();
    let r = theme.roles(Ground::Panel);
    let veil = bay_theme::Rgba {
        a: VEIL,
        ..theme.roles(Ground::Window).ground[0]
    };
    // The buttons stand over the page on plates of their own.
    let first_use = view.shell.read(cx).store.settings.flag("peekActionsSeen") != Some(true);
    let actions = window
        .use_keyed_state("peek-actions", cx, |_, cx| cx.focus_handle())
        .read(cx)
        .clone();
    let explain = window.last_input_was_keyboard() && actions.contains_focused(window, cx);
    // Keep first-use actions clear of the preview's own top-right controls.
    // A narrow pane still has room for the original vertical stack.
    let above = first_use && width >= 420. && rect.height >= 180.;
    let button = |button: Button| {
        div()
            .rounded(px(corner::CONTROL))
            .bg(ink(r.panel))
            .border(px(EDGE))
            .border_color(ink(r.panel_edge))
            .shadow(shadow(Depth::Raised, r.dark))
            .occlude()
            .child(button.kind(ButtonKind::Plain))
    };
    let dismiss = |view: &BrowserWindow| {
        let (window, tab) = (view.id.clone(), peek.tab_id.clone());
        move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| self::dismiss(&window, &tab, cx)
    };
    let (keep, split, w1, w2) = (
        view.shell.clone(),
        view.shell.clone(),
        view.id.clone(),
        view.id.clone(),
    );
    let (window_id, tab_id) = (view.id.clone(), peek.tab_id.clone());
    let origin = window.bounds().origin;
    let escape = (window_id.clone(), tab_id.clone());
    div()
        .absolute()
        .left(px(rect.x as f32))
        .top(px(rect.y as f32))
        .w(px(width))
        .h(px(rect.height as f32))
        .child(
            gpui::canvas(
                move |bounds, _, cx| {
                    let at = (
                        f64::from(f32::from(origin.x))
                            + f64::from(f32::from(bounds.origin.x)) * interface_scale,
                        f64::from(f32::from(origin.y))
                            + f64::from(f32::from(bounds.origin.y)) * interface_scale,
                    );
                    if let Some(entry) = cx
                        .default_global::<Peeks>()
                        .0
                        .get_mut(&tab_id)
                        .filter(|entry| entry.visible_in.as_deref() == Some(&window_id))
                        && entry.origin != Some(at)
                    {
                        entry.origin = Some(at);
                        cx.refresh_windows();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        .child(
            div()
                .id("peek-dim")
                .absolute()
                .inset_0()
                // Else the opener's page under it takes the release, and no click on the dim or the buttons completes.
                .occlude()
                .rounded(px(layout::CARD_RADIUS))
                .bg(ink(veil))
                .opacity(dim_opacity as f32)
                .role(Role::Button)
                .aria_label("Close Peek")
                .on_click(dismiss(view)),
        )
        .child(
            div()
                .id("peek-card")
                .absolute()
                .left(px(inset + dx as f32))
                .right(px(inset - dx as f32))
                .top(px(if above { 48. } else { 8. } + dy as f32))
                .bottom(px(8. - dy as f32))
                .rounded(px(corner::CARD))
                .bg(color(theme.page_color()))
                .border(px(EDGE))
                .border_color(ink(r.panel_edge))
                .occlude()
                .shadow(shadow(Depth::Modal, r.dark))
                .opacity(opacity as f32)
                .scale(scale as f32)
                .children(page.map(|page| {
                    div()
                        .size_full()
                        .opacity(page_opacity)
                        .child(crate::card::rounded_page(
                            page,
                            corner::nested(corner::CARD, EDGE),
                            corner::nested(corner::CARD, EDGE),
                        ))
                }))
                .children(crate::window::find::bar(
                    view,
                    theme,
                    &peek.tab_id,
                    (width - 2. * inset).max(0.),
                    window,
                    cx,
                )),
        )
        .child(
            div()
                .absolute()
                .top(px(8.))
                .right(px((inset - 46.).max(6.) + 8. * (1. - button_opacity as f32)))
                .track_focus(&actions)
                .on_key_down(move |event, _, cx| {
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        self::dismiss(&escape.0, &escape.1, cx);
                    }
                })
                .flex()
                .when(!above, |d| d.flex_col())
                .items_end()
                .gap(px(space::ITEM))
                .opacity(button_opacity as f32)
                .child(button(
                    Button::new("peek-close", if explain { "Close Peek" } else { "" }, &r)
                        .icon("xmark")
                        .name("Close Peek (Esc)")
                        .tip("Close Peek (Esc)")
                        .on_click(dismiss(view)),
                ))
                .child(button({
                    let help =
                        bay_widgets::tokens::hint("Keep as tab (⌘O)", "Keep as tab (Ctrl+O)");
                    Button::new(
                        "peek-keep",
                        if explain {
                            help
                        } else if first_use {
                            "Keep as tab"
                        } else {
                            ""
                        },
                        &r,
                    )
                    .icon("arrow.up.left.and.arrow.down.right")
                    .name(help)
                    .tip(help)
                    .on_click(move |_, _, cx| {
                        update_store(&keep, cx, |b| {
                            if first_use && crate::feature_metrics::counted(b, &w1) {
                                crate::diagnostics::hit("peek_action_labels_used");
                            }
                            b.keep_peek(&w1);
                        })
                    })
                }))
                .child(button(
                    Button::new(
                        "peek-split",
                        if explain || first_use {
                            "Open beside"
                        } else {
                            ""
                        },
                        &r,
                    )
                    .icon("rectangle.split.2x1")
                    .name("Open beside in Split View")
                    .tip("Open beside in Split View")
                    .on_click(move |_, _, cx| {
                        update_store(&split, cx, |b| {
                            if first_use && crate::feature_metrics::counted(b, &w2) {
                                crate::diagnostics::hit("peek_action_labels_used");
                            }
                            b.split_peek(&w2);
                        })
                    }),
                )),
        )
        .into_any_element()
}

/// Peek clocks and measured origins for the background replay checks.
#[cfg(feature = "harness")]
pub fn describe(cx: &App) -> serde_json::Value {
    let Some(state) = cx.try_global::<Peeks>() else {
        return serde_json::json!({});
    };
    let now = crate::motion::now();
    state.0.iter().filter_map(|(tab,entry)| Some((entry.visible_in.clone()?,serde_json::json!({
        "tab":tab,"origin":entry.origin,"progress":entry.motion.value(now,cx.reduce_motion()),
        "moving":entry.motion.moving(now,cx.reduce_motion()),"gone":entry.motion.gone(now,cx.reduce_motion()),
    })))).collect::<serde_json::Map<_,_>>().into()
}
