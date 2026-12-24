//! The line between two panes: dragged, moved with the arrow keys, or double-clicked to even the panes.
use bay_runtime::layout::{
    DIVIDER_LEAP, DIVIDER_STEP, Divider, DividerKind, DividerMove, divider_share, divider_sizes,
    move_divider, resize, set_divider,
};
use bay_state::model::SplitView;
use bay_theme::design::{Roles, corner, space};
use bay_widgets::ui::{Ring, focus_ring, ink};
use gpui::{
    AccessibleAction, AnyElement, App, Context, CursorStyle, DragMoveEvent, Entity, MouseButton,
    Orientation, Role, SharedString, Window, div, prelude::*, px,
};

use super::{CardLayout, NoPreview};
use crate::app::{Shell, update_store};
use crate::diagnostics::hit;
use crate::window::BrowserWindow;

/// How far past the gap it takes the pointer, on each side.
const REACH: f32 = 2.;

/// A divider being dragged: where the drag started, and the shares then.
#[derive(Clone, Debug)]
pub struct DividerDrag {
    split_id: String,
    kind: DividerKind,
    vertical: bool,
    sizes: Vec<f64>,
    at: usize,
    total: f64,
}

pub(super) fn dragged(
    view: &mut BrowserWindow,
    event: &DragMoveEvent<DividerDrag>,
    _: &mut Window,
    cx: &mut Context<BrowserWindow>,
) {
    let Some(origin) = view.divider_origin else {
        return;
    };
    let drag = event.drag(cx).clone();
    let moved = event.event.position - origin;
    let delta = f32::from(if drag.vertical { moved.x } else { moved.y });
    let sizes = resize(&drag.sizes, drag.at, f64::from(delta), drag.total);
    update_store(&view.shell, cx, |b| {
        set_divider(b, &drag.split_id, drag.kind, sizes);
    });
}

/// Sends the divider somewhere without the pointer, saved as a drag is. False when it's there already.
fn send(shell: &Entity<Shell>, drag: &DividerDrag, to: DividerMove, cx: &mut App) -> bool {
    let mut moved = false;
    update_store(shell, cx, |b| {
        moved = move_divider(b, &drag.split_id, drag.kind, to, drag.total);
    });
    moved
}

/// Where a key sends a divider: the arrows along the way it moves, Home and End.
fn sent_by(key: &str, vertical: bool, leap: bool) -> Option<DividerMove> {
    let step = if leap { DIVIDER_LEAP } else { DIVIDER_STEP };
    Some(match (key, vertical) {
        ("left", true) | ("up", false) => DividerMove::By(-step),
        ("right", true) | ("down", false) => DividerMove::By(step),
        ("home", _) => DividerMove::Smallest,
        ("end", _) => DividerMove::Largest,
        _ => return None,
    })
}

pub(super) fn render(
    view: &BrowserWindow,
    split: &SplitView,
    i: usize,
    d: Divider,
    card: &CardLayout,
    r: &Roles,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let (sizes, at) = divider_sizes(split, d.kind);
    // It moves along the card's width (a vertical one) or its height, a stacked pair's too.
    let total = f64::from(if d.vertical { card.width } else { card.height });
    let [value, least, most] = divider_share(&sizes, at, total).unwrap_or([50.; 3]);
    let drag = DividerDrag {
        split_id: split.id.clone(),
        kind: d.kind,
        vertical: d.vertical,
        sizes,
        at,
        total,
    };
    let shell = &view.shell;
    let step = |to: DividerMove| {
        let (shell, drag) = (shell.clone(), drag.clone());
        move |_: Option<&gpui::accesskit::ActionData>, _: &mut Window, cx: &mut App| {
            send(&shell, &drag, to, cx);
        }
    };
    let (more, less) = (
        step(DividerMove::By(DIVIDER_STEP)),
        step(DividerMove::By(-DIVIDER_STEP)),
    );
    let (keys, keys_drag) = (shell.clone(), drag.clone());
    let (even, even_drag) = (shell.clone(), drag.clone());
    let vertical = d.vertical;
    let group = SharedString::from(format!("divider-{i}"));
    let line = div()
        .id(("divider-line", i))
        .rounded(px(space::HAIR / 2.))
        .group_hover(group.clone(), |line| line.bg(ink(r.mark_edge)))
        .group_active(group.clone(), |line| line.bg(ink(r.mark_edge)));
    div()
        .id(("divider", i))
        .group(group)
        .absolute()
        // It overlaps the panes' pages, which mustn't take its press or show their cursor.
        .occlude()
        .left(px(d.rect.x as f32 - REACH))
        .top(px(d.rect.y as f32 - REACH))
        .w(px(d.rect.width as f32 + REACH * 2.))
        .h(px(d.rect.height as f32 + REACH * 2.))
        .flex()
        .items_center()
        .justify_center()
        .cursor(if vertical {
            CursorStyle::ResizeLeftRight
        } else {
            CursorStyle::ResizeUpDown
        })
        .role(Role::Splitter)
        .aria_label("Resize panes")
        .aria_value(format!("{value} percent"))
        .aria_numeric_value(value)
        .aria_min_numeric_value(least)
        .aria_max_numeric_value(most)
        .aria_orientation(if vertical {
            Orientation::Vertical
        } else {
            Orientation::Horizontal
        })
        .focusable()
        .tab_stop(true)
        .keyboard_click_on_key_down()
        // Inside the gap, so it covers neither page.
        .on_focus_visible_paint(focus_ring(Ring::Within(corner::SMALL), r))
        .on_a11y_action(AccessibleAction::Increment, more)
        .on_a11y_action(AccessibleAction::Decrement, less)
        .on_key_down(move |event, _, cx| {
            let modifiers = event.keystroke.modifiers;
            if modifiers.platform || modifiers.control || modifiers.alt {
                return;
            }
            let Some(to) = sent_by(&event.keystroke.key, vertical, modifiers.shift) else {
                return;
            };
            cx.stop_propagation();
            if send(&keys, &keys_drag, to, cx) && !event.is_held {
                hit("split_divider_keys");
            }
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, event: &gpui::MouseDownEvent, window, _| {
                this.divider_origin = Some(event.position);
                // The page keeps the keyboard.
                window.prevent_default();
            }),
        )
        .on_drag(drag, |_, _, _, cx| cx.new(|_| NoPreview))
        .on_click(move |event, _, cx| {
            if (event.is_keyboard() || event.click_count() == 2)
                && send(&even, &even_drag, DividerMove::Even, cx)
            {
                hit("split_divider_evened");
            }
        })
        .child(if vertical {
            line.w(px(space::HAIR)).h_full()
        } else {
            line.h(px(space::HAIR)).w_full()
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_keys_along_its_way_move_a_divider() {
        let by = |points| Some(DividerMove::By(points));
        assert_eq!(sent_by("left", true, false), by(-DIVIDER_STEP));
        assert_eq!(sent_by("right", true, true), by(DIVIDER_LEAP));
        assert_eq!(sent_by("left", false, false), None);
        assert_eq!(sent_by("down", false, false), by(DIVIDER_STEP));
        assert_eq!(sent_by("up", true, false), None);
        assert_eq!(sent_by("home", false, false), Some(DividerMove::Smallest));
        assert_eq!(sent_by("end", true, false), Some(DividerMove::Largest));
        assert_eq!(sent_by("enter", true, false), None);
    }
}
