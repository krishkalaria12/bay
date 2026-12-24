//! Sidebar drag geometry, source collapse, insertion gaps and the retained landing picture.

use crate::window::BrowserWindow;
use bay_runtime::{
    sidebar::{DragSource, RowKind, SidebarLayout},
    sidebar_drag::{Landing as Position, Motion, scroll_speed},
};
use bay_theme::Theme;
use bay_widgets::color;
use gpui::{
    AnyElement, App, Bounds, Context, Entity, Global, IntoElement, ParentElement, Pixels, Point,
    Render, SharedString, Styled, WeakEntity, Window, div, prelude::*, px,
};
use std::collections::HashMap;

#[derive(Clone, Copy, Default)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}
#[derive(Default)]
struct Anchors(HashMap<(String, String), Rect>);
impl Global for Anchors {}

pub fn anchor(window: &str, key: &str, indent: f64, gap: f64, lead: f64) -> impl IntoElement {
    let pair = (window.to_owned(), key.to_owned());
    gpui::canvas(
        move |bounds: Bounds<Pixels>, _, cx| {
            cx.default_global::<Anchors>().0.insert(
                pair,
                Rect {
                    x: f64::from(f32::from(bounds.origin.x)) + indent,
                    y: f64::from(f32::from(bounds.origin.y)) + lead,
                    w: (f64::from(f32::from(bounds.size.width)) - indent).max(0.),
                    h: (f64::from(f32::from(bounds.size.height)) - gap - lead).max(0.),
                },
            );
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

/// Where the row was last drawn in the window.
pub fn row_rect(window: &str, key: &str, cx: &App) -> Option<bay_runtime::clear_specks::RowRect> {
    let anchors = &cx.try_global::<Anchors>()?.0;
    let r = anchors.get(&(window.to_owned(), key.to_owned()))?;
    Some(bay_runtime::clear_specks::RowRect {
        x: r.x,
        y: r.y,
        width: r.w,
        height: r.h,
    })
}

#[derive(Default)]
pub struct State {
    pub motion: Motion,
    run: Option<Run>,
    landing: Option<Landing>,
}

impl State {
    pub(super) fn source(&self) -> Option<&DragSource> {
        self.run.as_ref().map(|run| &run.source)
    }

    pub fn is_idle(&self) -> bool {
        self.run.is_none() && self.landing.is_none() && self.motion.is_idle()
    }
}
struct Run {
    keys: Vec<String>,
    frame: Rect,
    grab: Point<Pixels>,
    ghost: Entity<Ghost>,
    tile: bool,
    start_scroll: f64,
    source: DragSource,
    scroll: Option<(Point<Pixels>, Bounds<Pixels>)>,
    scrolled_at: f64,
    layout: SidebarLayout,
}
struct Landing {
    key: String,
    ghost: Entity<Ghost>,
    position: Position,
}
#[derive(Clone)]
struct Picture {
    view: WeakEntity<BrowserWindow>,
    theme: std::rc::Rc<Theme>,
    source: DragSource,
    count: usize,
    tile: bool,
    width: f32,
    height: f32,
    icon: f32,
}
pub struct Ghost {
    title: SharedString,
    fill: gpui::Rgba,
    text: gpui::Rgba,
    picture: Option<Picture>,
    over_easels: bool,
}
impl Render for Ghost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(p) = &self.picture else {
            return div()
                .w(px(200.))
                .h(px(36.))
                .bg(self.fill)
                .text_color(self.text)
                .child(self.title.clone())
                .into_any_element();
        };
        // The tab preview is as wide as the sidebar and would cover the highlighted name.
        if self.over_easels {
            return div().into_any_element();
        }
        let glyph = p
            .view
            .update(cx, |view, cx| {
                super::rows::ghost_icon(&view.shell, &p.theme, &p.source, p.icon, cx)
            })
            .ok();
        let tokens = bay_widgets::tokens::sidebar_tokens(p.theme.dark);
        div()
            .relative()
            .w(px(p.width))
            .h(px(p.height))
            .pointer_events_none()
            .child(
                div()
                    .size_full()
                    .rounded(px(10.))
                    .border(px(0.5))
                    .border_color(tokens.drag_border)
                    .bg(if p.theme.dark {
                        gpui::rgb(0x0f0f14)
                    } else {
                        gpui::rgb(0xffffff)
                    })
                    .opacity(0.96)
                    .shadow(vec![gpui::BoxShadow {
                        color: gpui::hsla(0., 0., 0., if p.theme.dark { 0.45 } else { 0.18 }),
                        offset: gpui::point(px(0.), px(4.)),
                        blur_radius: px(10.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .pl(px(if p.tile { 0. } else { 9. }))
                    .pr(px(6.))
                    .flex()
                    .items_center()
                    .when(p.tile, |d| d.justify_center())
                    .children(glyph)
                    .when(!p.tile, |d| {
                        d.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h(px(18.))
                                .ml(px(7.))
                                .text_size(px(13.))
                                .font_weight(
                                    if matches!(
                                        p.source,
                                        DragSource::Group(_) | DragSource::Folder(_)
                                    ) {
                                        gpui::FontWeight::MEDIUM
                                    } else {
                                        gpui::FontWeight::NORMAL
                                    },
                                )
                                .text_color(color(&p.theme.text_primary))
                                .child(crate::site::fade_text_over(self.title.to_string(), 24.)),
                        )
                    }),
            )
            .when(p.count > 1, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(-6.))
                        .right(px(-4.))
                        .min_w(px(18.))
                        .h(px(18.))
                        .px(px(5.))
                        .rounded(px(9.))
                        .bg(color(&p.theme.accent))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(11.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(gpui::white())
                        .child(p.count.to_string()),
                )
            })
            .into_any_element()
    }
}

pub fn begin(
    owner: &WeakEntity<BrowserWindow>,
    drag: &super::SidebarDrag,
    grab: Point<Pixels>,
    label: (SharedString, gpui::Rgba, gpui::Rgba),
    window: &mut Window,
    cx: &mut App,
) -> Entity<Ghost> {
    let (title, fill, text) = label;
    let view = owner.upgrade();
    let window_id = &drag.window_id;
    let setup = view.as_ref().map(|view| {
        let v = view.read(cx);
        let b = &v.shell.read(cx).store;
        let ids = drag.source.tab_ids(b);
        let tile = matches!(drag.source, DragSource::Tabs { tile: true, .. });
        let keys = match &drag.source {
            DragSource::Group(id) => vec![format!("g:{id}")],
            DragSource::Folder(id) => vec![format!("f:{id}")],
            DragSource::Tabs {
                ids, split: true, ..
            } => b
                .splits
                .values()
                .find(|s| ids.iter().all(|id| s.tab_ids.contains(id)))
                .map_or_else(
                    || ids.iter().map(|id| format!("t:{id}")).collect(),
                    |s| vec![format!("s:{}", s.id)],
                ),
            DragSource::Tabs { ids, .. } => ids.iter().map(|id| format!("t:{id}")).collect(),
        };
        let metrics = bay_runtime::sidebar::metrics(b);
        let fallback = Rect {
            x: f64::from(f32::from(window.mouse_position().x - grab.x)),
            y: f64::from(f32::from(window.mouse_position().y - grab.y)),
            w: super::inner_width(v.sidebar_width(cx)) as f64,
            h: metrics.row,
        };
        let frame = keys
            .first()
            .and_then(|key| {
                cx.try_global::<Anchors>()?
                    .0
                    .get(&(window_id.to_owned(), key.clone()))
                    .copied()
            })
            .unwrap_or(fallback);
        let theme = v.theme(window, cx);
        (
            keys,
            frame,
            Picture {
                view: view.downgrade(),
                theme,
                source: drag.source.clone(),
                count: ids.len(),
                tile,
                width: frame.w as f32,
                height: if tile {
                    metrics.tile
                } else {
                    frame.h.min(metrics.row)
                } as f32,
                icon: metrics.icon as f32,
            },
        )
    });
    let picture = setup.as_ref().map(|(_, _, p)| p.clone());
    let ghost = cx.new(|_| Ghost {
        title,
        fill,
        text,
        picture,
        over_easels: false,
    });
    if let (Some(view), Some((keys, frame, p))) = (view, setup) {
        let now = crate::motion::now();
        let reduced = cx.reduce_motion();
        let source = drag.source.clone();
        view.update(cx, |view, cx| {
            view.sidebar.hover = None;
            view.sidebar.hover_ticket += 1;
            view.sidebar.pressed_tile = None;
            let sizes = keys
                .iter()
                .map(|key| {
                    let r = cx
                        .try_global::<Anchors>()
                        .and_then(|anchors| anchors.0.get(&(window_id.to_owned(), key.clone())))
                        .copied()
                        .unwrap_or(frame);
                    (key.clone(), if p.tile { r.w } else { r.h }, p.tile)
                })
                .collect::<Vec<_>>();
            view.sidebar.drag.motion.begin(sizes, now, reduced);
            view.sidebar.drag.run = Some(Run {
                keys,
                frame,
                grab,
                ghost: ghost.clone(),
                tile: p.tile,
                start_scroll: f64::from(f32::from(view.sidebar.scroll.offset().y)),
                source,
                scroll: None,
                scrolled_at: now,
                layout: current_layout(view, window_id, cx),
            });
            view.sidebar.drag.landing = None;
            cx.notify();
        });
    }
    ghost
}

pub fn retarget(view: &mut BrowserWindow, layout: &SidebarLayout, cx: &mut Context<BrowserWindow>) {
    let Some(run) = &view.sidebar.drag.run else {
        return;
    };
    let now = crate::motion::now();
    let b = &view.shell.read(cx).store;
    let metrics = bay_runtime::sidebar::metrics(b);
    let count = run.source.tab_ids(b).len();
    let target = view
        .sidebar
        .target
        .as_ref()
        .and_then(|t| t.gap_before.as_deref());
    let (key,kind)=match target {
        Some("tail:tiles")=>(None,"tile"),
        Some(tail) if tail.starts_with("tail:")=>(super::rows::tail_row(&layout.rows,tail),"after"),
        Some(key) if key.starts_with("t:") && layout.rows.iter().any(|r|matches!(&r.kind,RowKind::Tiles{ids,..} if ids.iter().any(|id|key==format!("t:{id}"))))=>(Some(key.to_owned()),"tile"),
        Some(key)=>(Some(key.to_owned()),"before"),None=>(None,"before"),
    };
    let pitch = if kind == "tile" {
        layout
            .rows
            .iter()
            .find_map(|r| match r.kind {
                RowKind::Tiles { tile_width, .. } => Some(tile_width + 6.),
                _ => None,
            })
            .unwrap_or(run.frame.w + 6.)
    } else if matches!(run.source, DragSource::Group(_) | DragSource::Folder(_)) {
        run.frame.h + 2.
    } else {
        metrics.row * count.max(1) as f64 + 2.
    };
    view.sidebar.drag.motion.target(
        key.as_deref().map(|key| (kind, key)),
        pitch,
        now,
        cx.reduce_motion(),
    );
}

pub fn end(
    view: &mut BrowserWindow,
    point: Point<Pixels>,
    commit: bool,
    cx: &mut Context<BrowserWindow>,
) {
    let Some(run) = view.sidebar.drag.run.take() else {
        return;
    };
    let now = crate::motion::now();
    let target = if commit {
        view.sidebar.target.as_ref()
    } else {
        None
    };
    let x = f64::from(f32::from(point.x - run.grab.x));
    let y = f64::from(f32::from(point.y - run.grab.y));
    let width = view.sidebar_width(cx) as f64;
    let right = view.shell.read(cx).store.settings.str("sidebarPosition") == Some("right");
    let on_page = commit
        && if right {
            f64::from(f32::from(point.x)) < run.frame.x - width + run.frame.w - 40.
        } else {
            f64::from(f32::from(point.x)) > width + 40.
        };
    let retain = !run.ghost.read(cx).over_easels
        && run.keys.len() == 1
        && !run.tile
        && !target.is_some_and(|t| {
            t.into.is_some() || matches!(&t.drop,bay_runtime::sidebar::Drop::Tabs(p) if p.pinned)
        })
        && !on_page;
    let key = run.keys.first().cloned().unwrap_or_default();
    let mut to = Rect {
        y: run.frame.y + f64::from(f32::from(view.sidebar.scroll.offset().y)) - run.start_scroll,
        ..run.frame
    };
    if let Some(target) = target.and_then(|t| t.gap_before.as_deref()) {
        let (anchor, after) = if target.starts_with("tail:") {
            let layout = current_layout(view, &view.id, cx);
            (super::rows::tail_row(&layout.rows, target), true)
        } else {
            (Some(target.to_owned()), false)
        };
        if let Some((anchor, r)) = anchor.and_then(|key| {
            cx.try_global::<Anchors>()
                .and_then(|a| a.0.get(&(view.id.clone(), key.clone())))
                .map(|r| (key, *r))
        }) {
            let closing = cx.try_global::<Anchors>().map_or(0., |anchors| {
                anchors
                    .0
                    .iter()
                    .filter(|((w, _), a)| w == &view.id && a.y <= r.y)
                    .map(|((_, k), a)| {
                        view.sidebar.drag.motion.gap("before", k, now)
                            + if a.y + a.h <= r.y {
                                view.sidebar.drag.motion.gap("after", k, now)
                            } else {
                                0.
                            }
                    })
                    .sum::<f64>()
            });
            let source = if anchor != key && run.frame.y < r.y {
                view.sidebar.drag.motion.size(&key, now)
            } else {
                0.
            };
            to = Rect {
                y: if after {
                    r.y + r.h + 2. - closing - source
                } else {
                    r.y - closing - source
                },
                ..r
            };
        }
    }
    view.sidebar
        .drag
        .motion
        .finish(retain.then_some(key.clone()));
    if retain {
        view.sidebar.drag.landing = Some(Landing {
            key,
            ghost: run.ghost,
            position: Position::new((x, y), (to.x, to.y), now, cx.reduce_motion()),
        });
    }
    if !commit {
        view.sidebar.target = None;
    }
    cx.notify();
}

pub fn cancel(
    view: &mut BrowserWindow,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> bool {
    if view.sidebar.drag.run.is_none() {
        return false;
    }
    end(view, window.mouse_position(), false, cx);
    cx.stop_active_drag(window);
    cx.notify();
    true
}

pub(super) fn over_easels(view: &BrowserWindow, over: bool, cx: &mut App) {
    if let Some(run) = &view.sidebar.drag.run
        && run.ghost.read(cx).over_easels != over
    {
        run.ghost.update(cx, |ghost, cx| {
            ghost.over_easels = over;
            cx.notify();
        });
    }
}

pub fn scroll(view: &mut BrowserWindow, point: Point<Pixels>, bounds: Bounds<Pixels>) {
    if let Some(run) = &mut view.sidebar.drag.run {
        run.scroll = bounds.contains(&point).then_some((point, bounds));
    }
}

pub fn sample(
    view: &mut BrowserWindow,
    frames: &mut [bay_runtime::sidebar_rows::Frame],
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) {
    let now = crate::motion::now();
    if view.sidebar.drag.run.is_some() && !cx.has_active_drag() {
        finish_in_strip(view);
    }
    let mut changed = false;
    if let Some(run) = &mut view.sidebar.drag.run
        && let Some((point, bounds)) = run.scroll
    {
        let speed = scroll_speed(
            f64::from(f32::from(point.y)),
            f64::from(f32::from(bounds.origin.y)),
            f64::from(f32::from(bounds.bottom())),
        );
        if speed != 0. {
            window.request_animation_frame();
            if now - run.scrolled_at >= 0.016 {
                let offset = view.sidebar.scroll.offset();
                view.sidebar.scroll.set_offset(gpui::point(
                    offset.x,
                    px((f64::from(f32::from(offset.y)) - speed).min(0.) as f32),
                ));
                run.scrolled_at = now;
                changed = true;
            }
        }
    }
    if changed {
        cx.notify();
    }
    if view
        .sidebar
        .drag
        .landing
        .as_ref()
        .is_some_and(|l| !l.position.moving(now))
    {
        view.sidebar.drag.landing = None;
        view.sidebar.drag.motion.landing = None;
    }
    view.sidebar.drag.motion.apply(frames, now);
    if view.sidebar.drag.motion.moving(now) || view.sidebar.drag.landing.is_some() {
        window.request_animation_frame();
    }
    super::dev::record(
        || serde_json::json!({"kind":"sidebarDrag","window":view.id,"at":now,"motion":view.sidebar.drag.motion.describe(now),"landing":view.sidebar.drag.landing.as_ref().map(|l|serde_json::json!({"key":l.key,"x":l.position.value(now).0,"y":l.position.value(now).1}))}),
    );
}

pub fn retarget_scroll(
    view: &mut BrowserWindow,
    layout: &SidebarLayout,
    cx: &mut Context<BrowserWindow>,
) {
    let input = view.sidebar.drag.run.as_ref().and_then(|r| {
        r.scroll.map(|(point, bounds)| {
            (
                super::SidebarDrag {
                    source: r.source.clone(),
                    window_id: view.id.clone(),
                },
                point,
                bounds,
            )
        })
    });
    if let Some((drag, point, bounds)) = input {
        let offset = view.sidebar.scroll.offset();
        let x = f64::from(f32::from(point.x - bounds.origin.x))
            - crate::window::layout::SIDEBAR_INSET as f64;
        let y = f64::from(f32::from(point.y - bounds.origin.y - offset.y));
        let width = super::inner_width(view.sidebar_width(cx)) as f64;
        view.sidebar_drag_moved(&drag, layout, width, x, y, point, cx);
    }
}

/// The window's rows as they stand, at its sidebar's width.
fn current_layout(view: &BrowserWindow, window_id: &str, cx: &App) -> SidebarLayout {
    let b = &view.shell.read(cx).store;
    let width = super::inner_width(view.sidebar_width(cx)) as f64;
    super::sidebar_layout(b, window_id, None, width, super::field_shown(b, window_id))
}

pub fn landing(view: &BrowserWindow) -> Option<AnyElement> {
    view.sidebar.drag.landing.as_ref().map(|l| {
        let (x, y) = l.position.value(crate::motion::now());
        div()
            .absolute()
            .left(px(x as f32))
            .top(px(y as f32))
            .pointer_events_none()
            .child(l.ghost.clone())
            .into_any_element()
    })
}

pub fn finish_in_strip(view: &mut BrowserWindow) {
    view.sidebar.drag = State::default();
    view.sidebar.target = None;
}

pub fn original_layout(view: &BrowserWindow) -> Option<&SidebarLayout> {
    view.sidebar.drag.run.as_ref().map(|run| &run.layout)
}
