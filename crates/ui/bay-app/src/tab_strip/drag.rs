//! The strip's pointer ownership and retained reorder landing.

pub(crate) mod incoming;

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    sync::Arc,
};

use bay_runtime::tab_strip::OwnedLayout;
use bay_runtime::tab_strip::drag::{
    DragEntry as Entry, DragItem as Item, Frame, Reorder, prune_entries, row_entries_from_layout,
    slots_from_entries, strip_bounds_from_layout,
};
use bay_state::{
    Browser,
    store::{GroupPlacement, TabPlacement},
};
use bay_theme::design::TextRole;
use bay_widgets::ui::{ink, typed};
use gpui::{
    AnyElement, Context, MouseButton, MouseMoveEvent, MouseUpEvent, ParentElement, ScrollHandle,
    Styled, Window, div, prelude::*,
};

use crate::{app::update_store, window::BrowserWindow};

#[derive(Clone)]
struct Press {
    item: Item,
    x: f64,
    y: f64,
}
struct Run {
    item: Item,
    source: Entry,
    slot_ids: Vec<Vec<String>>,
    strip_bounds: Option<(f64, f64)>,
    motion: Reorder,
    native: bool,
}
#[derive(Default)]
struct State {
    layout: Option<Rc<OwnedLayout>>,
    space: String,
    scroll: Option<ScrollHandle>,
    base_origin_x: f64,
    origin_y: f64,
    pane_entries: HashMap<String, Entry>,
    press: Option<Press>,
    pane_press: Option<Press>,
    run: Option<Run>,
    suppress: bool,
    last_rev: u64,
}
impl State {
    /// Ends the press and any run.
    fn reset(&mut self) {
        self.run = None;
        self.press = None;
        self.pane_press = None;
    }

    fn origin_x(&self) -> f64 {
        let scroll_x = self
            .scroll
            .as_ref()
            .map_or(0., |handle| f64::from(f32::from(handle.offset().x)));
        self.base_origin_x + scroll_x
    }
}

impl Press {
    fn at(item: Item, event: &gpui::MouseDownEvent) -> Self {
        Self {
            item,
            x: f64::from(f32::from(event.position.x)),
            y: f64::from(f32::from(event.position.y)),
        }
    }
}

/// Captures the strip row's unscrolled window-coordinate origin once per frame instead of probing every tab.
pub(super) fn origin_probe(window_id: String, cut: f32, flare: f32) -> impl IntoElement {
    gpui::canvas(
        move |bounds, _, _| {
            WINDOWS.with_borrow_mut(|windows| {
                let state = windows.entry(window_id).or_default();
                state.base_origin_x =
                    f64::from(f32::from(bounds.origin.x)) - f64::from(cut) + f64::from(flare);
                state.origin_y = f64::from(f32::from(bounds.origin.y));
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
    .pointer_events_none()
}

/// Syncs the current cached layout and scroll handle for layout-derived drag slots.
pub(super) fn sync_layout(
    window_id: &str,
    space: &str,
    layout: Rc<OwnedLayout>,
    scroll: ScrollHandle,
) {
    WINDOWS.with_borrow_mut(|windows| {
        let state = windows.entry(window_id.to_owned()).or_default();
        if state.space != space {
            state.space.clear();
            state.space.push_str(space);
        }
        state.layout = Some(layout);
        state.scroll = Some(scroll);
    });
}

/// Measures a visible split pane where it's drawn, for vertical pane-detach previews.
fn pane_probe(window_id: String, item: Item) -> impl IntoElement {
    gpui::canvas(
        move |bounds, _, _| {
            WINDOWS.with_borrow_mut(|windows| {
                windows.entry(window_id).or_default().pane_entries.insert(
                    item.key.clone(),
                    Entry {
                        item,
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
    .inset_0()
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

/// The currently dragged or pressed item, so virtualization keeps only that block mounted alongside visible items.
pub(super) fn active_item(window_id: &str) -> Option<Item> {
    WINDOWS.with_borrow(|windows| {
        let s = windows.get(window_id)?;
        s.run
            .as_ref()
            .map(|r| r.item.clone())
            .or_else(|| s.press.as_ref().map(|p| p.item.clone()))
            .or_else(|| s.pane_press.as_ref().map(|p| p.item.clone()))
    })
}

fn layout_row(state: &State, b: &Browser, row_kind: &str) -> Vec<Entry> {
    let Some(layout) = state.layout.as_ref() else {
        return Vec::new();
    };
    row_entries_from_layout(
        b,
        layout,
        &state.space,
        row_kind,
        state.origin_x(),
        state.origin_y,
        f64::from(crate::window::layout::TOP_STRIP_HEIGHT),
        f64::from(super::ITEM_TOP) + 0.5,
        f64::from(super::ITEM_HEIGHT) - 1.,
    )
}

pub(super) fn main_entries(window_id: &str, b: &Browser) -> Vec<Entry> {
    WINDOWS.with_borrow(|windows| {
        windows
            .get(window_id)
            .map(|state| layout_row(state, b, "main"))
            .unwrap_or_default()
    })
}

fn row_key(space: &str, pinned: bool, group: Option<&str>) -> String {
    format!(
        "{space}:{}",
        if pinned {
            "dock"
        } else {
            group.unwrap_or("main")
        }
    )
}

#[allow(clippy::too_many_arguments)]
pub fn tab(
    view: &BrowserWindow,
    space: &str,
    ids: &[String],
    pinned: bool,
    group: Option<&str>,
    width: f32,
    body: AnyElement,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    if PREVIEW.get() {
        return body;
    }
    let item = Item {
        key: format!("tabs:{}", ids.join(",")),
        row: row_key(space, pinned, group),
        ids: ids.to_vec(),
        pinned,
        group: group.map(str::to_owned),
        local: false,
        pane: false,
    };
    wrap(view, item, f64::from(width), body, cx)
}

pub fn group(
    view: &BrowserWindow,
    space: &str,
    id: &str,
    width: f32,
    body: AnyElement,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let (ids, pinned) = view
        .shell
        .read(cx)
        .store
        .groups
        .get(id)
        .map_or((Vec::new(), false), |g| (g.tab_ids.clone(), g.pinned));
    let item = Item {
        key: format!("group:{id}"),
        row: row_key(space, false, None),
        ids,
        pinned,
        group: Some(id.to_owned()),
        local: true,
        pane: false,
    };
    wrap(view, item, f64::from(width), body, cx)
}

fn wrap(
    view: &BrowserWindow,
    item: Item,
    width: f64,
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
    let press = item.clone();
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
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, event: &gpui::MouseDownEvent, _, cx| {
                cx.stop_propagation();
                land(view, true, cx);
                WINDOWS.with_borrow_mut(|windows| {
                    let state = windows.entry(view.id.clone()).or_default();
                    state.suppress = false;
                    state.press = Some(Press::at(press.clone(), event));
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
            let b = &view.shell.read(cx).store;
            let entries: Vec<Entry> = if press.item.pane {
                state
                    .pane_entries
                    .get(&press.item.key)
                    .cloned()
                    .into_iter()
                    .collect()
            } else {
                let row_kind = if press.item.local {
                    "main"
                } else if press.item.pinned {
                    "dock"
                } else {
                    press.item.group.as_deref().unwrap_or("main")
                };
                layout_row(state, b, row_kind)
            };
            let Some(from) = entries
                .iter()
                .position(|entry| entry.item.key == press.item.key)
            else {
                return false;
            };
            let source = entries[from].clone();
            let slot_ids = entries.iter().map(|e| e.item.ids.clone()).collect();
            let slots = slots_from_entries(&entries);
            let strip_bounds = state
                .layout
                .as_ref()
                .and_then(|layout| strip_bounds_from_layout(layout, state.origin_x()));
            let mut item = press.item.clone();
            if !item.local
                && !item.pane
                && item.ids.len() == 1
                && let Some(selected) = b
                    .selection
                    .get(&view.id)
                    .filter(|selected| selected.len() > 1 && selected.contains(&item.ids[0]))
            {
                item.ids = b
                    .visible_tab_ids(&view.id, None)
                    .into_iter()
                    .filter(|id| {
                        selected.contains(id)
                            && b.tabs.get(id).is_some_and(|t| t.pinned == item.pinned)
                    })
                    .collect();
            }
            state.run = Some(Run {
                item,
                source,
                slot_ids,
                strip_bounds,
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
        let lifted = !run.item.local && run.item.ids.len() == 1 && y > run.source.top + 42. + 12.;
        let range = (!run.item.local && !run.item.pane && run.item.group.is_none()).then(|| {
            let (left, right) = run.strip_bounds.unwrap_or((0., 173.));
            let source = &run.motion.slots[run.motion.from];
            (left - source.left, right - source.left - source.width)
        });
        run.motion.travel_bounded(dx, lifted, range, now, reduced);
        true
    });
    if changed {
        let outside = outside(window, x, y);
        let transfer = WINDOWS.with_borrow_mut(|windows| {
            let state = windows.get_mut(&view.id)?;
            let run = state.run.as_mut()?;
            let press = state.press.as_ref()?;
            let source = &run.source;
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

/// Whether (`x`, `y`) is past the window's edges.
fn outside(window: &Window, x: f64, y: f64) -> bool {
    let size = window.viewport_size();
    x < 0.
        || y < 0.
        || x > f64::from(f32::from(size.width))
        || y > f64::from(f32::from(size.height))
}

pub fn release(view: &mut BrowserWindow, _: &MouseUpEvent, cx: &mut Context<BrowserWindow>) {
    if transfer_dock(view, cx) {
        return;
    }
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
            state.reset();
        }
        let shell = view.shell.read(cx);
        let rev = shell.revision();
        let b = &shell.store;
        if !state.pane_entries.is_empty() && state.last_rev != rev {
            state.last_rev = rev;
            prune_entries(b, &view.id, &mut state.pane_entries);
        }
        if state.run.as_ref().is_some_and(|run| run.item.ids.iter().all(|id| !b.tabs.contains_key(id))) {
            state.reset();
        }
        crate::sidebar::dev::record(|| {
            let mut slots = layout_row(state, b, "dock");
            slots.extend(layout_row(state, b, "main"));
            slots.extend(state.pane_entries.values().cloned());
            serde_json::json!({
                "kind":"stripSlots",
                "window":view.id,
                "at":crate::motion::now(),
                "slots":slots.iter().map(|e| serde_json::json!({"key":e.item.key,"row":e.item.row,"left":e.left,"top":e.top,"width":e.width,"height":e.height})).collect::<Vec<_>>(),
            })
        });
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
    let others: Vec<&[String]> = run
        .slot_ids
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != run.motion.from)
        .map(|(_, ids)| ids.as_slice())
        .collect();
    let before = others
        .iter()
        .skip(run.motion.to)
        .flat_map(|ids| ids.iter())
        .find(|id| !run.item.ids.contains(id))
        .cloned();
    update_store(&view.shell, cx, |b| {
        commit(b, &run.item, &others, run.motion.to, before)
    });
}

fn commit(b: &mut Browser, item: &Item, others: &[&[String]], to: usize, before: Option<String>) {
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
    if !item.pinned && item.ids.len() == 1 {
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
            .or_else(|| others.last().and_then(|ids| ids.last()));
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
                let first = self.ids[0].as_str();
                let paint = super::Paint::new(view, &theme, first, cx);
                if self.pane {
                    let title = view
                        .shell
                        .read(cx)
                        .store
                        .tabs
                        .get(first)
                        .map(crate::sidebar::tab_title)
                        .unwrap_or_default();
                    typed(div(), TextRole::Support)
                        .text_color(ink(paint.roles.text))
                        .flex()
                        .items_center()
                        .size_full()
                        .child(super::favicon(view, &theme, first, 14., cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .ml(gpui::px(7.))
                                .child(crate::site::fade_text_over(title, 24.)),
                        )
                        .into_any_element()
                } else if self.pinned {
                    super::pinned_cell(view, &paint, first, true, cx)
                } else if self.ids.len() == 1 {
                    super::tab_chip(view, &paint, first, self.width, true, None, None, cx)
                } else {
                    super::split_chip(view, &paint, &self.ids, self.width, first, None, cx)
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
    let placement = {
        let b = &view.shell.read(cx).store;
        WINDOWS.with_borrow_mut(|windows| {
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
            let dock = layout_row(state, b, "dock");
            let main = layout_row(state, b, "main");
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
            state.reset();
            Some((
                ids,
                TabPlacement {
                    pinned,
                    before_id: before,
                    ..Default::default()
                },
            ))
        })
    };
    if let Some((ids, placement)) = placement {
        update_store(&view.shell, cx, |b| {
            if !placement.pinned {
                b.bring_favorites(&view.id, &ids);
            }
            b.place_tabs(&ids, placement)
        });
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
    let item = Item {
        key: key.clone(),
        row: key.clone(),
        ids: vec![id.to_owned()],
        pinned: false,
        group: None,
        local: false,
        pane: true,
    };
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
        .child(pane_probe(view.id.clone(), item.clone()))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, event: &gpui::MouseDownEvent, _, _| {
                WINDOWS.with_borrow_mut(|windows| {
                    windows.entry(view.id.clone()).or_default().pane_press =
                        Some(Press::at(item.clone(), event))
                });
            }),
        )
        .into_any_element()
}

pub fn forget_closed(b: &bay_state::Browser) {
    WINDOWS.with_borrow_mut(|m| m.retain(|w, _| b.windows.contains_key(w)));
}
