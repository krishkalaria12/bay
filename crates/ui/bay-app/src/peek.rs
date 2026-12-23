//! PeekLayer.tsx's link arc, dismissal and focus retries.

use std::collections::HashMap;
use std::time::Duration;

use bay_runtime::layout::Rect;
use bay_runtime::peek_motion::{PeekMotion, frame};
use bay_state::store::Peek;
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{AnyElement, App, Context, Focusable, Global, Role, Window, div, prelude::*, px};

use crate::app::{Shell, update_store};
use crate::window::{BrowserWindow, layout};

struct Entry {
    visible_in: Option<String>,
    motion: PeekMotion,
    origin: Option<(f64, f64)>,
    shell: Option<gpui::WeakEntity<Shell>>,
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
                cx.default_global::<Peeks>().0.remove(&tab);
                close_tab(&tab, shell.as_ref(), cx);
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
fn close_tab(tab: &str, shell: Option<&gpui::Entity<Shell>>, cx: &mut App) {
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
    if let Some(live) = from.as_deref().and_then(|tab| shell.read(cx).live(tab)) {
        live.page().command("focus");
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
    window: &Window,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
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
        });
    if entry.visible_in.as_deref() != Some(&view.id) {
        entry.visible_in = Some(view.id.clone());
        if entry.motion.moving(now, reduced) {
            window.request_animation_frame();
        }
        let (shell, id, tab) = (view.shell.clone(), view.id.clone(), peek.tab_id.clone());
        let handle = window.window_handle();
        let initial_focus = window.focused(cx);
        let peek_focus = view
            .shell
            .read(cx)
            .live(&peek.tab_id)
            .map(|live| live.native.focus_handle(cx));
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
    let at = peek
        .at
        .zip(entry.origin)
        .map(|((x, y), (ox, oy))| (x - ox, y - oy));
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
    let button =
        |id: &'static str, symbol: &'static str, label: &'static str, tip: &'static str| {
            div()
                .id(id)
                .size(px(26.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(color(&theme.panel))
                .border(px(0.5))
                .border_color(color(&theme.panel_border))
                .shadow(vec![gpui::BoxShadow {
                    color: gpui::hsla(0., 0., 0., theme.panel_shadow_opacity as f32 * 0.6),
                    offset: gpui::point(px(0.), px(1.)),
                    blur_radius: px(4.),
                    spread_radius: px(0.),
                    inset: false,
                }])
                .role(Role::Button)
                .aria_label(label)
                .tooltip(bay_widgets::tooltip(tip))
                .hover(|b| b.bg(color(if theme.dark { "#3A3A3D" } else { "#F2F2F4" })))
                .active(|b| b.scale(0.92))
                .child(
                    div()
                        .size(px(14.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new(symbol)
                                .size(11.)
                                .weight(600)
                                .color(color(&theme.text_primary)),
                        ),
                )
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
                        f64::from(f32::from(origin.x + bounds.origin.x)),
                        f64::from(f32::from(origin.y + bounds.origin.y)),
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
                .bg(color(if theme.dark {
                    "rgba(22,22,24,0.84)"
                } else {
                    "rgba(238,238,241,0.86)"
                }))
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
                .top(px(8. + dy as f32))
                .bottom(px(8. - dy as f32))
                .rounded(px(layout::CARD_RADIUS + 2.))
                .bg(color(if theme.dark { "#1E1E20" } else { "#FFFFFF" }))
                .border(px(0.5))
                .border_color(color(&theme.panel_border))
                .occlude()
                .shadow(vec![gpui::BoxShadow {
                    color: gpui::hsla(0., 0., 0., theme.panel_shadow_opacity as f32),
                    offset: gpui::point(px(0.), px(12.)),
                    blur_radius: px(28.),
                    spread_radius: px(0.),
                    inset: false,
                }])
                .opacity(opacity as f32)
                .scale(scale as f32)
                .children(page.map(|page| {
                    div()
                        .size_full()
                        .opacity(page_opacity)
                        .child(crate::card::rounded_page(
                            page,
                            layout::CARD_RADIUS + 1.5,
                            layout::CARD_RADIUS + 1.5,
                        ))
                })),
        )
        .child(
            div()
                .absolute()
                .top(px(8.))
                .left(px(width - inset + 10. - 8. * (1. - button_opacity as f32)))
                .right(px(6.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .opacity(button_opacity as f32)
                .child(
                    button(
                        "peek-close",
                        "xmark",
                        "Close",
                        bay_widgets::tokens::hint("Close Peek (⌘W)", "Close Peek (Ctrl+W)"),
                    )
                    .on_click(dismiss(view)),
                )
                .child(
                    button(
                        "peek-keep",
                        "arrow.up.left.and.arrow.down.right",
                        "Open as Tab",
                        bay_widgets::tokens::hint("Open as Tab (⌘O)", "Open as Tab (Ctrl+O)"),
                    )
                    .on_click(move |_, _, cx| {
                        update_store(&keep, cx, |b| {
                            b.keep_peek(&w1);
                        })
                    }),
                )
                .child(
                    button(
                        "peek-split",
                        "rectangle.split.2x1",
                        "Split View",
                        "Open in Split View",
                    )
                    .on_click(move |_, _, cx| {
                        update_store(&split, cx, |b| {
                            b.split_peek(&w2);
                        })
                    }),
                ),
        )
        .into_any_element()
}

/// Peek clocks and measured origins for the background replay checks.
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
