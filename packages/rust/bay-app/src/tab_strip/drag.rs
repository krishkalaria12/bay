//! The strip's pointer ownership and retained reorder landing.

pub(crate) mod incoming;

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    sync::Arc,
};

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
    pane: bool,
}
#[derive(Clone)]
struct Entry {
    item: Item,
    left: f64,
    width: f64,
    top: f64,
    height: f64,
}
#[derive(Clone)]
struct Press {
    item: Item,
    x: f64,
    y: f64,
}
struct Run {
    item: Item,
    motion: Reorder,
    native: bool,
}
#[derive(Default)]
struct State {
    entries: HashMap<String, Entry>,
    press: Option<Press>,
    pane_press: Option<Press>,
    run: Option<Run>,
    suppress: bool,
    last_rev: u64,
}
thread_local! { static PREVIEW: Cell<bool> = const {Cell::new(false)}; }
thread_local! { static WINDOWS: RefCell<HashMap<String,State>> = RefCell::default(); }

pub fn is_active(window_id: &str) -> bool {
    WINDOWS.with_borrow(|windows| {
        windows
            .get(window_id)
            .is_some_and(|s| s.press.is_some() || s.pane_press.is_some() || s.run.is_some())
    })
}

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
    if PREVIEW.get() {
        return body;
    }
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
        pane: false,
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
        pane: false,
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
    let (incoming_before, incoming_after) = incoming::margins(&view.id, &item.key);
    let element = div()
        .id(gpui::SharedString::from(format!("strip-drag:{}", item.key)))
        .relative()
        .flex_none()
        .left(gpui::px(frame.offset as f32))
        .ml(gpui::px(incoming_before as f32))
        .opacity((1. - frame.lift) as f32)
        .mr(gpui::px(
            incoming_after as f32
                - (width + if item.pinned { 2. } else { 4. }) as f32 * frame.lift as f32,
        ))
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
        || serde_json::json!({"kind":"stripDragSlot","window":view.id,"at":now,"key":item.key,"row":item.row,"offset":frame.offset,"lift":frame.lift,"raised":frame.raised}),
    );
    if frame.raised {
        gpui::deferred(element).with_priority(10).into_any_element()
    } else {
        element.into_any_element()
    }
}

fn make_payload(window: &str, ids: Vec<String>) -> crate::sidebar::SidebarDrag {
    crate::sidebar::SidebarDrag {
        window_id: window.to_owned(),
        source: bay_runtime::sidebar::DragSource::Tabs {
            split: ids.len() > 1,
            ids,
            tile: false,
        },
    }
}

/// The strip-owned native drag, including the first move that leaves its viewport.
pub fn native_payload(window: &str) -> Option<crate::sidebar::SidebarDrag> {
    WINDOWS.with_borrow(|windows| {
        let run = windows.get(window)?.run.as_ref()?;
        run.native
            .then(|| make_payload(window, run.item.ids.clone()))
    })
}

pub fn suppress_click(window: &str) -> bool {
    WINDOWS.with_borrow(|windows| windows.get(window).is_some_and(|s| s.suppress))
}

pub fn pointer_move(
    view: &mut BrowserWindow,
    event: &MouseMoveEvent,
    window: &mut Window,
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
        if state.run.is_none()
            && let Some(pane) = state.pane_press.as_ref()
        {
            let (dx, dy) = (x - pane.x, y - pane.y);
            if dy.abs() > 6. && dy.abs() > dx.abs() {
                state.press = Some(pane.clone());
            }
        }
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
            if !item.local && !item.pane && item.ids.len() == 1 {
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
                native: false,
            });
            state.suppress = true;
        }
        let Some(run) = state.run.as_mut() else {
            return false;
        };
        if run.motion.settling {
            return false;
        }
        let source = state.entries.get(&press.item.key);
        let lifted = !run.item.local
            && run.item.ids.len() == 1
            && source.is_some_and(|s| y > s.top + 42. + 12.);
        let range = (!run.item.local && !run.item.pane && run.item.group.is_none()).then(|| {
            let left = state
                .entries
                .values()
                .filter(|e| e.item.row.ends_with(":dock") || e.item.row.ends_with(":main"))
                .map(|e| e.left)
                .min_by(f64::total_cmp)
                .unwrap_or(0.);
            let right = state
                .entries
                .values()
                .filter(|e| e.item.row.ends_with(":dock") || e.item.row.ends_with(":main"))
                .map(|e| e.left + e.width)
                .max_by(f64::total_cmp)
                .unwrap_or(left + 173.);
            let source = &run.motion.slots[run.motion.from];
            (left - source.left, right - source.left - source.width)
        });
        run.motion.travel_bounded(dx, lifted, range, now, reduced);
        true
    });
    if changed {
        let size = window.viewport_size();
        let outside = x < 0.
            || y < 0.
            || x > f64::from(f32::from(size.width))
            || y > f64::from(f32::from(size.height));
        let transfer = WINDOWS.with_borrow_mut(|windows| {
            let state = windows.get_mut(&view.id)?;
            let run = state.run.as_mut()?;
            let press = state.press.as_ref()?;
            let source = state.entries.get(&press.item.key)?;
            let native =
                !run.item.local && (outside || run.item.ids.len() == 1 && y > source.top + 54.);
            if native == run.native {
                return None;
            }
            run.native = native;
            Some((
                native,
                run.item.ids.clone(),
                source.clone(),
                press.x - source.left,
                press.y - source.top,
            ))
        });
        if let Some((native, ids, source, grab_x, grab_y)) = transfer {
            if native {
                crate::motion::prepare_drag(view.shell.read(cx), &view.id, window);
                let preview = Lifted {
                    view: cx.entity().downgrade(),
                    ids: source.item.ids,
                    width: source.width as f32,
                    height: source.height as f32,
                    pinned: source.item.pinned,
                    pane: source.item.pane,
                };
                let ghost = cx.new(|_| preview);
                let payload = make_payload(&view.id, ids);
                cx.start_drag(
                    gpui::AnyDrag {
                        view: ghost.into(),
                        value: Arc::new(payload),
                        cursor_offset: gpui::point(
                            gpui::px(grab_x as f32),
                            gpui::px(grab_y as f32),
                        ),
                        cursor_style: None,
                        external_payload_source: None,
                    },
                    window,
                );
            } else {
                cx.stop_active_drag(window);
            }
        }
        cx.notify();
    }
}

pub fn release(view: &mut BrowserWindow, event: &MouseUpEvent, cx: &mut Context<BrowserWindow>) {
    if transfer_dock(view, cx) {
        return;
    }

    let _ = event;
    let had_any = WINDOWS.with_borrow_mut(|windows| {
        let Some(state) = windows.get_mut(&view.id) else {
            return false;
        };
        let active = state.press.is_some() || state.pane_press.is_some() || state.run.is_some();
        if !active {
            return false;
        }
        state.press = None;
        state.pane_press = None;
        if let Some(run) = state.run.as_mut() {
            run.motion
                .release(run.native, crate::motion::now(), cx.reduce_motion());
        }
        true
    });
    if !had_any {
        return;
    }
    let immediate = WINDOWS.with_borrow(|windows| {
        windows
            .get(&view.id)
            .and_then(|s| s.run.as_ref())
            .is_some_and(|run| !run.item.local && run.item.ids.len() > 1)
    });
    land(view, immediate, cx);
    cx.notify();
}

pub fn cancel(
    view: &mut BrowserWindow,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> bool {
    let (cancelled, native) = WINDOWS.with_borrow_mut(|windows| {
        let Some(state) = windows.get_mut(&view.id) else {
            return (false, false);
        };
        let native = state.run.as_ref().is_some_and(|run| run.native);
        if state.press.is_none() && !native {
            return (false, false);
        }
        state.press = None;
        state.pane_press = None;
        if let Some(run) = state.run.as_mut() {
            run.native = false;
            run.motion
                .release(true, crate::motion::now(), cx.reduce_motion());
        }
        (true, native)
    });
    if native {
        cx.stop_active_drag(window);
    }
    if cancelled {
        cx.notify();
    }
    cancelled
}

pub fn tick(view: &mut BrowserWindow, window: &mut Window, cx: &mut Context<BrowserWindow>) {
    incoming::tick(view, window, cx);
    let interrupted = WINDOWS.with_borrow(|windows| {
        windows
            .get(&view.id)
            .and_then(|s| s.run.as_ref())
            .is_some_and(|run| {
                run.native
                    && run
                        .item
                        .ids
                        .iter()
                        .all(|id| !view.shell.read(cx).store.tabs.contains_key(id))
            })
    });
    if interrupted {
        cx.stop_active_drag(window);
    }
    WINDOWS.with_borrow_mut(|windows| {
        let Some(state) = windows.get_mut(&view.id) else { return };
        if state.run.as_ref().is_some_and(|run|run.native && !cx.has_active_drag()) {
            state.run=None;state.press=None;state.pane_press=None;
        }
        let shell = view.shell.read(cx);
        let rev = shell.revision();
        let b = &shell.store;
        if !state.entries.is_empty() && state.last_rev != rev {
            state.last_rev = rev;
            let visible = b.view_tab_ids(&view.id, None);
            let visible: std::collections::HashSet<&str> = visible.iter().map(String::as_str).collect();
            let active = b.active_tab_id_ref(&view.id, None);
            state.entries.retain(|_, entry| {
                if !entry.item.ids.iter().any(|id| visible.contains(id.as_str())) { return false; }
                if entry.item.local && entry.item.group.as_ref().is_none_or(|id|!b.groups.contains_key(id)){return false;}
                let split=b.splits.values().find(|s|entry.item.ids.first().is_some_and(|id|s.tab_ids.contains(id)));
                if entry.item.pane && split.is_none(){return false;}
                if !entry.item.local && !entry.item.pane && (entry.item.ids.len()>1 && split.is_none_or(|s|s.tab_ids!=entry.item.ids) || entry.item.ids.len()==1 && split.is_some()){return false;}
                if !entry.item.local && let Some(group) = entry.item.group.as_ref().and_then(|id| b.groups.get(id)) {
                    return !group.collapsed || active.is_some_and(|id| entry.item.ids.iter().any(|item_id| item_id == id));
                }
                true
            });
        }
        if state.run.as_ref().is_some_and(|run| run.item.ids.iter().all(|id| !b.tabs.contains_key(id))) {
            state.run = None;
            state.press = None;
            state.pane_press = None;
        }
        crate::sidebar::dev::record(|| serde_json::json!({"kind":"stripSlots","window":view.id,"at":crate::motion::now(),"slots":state.entries.values().map(|e|serde_json::json!({"key":e.item.key,"row":e.item.row,"left":e.left,"top":e.top,"width":e.width,"height":e.height})).collect::<Vec<_>>()}));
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

struct Lifted {
    view: gpui::WeakEntity<BrowserWindow>,
    ids: Vec<String>,
    width: f32,
    height: f32,
    pinned: bool,
    pane: bool,
}
impl gpui::Render for Lifted {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let previous = PREVIEW.replace(true);
        let body = self
            .view
            .update(cx, |view, cx| {
                let theme = view.theme(window, cx);
                if self.pane {
                    let id = &self.ids[0];
                    let title = view
                        .shell
                        .read(cx)
                        .store
                        .tabs
                        .get(id)
                        .map(crate::sidebar::tab_title)
                        .unwrap_or_default();
                    div()
                        .flex()
                        .items_center()
                        .size_full()
                        .child(super::favicon(view, &theme, id, 14., cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .ml(gpui::px(7.))
                                .text_size(gpui::px(12.))
                                .child(crate::site::fade_text_over(title, 24.)),
                        )
                        .into_any_element()
                } else if self.pinned {
                    super::pinned_cell(view, &theme, &self.ids[0], true, cx)
                } else if self.ids.len() == 1 {
                    super::tab_chip(view, &theme, &self.ids[0], self.width, true, None, cx)
                } else {
                    super::split_chip(view, &theme, &self.ids, self.width, &self.ids[0], cx)
                }
            })
            .ok();
        PREVIEW.set(previous);
        div()
            .w(gpui::px(self.width))
            .h(gpui::px(self.height))
            .overflow_hidden()
            .pointer_events_none()
            .children(body)
    }
}

fn transfer_dock(view: &mut BrowserWindow, cx: &mut Context<BrowserWindow>) -> bool {
    let placement = WINDOWS.with_borrow_mut(|windows| {
        let state = windows.get_mut(&view.id)?;
        let run = state.run.as_ref()?;
        if run.motion.settling
            || run.native
            || run.item.local
            || run.item.pane
            || run.item.group.is_some()
        {
            return None;
        }
        let source = &run.motion.slots[run.motion.from];
        let left = source.left + run.motion.frame(&source.key, crate::motion::now()).offset;
        let mut dock: Vec<_> = state
            .entries
            .values()
            .filter(|e| e.item.row.ends_with(":dock"))
            .collect();
        let mut main: Vec<_> = state
            .entries
            .values()
            .filter(|e| e.item.row.ends_with(":main"))
            .collect();
        dock.sort_by(|a, b| a.left.total_cmp(&b.left));
        main.sort_by(|a, b| a.left.total_cmp(&b.left));
        let (pinned, before) = if run.item.pinned {
            if left + 17. < main.first().map_or(f64::INFINITY, |e| e.left - 2.25) {
                return None;
            }
            (
                false,
                main.iter()
                    .find(|e| e.left + e.width / 2. >= left + 34.)
                    .and_then(|e| e.item.ids.first())
                    .cloned(),
            )
        } else {
            if left > dock.last().map_or(f64::NEG_INFINITY, |e| e.left + 17.) {
                return None;
            }
            (
                true,
                dock.iter()
                    .find(|e| e.left + 17. >= left + 17.)
                    .and_then(|e| e.item.ids.first())
                    .cloned(),
            )
        };
        let ids = run.item.ids.clone();
        state.run = None;
        state.press = None;
        state.pane_press = None;
        Some((
            ids,
            TabPlacement {
                pinned,
                before_id: before,
                ..Default::default()
            },
        ))
    });
    if let Some((ids, placement)) = placement {
        update_store(&view.shell, cx, |b| b.place_tabs(&ids, placement));
        true
    } else {
        false
    }
}

/// SplitPart claims a vertical gesture while its parent keeps horizontal split reordering.
pub fn pane(
    view: &BrowserWindow,
    id: &str,
    body: AnyElement,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    if PREVIEW.get() {
        return body;
    }
    let key = format!("pane:{id}");
    let window_id = view.id.clone();
    let item = Item {
        key: key.clone(),
        row: format!("pane:{id}"),
        ids: vec![id.to_owned()],
        pinned: false,
        group: None,
        local: false,
        pane: true,
    };
    let probe = item.clone();
    let press = item;
    let lift = WINDOWS.with_borrow(|windows| {
        windows
            .get(&view.id)
            .and_then(|s| s.run.as_ref())
            .map_or(0., |r| r.motion.frame(&key, crate::motion::now()).lift)
    });
    crate::sidebar::dev::record(
        || serde_json::json!({"kind":"stripPane","window":view.id,"key":key,"at":crate::motion::now(),"lift":lift}),
    );
    div()
        .relative()
        .flex_1()
        .min_w_0()
        .opacity((1. - lift) as f32)
        .child(body)
        .child(
            gpui::canvas(
                move |bounds, _, _| {
                    WINDOWS.with_borrow_mut(|windows| {
                        windows.entry(window_id).or_default().entries.insert(
                            probe.key.clone(),
                            Entry {
                                item: probe,
                                left: f64::from(f32::from(bounds.origin.x)),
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
            cx.listener(move |view, event: &gpui::MouseDownEvent, _, _| {
                WINDOWS.with_borrow_mut(|windows| {
                    windows.entry(view.id.clone()).or_default().pane_press = Some(Press {
                        item: press.clone(),
                        x: f64::from(f32::from(event.position.x)),
                        y: f64::from(f32::from(event.position.y)),
                    })
                });
            }),
        )
        .into_any_element()
}
