//! The strip's pointer ownership and retained reorder landing.

use std::{cell::RefCell, collections::HashMap};

use bay_runtime::tab_strip::drag::{Frame, Reorder, Slot};
use bay_state::{
    Browser,
    store::{GroupPlacement, TabPlacement},
};
use gpui::{
    AnyElement, App, Context, MouseButton, MouseMoveEvent, MouseUpEvent, ParentElement, Styled,
    Window, div, prelude::*,
};

use crate::{app::update_store, window::BrowserWindow};

#[derive(Clone)]
struct Item {
    key: String,
    row: String,
    ids: Vec<String>,
    pinned: bool,
    group: Option<String>,
    local: bool,
}
#[derive(Clone)]
struct Entry {
    item: Item,
    left: f64,
    width: f64,
    top: f64,
    height: f64,
}
struct Press {
    item: Item,
    x: f64,
    y: f64,
}
struct Run {
    item: Item,
    motion: Reorder,
}
#[derive(Default)]
struct State {
    entries: HashMap<String, Entry>,
    press: Option<Press>,
    run: Option<Run>,
    suppress: bool,
}
thread_local! { static WINDOWS: RefCell<HashMap<String,State>> = RefCell::default(); }

fn row(view: &BrowserWindow, pinned: bool, group: Option<&str>, cx: &App) -> String {
    let space = view
        .shell
        .read(cx)
        .store
        .windows
        .get(&view.id)
        .map(|w| w.space_id.as_str())
        .unwrap_or_default();
    format!(
        "{space}:{}",
        if pinned {
            "dock"
        } else {
            group.unwrap_or("main")
        }
    )
}

pub fn tab(
    view: &BrowserWindow,
    ids: &[String],
    pinned: bool,
    body: AnyElement,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let group = ids
        .first()
        .and_then(|id| view.shell.read(cx).store.group_of(id))
        .map(|g| g.id.clone());
    let item = Item {
        key: format!("tabs:{}", ids.join(",")),
        row: row(view, pinned, group.as_deref(), cx),
        ids: ids.to_vec(),
        pinned,
        group,
        local: false,
    };
    wrap(view, item, body, cx)
}

pub fn group(
    view: &BrowserWindow,
    id: &str,
    body: AnyElement,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let ids = view
        .shell
        .read(cx)
        .store
        .groups
        .get(id)
        .map(|g| g.tab_ids.clone())
        .unwrap_or_default();
    let item = Item {
        key: format!("group:{id}"),
        row: row(view, false, None, cx),
        ids,
        pinned: view
            .shell
            .read(cx)
            .store
            .groups
            .get(id)
            .is_some_and(|g| g.pinned),
        group: Some(id.to_owned()),
        local: true,
    };
    wrap(view, item, body, cx)
}

fn wrap(
    view: &BrowserWindow,
    item: Item,
    body: AnyElement,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let now = crate::motion::now();
    let frame = WINDOWS.with_borrow(|windows| {
        windows.get(&view.id).and_then(|s| s.run.as_ref()).map_or(
            Frame {
                offset: 0.,
                lift: 0.,
                raised: false,
            },
            |run| run.motion.frame(&item.key, now),
        )
    });
    let window_id = view.id.clone();
    let probe = item.clone();
    let press = item.clone();
    let width = WINDOWS.with_borrow(|windows| {
        windows
            .get(&view.id)
            .and_then(|s| s.entries.get(&item.key))
            .map_or(0., |entry| entry.width)
    });
    let element = div()
        .id(gpui::SharedString::from(format!("strip-drag:{}", item.key)))
        .relative()
        .flex_none()
        .left(gpui::px(frame.offset as f32))
        .opacity((1. - frame.lift) as f32)
        .mr(gpui::px(-(width + 4.) as f32 * frame.lift as f32))
        .child(body)
        .child(
            gpui::canvas(
                move |bounds, _, _| {
                    WINDOWS.with_borrow_mut(|windows| {
                        windows.entry(window_id).or_default().entries.insert(
                            probe.key.clone(),
                            Entry {
                                item: probe,
                                left: f64::from(f32::from(bounds.origin.x)) - frame.offset,
                                width: f64::from(f32::from(bounds.size.width)),
                                top: f64::from(f32::from(bounds.origin.y)),
                                height: f64::from(f32::from(bounds.size.height)),
                            },
                        );
                    });
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, event: &gpui::MouseDownEvent, _, cx| {
                cx.stop_propagation();
                land(view, true, cx);
                WINDOWS.with_borrow_mut(|windows| {
                    let state = windows.entry(view.id.clone()).or_default();
                    state.suppress = false;
                    state.press = Some(Press {
                        item: press.clone(),
                        x: f64::from(f32::from(event.position.x)),
                        y: f64::from(f32::from(event.position.y)),
                    });
                });
            }),
        );
    crate::sidebar::dev::record(
        serde_json::json!({"kind":"stripDragSlot","window":view.id,"at":now,"key":item.key,"row":item.row,"offset":frame.offset,"lift":frame.lift,"raised":frame.raised}),
    );
    if frame.raised {
        gpui::deferred(element).with_priority(10).into_any_element()
    } else {
        element.into_any_element()
    }
}

pub fn suppress_click(window: &str) -> bool {
    WINDOWS.with_borrow(|windows| windows.get(window).is_some_and(|s| s.suppress))
}

pub fn pointer_move(
    view: &mut BrowserWindow,
    event: &MouseMoveEvent,
    cx: &mut Context<BrowserWindow>,
) {
    let x = f64::from(f32::from(event.position.x));
    let y = f64::from(f32::from(event.position.y));
    let now = crate::motion::now();
    let reduced = cx.reduce_motion();
    let changed = WINDOWS.with_borrow_mut(|windows| {
        let Some(state) = windows.get_mut(&view.id) else {
            return false;
        };
        let Some(press) = state.press.as_ref() else {
            return false;
        };
        let (dx, dy) = (x - press.x, y - press.y);
        if state.run.is_none() {
            if if press.item.local {
                dx.abs() <= 4.
            } else {
                dx.abs() <= 4. && dy.abs() <= 6.
            } {
                return false;
            }
            let mut entries: Vec<_> = state
                .entries
                .values()
                .filter(|entry| entry.item.row == press.item.row)
                .cloned()
                .collect();
            entries.sort_by(|a, b| a.left.total_cmp(&b.left));
            let Some(from) = entries
                .iter()
                .position(|entry| entry.item.key == press.item.key)
            else {
                return false;
            };
            let slots = entries
                .into_iter()
                .map(|entry| Slot {
                    key: entry.item.key,
                    left: entry.left + if entry.item.local { 3.5 } else { 0. },
                    width: entry.width - if entry.item.local { 7.5 } else { 0. },
                    margin_left: if entry.item.local { 3.5 } else { 0. },
                    margin_right: if entry.item.local { 4. } else { 0. },
                })
                .collect();
            let mut item = press.item.clone();
            if !item.local && item.ids.len() == 1 {
                let b = &view.shell.read(cx).store;
                if let Some(selected) = b
                    .selection
                    .get(&view.id)
                    .filter(|selected| selected.len() > 1 && selected.contains(&item.ids[0]))
                {
                    item.ids = b
                        .view_tab_ids(&view.id, None)
                        .into_iter()
                        .filter(|id| {
                            selected.contains(id)
                                && b.tabs.get(id).is_some_and(|t| t.pinned == item.pinned)
                        })
                        .collect();
                }
            }
            state.run = Some(Run {
                item,
                motion: Reorder::new(slots, from),
            });
            state.suppress = true;
        }
        let Some(run) = state.run.as_mut() else {
            return false;
        };
        if run.motion.settling {
            return false;
        }
        run.motion.travel(dx, false, now, reduced);
        true
    });
    if changed {
        cx.notify();
    }
}

pub fn release(view: &mut BrowserWindow, _event: &MouseUpEvent, cx: &mut Context<BrowserWindow>) {
    WINDOWS.with_borrow_mut(|windows| {
        if let Some(state) = windows.get_mut(&view.id) {
            state.press = None;
            if let Some(run) = state.run.as_mut() {
                run.motion
                    .release(false, crate::motion::now(), cx.reduce_motion());
            }
        }
    });
    let immediate = WINDOWS.with_borrow(|windows| {
        windows
            .get(&view.id)
            .and_then(|s| s.run.as_ref())
            .is_some_and(|run| !run.item.local && run.item.ids.len() > 1)
    });
    land(view, immediate, cx);
    cx.notify();
}

pub fn cancel(view: &mut BrowserWindow, cx: &mut Context<BrowserWindow>) {
    WINDOWS.with_borrow_mut(|windows| {
        if let Some(state) = windows.get_mut(&view.id) {
            state.press = None;
            if let Some(run) = state.run.as_mut() {
                run.motion
                    .release(true, crate::motion::now(), cx.reduce_motion());
            }
        }
    });
    cx.notify();
}

pub fn tick(view: &mut BrowserWindow, window: &mut Window, cx: &mut Context<BrowserWindow>) {
    WINDOWS.with_borrow_mut(|windows| {
        let Some(state) = windows.get_mut(&view.id) else { return };
        let b = &view.shell.read(cx).store;
        let visible = b.view_tab_ids(&view.id, None);
        let active = b.active_tab_id(&view.id, None);
        state.entries.retain(|_, entry| {
            if !entry.item.ids.iter().any(|id| visible.contains(id)) { return false; }
            if !entry.item.local && let Some(group) = entry.item.group.as_ref().and_then(|id| b.groups.get(id)) {
                return !group.collapsed || active.as_ref().is_some_and(|id| entry.item.ids.contains(id));
            }
            true
        });
        if state.run.as_ref().is_some_and(|run| run.item.ids.iter().all(|id| !b.tabs.contains_key(id))) {
            state.run = None;
            state.press = None;
        }
        crate::sidebar::dev::record(serde_json::json!({"kind":"stripSlots","window":view.id,"at":crate::motion::now(),"slots":state.entries.values().map(|e|serde_json::json!({"key":e.item.key,"row":e.item.row,"left":e.left,"top":e.top,"width":e.width,"height":e.height})).collect::<Vec<_>>()}));
    });
    land(view, false, cx);
    if WINDOWS.with_borrow(|windows| {
        windows
            .get(&view.id)
            .and_then(|s| s.run.as_ref())
            .is_some_and(|run| run.motion.moving(crate::motion::now()))
    }) {
        window.request_animation_frame();
    }
}

fn land(view: &mut BrowserWindow, force: bool, cx: &mut Context<BrowserWindow>) {
    let run = WINDOWS.with_borrow_mut(|windows| {
        let state = windows.get_mut(&view.id)?;
        if !force && !state.run.as_ref()?.motion.done(crate::motion::now()) {
            return None;
        }
        state.run.take()
    });
    let Some(run) = run.filter(|run| !run.motion.cancelled && run.motion.to != run.motion.from)
    else {
        return;
    };
    let other_keys: Vec<_> = run
        .motion
        .slots
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != run.motion.from)
        .map(|(_, s)| s.key.clone())
        .collect();
    let entries = WINDOWS.with_borrow(|windows| {
        windows
            .get(&view.id)
            .map(|s| s.entries.clone())
            .unwrap_or_default()
    });
    let others: Vec<_> = other_keys
        .iter()
        .filter_map(|key| entries.get(key))
        .collect();
    let before = others
        .iter()
        .skip(run.motion.to)
        .flat_map(|e| &e.item.ids)
        .find(|id| !run.item.ids.contains(id))
        .cloned();
    update_store(&view.shell, cx, |b| {
        commit(b, &run.item, &others, run.motion.to, before)
    });
}

fn commit(b: &mut Browser, item: &Item, others: &[&Entry], to: usize, before: Option<String>) {
    if item.local {
        if let Some(group) = &item.group {
            b.move_group(
                group,
                GroupPlacement {
                    pinned: item.pinned,
                    before_id: before,
                },
            );
        }
        return;
    }
    if item.ids.len() == 1 {
        let id = &item.ids[0];
        let Some(tab) = b.tabs.get(id) else { return };
        let Some(list) = b.list_of_tab(id) else {
            return;
        };
        let moved: Vec<_> = list
            .tab_ids
            .into_iter()
            .filter(|other| {
                other != id
                    && b.tabs
                        .get(other)
                        .is_some_and(|t| t.space_id == tab.space_id && t.pinned == tab.pinned)
            })
            .collect();
        let anchor = before
            .as_ref()
            .or_else(|| others.last().and_then(|entry| entry.item.ids.last()));
        if let Some(index) = anchor.and_then(|anchor| moved.iter().position(|id| id == anchor)) {
            b.move_tab(id, if to < others.len() { index } else { index + 1 });
        }
    } else {
        b.place_tabs(
            &item.ids,
            TabPlacement {
                pinned: item.pinned,
                before_id: before,
                group_id: item.group.clone(),
                ..Default::default()
            },
        );
    }
}
