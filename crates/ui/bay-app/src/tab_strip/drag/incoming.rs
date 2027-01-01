//! TabStripIncomingGap: native sidebar drags make room for their eventual top-strip placement.
use super::{Entry, WINDOWS};
use crate::{
    app::update_store,
    sidebar::{SidebarDrag, drag_motion},
    window::BrowserWindow,
};
use bay_runtime::motion::Tween;
use bay_state::store::TabPlacement;
use gpui::{Context, MouseMoveEvent, MouseUpEvent, Window};
use std::{cell::RefCell, collections::HashMap};

#[derive(Default)]
struct Incoming {
    basis: Vec<Entry>,
    gaps: HashMap<String, Tween>,
    target: Option<Target>,
    drag: Option<SidebarDrag>,
}
#[derive(Clone)]
struct Target {
    key: String,
    after: bool,
    before: Option<String>,
}
thread_local! {static RUNS:RefCell<HashMap<String,Incoming>>=RefCell::default();}
thread_local! {static SOURCES:RefCell<HashMap<String,String>>=RefCell::default();}
const CURVE: [f64; 4] = [1. / 3., 1., 2. / 3., 1.];
pub fn margins(window: &str, key: &str) -> (f64, f64) {
    RUNS.with_borrow(|runs| {
        runs.get(window).map_or((0., 0.), |s| {
            let now = crate::motion::now();
            (
                s.gaps.get(key).map_or(0., |t| t.value(now)),
                s.gaps
                    .get(&format!("after:{key}"))
                    .map_or(0., |t| t.value(now)),
            )
        })
    })
}
pub fn pointer(
    view: &mut BrowserWindow,
    drag: &SidebarDrag,
    event: &MouseMoveEvent,
    cx: &mut Context<BrowserWindow>,
) {
    let x = f64::from(f32::from(event.position.x));
    let y = f64::from(f32::from(event.position.y));
    let b = &view.shell.read(cx).store;
    let top = b
        .windows
        .get(&view.id)
        .is_some_and(|w| w.tab_layout.as_deref().or(b.settings.str("tabLayout")) == Some("top"));
    let allowed = top && drag.window_id != view.id && (0. ..=66.).contains(&y) && x >= 78.;
    let now = crate::motion::now();
    if !allowed {
        let reduced = cx.reduce_motion();
        let changed = RUNS.with_borrow_mut(|runs| {
            let Some(s) = runs.get_mut(&view.id) else {
                return false;
            };
            let mut changed = s.target.take().is_some();
            s.drag = None;
            for tween in s.gaps.values_mut() {
                if reduced {
                    if tween.to != 0. || tween.value(now) != 0. {
                        *tween = Tween::still(0.);
                        changed = true;
                    }
                } else if tween.to != 0. {
                    tween.to(0., 0.12, CURVE, now, 0.);
                    changed = true;
                }
            }
            changed
        });
        if changed {
            cx.notify();
        }
        return;
    }
    let ids = drag.source.tab_ids(b);
    RUNS.with_borrow_mut(|runs| {
        let s = runs.entry(view.id.clone()).or_default();
        if s.basis.is_empty() {
            s.basis = WINDOWS.with_borrow(|windows| {
                windows
                    .get(&view.id)
                    .map(|s| s.entries.values().cloned().collect())
                    .unwrap_or_default()
            });
        }
        let mut row = s
            .basis
            .iter()
            .filter(|e| {
                !e.item.ids.iter().any(|id| ids.contains(id)) && e.item.row.ends_with(":main")
            })
            .collect::<Vec<_>>();
        row.sort_by(|a, b| a.left.total_cmp(&b.left));
        let geometry = row
            .iter()
            .map(|e| (e.left, e.width, e.item.local && e.item.pinned))
            .collect::<Vec<_>>();
        let index =
            bay_runtime::tab_strip::drag::incoming_index(&geometry, x, y).unwrap_or(row.len());
        let entry = row.get(index).or_else(|| row.last());
        let target = Some(Target {
            key: entry.map_or_else(|| "tail:empty".into(), |entry| entry.item.key.clone()),
            after: entry.is_some() && index == row.len(),
            before: row.get(index).and_then(|e| e.item.ids.first()).cloned(),
        });
        let gap = target.as_ref().map(|t| {
            if t.after {
                format!("after:{}", t.key)
            } else {
                t.key.clone()
            }
        });
        if let Some(gap) = &gap {
            s.gaps
                .entry(gap.clone())
                .or_insert_with(|| Tween::still(0.));
        }
        let pitch = s
            .basis
            .iter()
            .find(|e| !e.item.local && !e.item.pane && !e.item.pinned)
            .map_or(173., |e| e.width / e.item.ids.len().max(1) as f64)
            + 4.;
        for (key, tween) in &mut s.gaps {
            let to = if gap.as_ref() == Some(key) { pitch } else { 0. };
            if cx.reduce_motion() {
                *tween = Tween::still(to)
            } else if tween.to != to {
                tween.to(to, 0.12, CURVE, now, 0.);
            }
        }
        s.target = target;
        s.drag = Some(drag.clone());
    });
    cx.notify();
}
pub fn tick(view: &BrowserWindow, window: &mut Window, cx: &gpui::App) {
    let now = crate::motion::now();
    RUNS.with_borrow_mut(|runs|{
        let Some(s)=runs.get_mut(&view.id)else{return};
        if !cx.has_active_drag() && s.target.is_some(){s.target=None;s.drag=None;for tween in s.gaps.values_mut(){tween.to(0.,0.12,CURVE,now,0.);}}
        if cx.reduce_motion(){for gap in s.gaps.values_mut(){*gap=Tween::still(gap.to);}}
        if s.gaps.values().any(|v|!v.done(now)){window.request_animation_frame();}
        if s.target.is_none() && s.gaps.values().all(|v|v.done(now)){s.basis.clear();}
        crate::sidebar::dev::record(|| serde_json::json!({"kind":"stripIncoming","window":view.id,"at":now,"target":s.target.as_ref().map(|t|&t.key),"gaps":s.gaps.iter().map(|(k,v)|serde_json::json!({"key":k,"value":v.value(now)})).collect::<Vec<_>>()}));
    });
}

fn take(window: &str) -> Option<(Target, SidebarDrag)> {
    RUNS.with_borrow_mut(|runs| {
        let state = runs.get_mut(window)?;
        let target = state.target.take()?;
        let drag = state.drag.take()?;
        state.gaps.clear();
        state.basis.clear();
        Some((target, drag))
    })
}
fn commit(
    view: &mut BrowserWindow,
    target_id: String,
    target: Target,
    drag: SidebarDrag,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) {
    update_store(&view.shell, cx, |b| {
        let ids = drag.source.tab_ids(b);
        // A drop onto another strip joins that window's space before moving its tabs (windowDrop.ts).
        let space = b
            .windows
            .get(&target_id)
            .filter(|w| !w.incognito && !w.is_small())
            .map(|w| w.space_id.clone());
        if let Some(space) = space {
            for id in &ids {
                if b.tabs.get(id).is_some_and(|t| t.space_id != space) {
                    b.move_tab_to_space(id, &space, Some(&target_id));
                }
            }
        }
        b.move_tabs_to_window(&ids, Some(&target_id));
        b.place_tabs(
            &ids,
            TabPlacement {
                before_id: target.before,
                row: Some(false),
                ..Default::default()
            },
        );
    });
    SOURCES.with_borrow_mut(|routes| {
        routes.remove(&drag.window_id);
    });
    drag_motion::finish_in_strip(view);
    cx.stop_active_drag(window);
    cx.refresh_windows();
    cx.notify();
}
pub fn release(
    view: &mut BrowserWindow,
    event: &MouseUpEvent,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> bool {
    if !cx.has_active_drag() || event.position.y < gpui::px(0.) || event.position.y > gpui::px(66.)
    {
        return false;
    }
    let Some((target, drag)) = take(&view.id) else {
        return false;
    };
    commit(view, view.id.clone(), target, drag, window, cx);
    true
}

/// AppKit keeps a captured drag on its source view; the other window still makes room under that pointer.
pub fn external(
    view: &BrowserWindow,
    drag: &SidebarDrag,
    event: &MouseMoveEvent,
    window: &Window,
    cx: &mut Context<BrowserWindow>,
) {
    if drag.window_id != view.id {
        return;
    }
    let x = f64::from(f32::from(event.position.x));
    let y = f64::from(f32::from(event.position.y));
    let target = super::outside(window, x, y)
        .then(|| {
            bay_runtime::windows::window_under_pointer(&view.shell.read(cx).store, &view.id, x, y)
        })
        .flatten();
    let next = target.as_ref().map(|(id, _, _)| id.clone());
    let old = SOURCES.with_borrow_mut(|routes| {
        if let Some(next) = &next {
            routes.insert(view.id.clone(), next.clone())
        } else {
            routes.remove(&view.id)
        }
    });
    if old.is_none() && target.is_none() {
        return;
    }
    let shell = view.shell.clone();
    let drag = drag.clone();
    let modifiers = event.modifiers;
    let reduced = cx.reduce_motion();
    cx.defer(move |cx| {
        if old.as_ref() != next.as_ref()
            && let Some(old) = old
        {
            RUNS.with_borrow_mut(|runs| {
                if let Some(state) = runs.get_mut(&old) {
                    state.target = None;
                    state.drag = None;
                    for gap in state.gaps.values_mut() {
                        if reduced {
                            *gap = Tween::still(0.);
                        } else {
                            gap.to(0., 0.12, CURVE, crate::motion::now(), 0.);
                        }
                    }
                }
            });
        }
        if let Some((id, x, y)) = target
            && let Some((handle, entity)) = shell.read(cx).window_view(&id, cx)
        {
            let _ = handle.update(cx, |_, _, cx| {
                let _ = entity.update(cx, |view, cx| {
                    pointer(
                        view,
                        &drag,
                        &MouseMoveEvent {
                            position: gpui::point(gpui::px(x as f32), gpui::px(y as f32)),
                            pressed_button: Some(gpui::MouseButton::Left),
                            modifiers,
                        },
                        cx,
                    )
                });
            });
        }
        cx.refresh_windows();
    });
}
pub fn release_external(
    view: &mut BrowserWindow,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> bool {
    if !cx.has_active_drag() {
        return false;
    }
    let id = SOURCES.with_borrow(|routes| routes.get(&view.id).cloned());
    let Some((id, (target, drag))) = id.and_then(|id| take(&id).map(|target| (id, target))) else {
        return false;
    };
    commit(view, id, target, drag, window, cx);
    true
}
