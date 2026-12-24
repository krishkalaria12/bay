//! The card uses its own bounds, including a right sidebar, docked tools and top tabs.
use bay_runtime::{
    layout::drop::{Landing, Placement, landing},
    sidebar::DragSource,
};
use bay_state::{
    Browser,
    store::{OpenPane, SplitSide},
};
use bay_theme::Theme;
use bay_theme::design::{Ground, TextRole, corner, space};
use bay_widgets::color;
use bay_widgets::ui::{ink, typed};
use gpui::{
    AnyElement, App, Bounds, Context, Pixels, Point, SharedString, Window, div, prelude::*, px,
};

use crate::{
    app::update_store,
    sidebar::{SidebarDrag, tab_title},
    window::BrowserWindow,
};

/// The place a dragged tab takes: how thick its outline is, and how strong its fill over the page.
const INCOMING_EDGE: f32 = 2.;
const INCOMING_FILL: f32 = 0.32;
/// How much the other panes' places veil their pages.
const STAYING_FILL: f32 = 0.48;

#[derive(PartialEq)]
pub(crate) struct Preview {
    bounds: Bounds<Pixels>,
    plan: Landing,
}

fn plan(
    view: &BrowserWindow,
    drag: &SidebarDrag,
    bounds: Bounds<Pixels>,
    point: Point<Pixels>,
    cx: &App,
) -> Option<Landing> {
    let DragSource::Tabs {
        ids, split: false, ..
    } = &drag.source
    else {
        return None;
    };
    let [source] = ids.as_slice() else {
        return None;
    };
    let shell = view.shell.read(cx);
    let b = &shell.store;
    let active = b.active_tab_id_ref(&view.id, None)?;
    if drag.window_id != view.id
        || shell.pages_fullscreen(active)
        || b.shown_peek(&view.id).is_some()
    {
        return None;
    }
    let relative = point - bounds.origin;
    let pos = (
        f64::from(f32::from(relative.x)),
        f64::from(f32::from(relative.y)),
    );
    landing(b, &view.id, source, view.card_size, pos)
}

pub(super) fn moved(
    view: &mut BrowserWindow,
    event: &gpui::DragMoveEvent<SidebarDrag>,
    _: &mut Window,
    cx: &mut Context<BrowserWindow>,
) {
    let bounds = event.bounds;
    let next = plan(view, event.drag(cx), bounds, event.event.position, cx)
        .map(|plan| Preview { bounds, plan });
    if view.split_drop != next {
        view.split_drop = next;
        cx.notify();
    }
}

fn released(
    view: &mut BrowserWindow,
    drag: &SidebarDrag,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) {
    let Some(preview) = view.split_drop.take() else {
        return;
    };
    cx.notify();
    // Never commit a different destination if the layout changed under the pointer.
    if plan(view, drag, preview.bounds, window.mouse_position(), cx).as_ref() != Some(&preview.plan)
    {
        return;
    }
    update_store(&view.shell, cx, |b| commit(b, &view.id, preview.plan));
}

pub(super) fn metric(b: &Browser, window: &str, action: &'static str) {
    if b.windows.get(window).is_some_and(|w| !w.incognito) {
        crate::telemetry::record("browser_action", serde_json::json!({"action":action}));
    }
}

pub(super) fn commit(b: &mut Browser, window: &str, plan: Landing) {
    let Landing {
        source,
        anchor,
        placement,
        ..
    } = plan;
    b.record_sidebar_edit(Some(window), |b| match placement {
        Placement::Merge(side) => {
            let pane = OpenPane {
                tab_id: Some(source),
                anchor_tab_id: Some(anchor),
                side,
                ..Default::default()
            };
            let _ = crate::feature_metrics::split(b, "card", window, pane);
        }
        Placement::Swap => {
            let Some(split) = b.split_of(&source) else {
                return;
            };
            let index = |key: &str| split.tab_ids.iter().position(|id| id == key);
            if let (Some(i), Some(j)) = (index(&source), index(&anchor)) {
                b.move_pane(&source, j as isize - i as isize);
                b.activate(&source, Some(window));
                metric(b, window, "split_reordered");
            }
        }
        Placement::Detach => {
            b.remove_tab_from_split(&source);
            b.activate(&source, Some(window));
            metric(b, window, "split_detached");
        }
    });
}

pub(super) fn overlay(
    view: &BrowserWindow,
    theme: &Theme,
    window: &Window,
    cx: &Context<BrowserWindow>,
) -> Option<AnyElement> {
    if !cx.has_active_drag() {
        return None;
    }
    let preview = view.split_drop.as_ref()?;
    let plan = &preview.plan;
    let b = &view.shell.read(cx).store;
    if !preview.bounds.contains(&window.mouse_position()) || !b.tabs.contains_key(&plan.source) {
        return None;
    }
    let label = match plan.placement {
        Placement::Merge(SplitSide::Left) => "Split left",
        Placement::Merge(SplitSide::Right) => "Split right",
        Placement::Merge(SplitSide::Top) => "Split above",
        Placement::Merge(SplitSide::Bottom) => "Split below",
        Placement::Swap => "Swap panes",
        Placement::Detach => "Detach pane",
    };
    let (r, panel) = (&theme.roles(Ground::Window), &theme.roles(Ground::Panel));
    // The native page blocks hits on its parents. Receive the drop on the preview
    // above it, while the card keeps tracking the drag in the capture phase.
    let mut layer = div()
        .absolute()
        .inset_0()
        .on_drop::<SidebarDrag>(cx.listener(released))
        .overflow_hidden();
    for (tab, rect) in &plan.geometry.panes {
        let incoming = tab == &plan.source;
        let title = if incoming {
            label.to_string()
        } else {
            tab_title(b.tabs.get(tab)?)
        };
        let accent = ink(r.accent);
        let (edge, outline, fill) = if incoming {
            (INCOMING_EDGE, accent, accent.opacity(INCOMING_FILL))
        } else {
            (
                1.,
                ink(r.mark_edge),
                color(&theme.card).opacity(STAYING_FILL),
            )
        };
        layer = layer.child(
            div()
                .absolute()
                .left(px(rect.x as f32))
                .top(px(rect.y as f32))
                .w(px(rect.width as f32))
                .h(px(rect.height as f32))
                .rounded(px(super::layout::CARD_RADIUS))
                .border(px(edge))
                .border_color(outline)
                .bg(fill)
                .flex()
                .items_center()
                .justify_center()
                .child(
                    typed(div(), TextRole::Label)
                        .max_w(gpui::relative(0.82))
                        .rounded(px(corner::CONTROL))
                        .px(px(space::ROW))
                        .py(px(space::LABEL))
                        .bg(ink(panel.panel))
                        .text_color(ink(panel.text))
                        .border_1()
                        .border_color(ink(panel.panel_edge))
                        .truncate()
                        .child(SharedString::from(title)),
                ),
        );
    }
    Some(layer.into_any_element())
}
