//! Window-wide tracking for a pointer gesture owned by the strip or sidebar.

use super::*;
use gpui::{AnyElement, DispatchPhase, MouseMoveEvent, MouseUpEvent};

impl BrowserWindow {
    pub(super) fn drag_events(&self, cx: &mut Context<Self>) -> AnyElement {
        let moving = cx.entity().downgrade();
        let released = moving.clone();
        let scrolling = moving.clone();
        gpui::canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let scrolling = scrolling.clone();
                window.on_mouse_event(move |event: &gpui::ScrollEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = scrolling.update(cx, |view, cx| view.continue_swipe(event, cx));
                    }
                });
                let moving = moving.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble {
                        return;
                    }
                    let _ = moving.update(cx, |view, cx| {
                        sidebar::space_switcher::pointer_move(view, event, cx);
                        // Active drags already use the strip's capture-phase DragMove handler.
                        if event.pressed_button == Some(MouseButton::Left) && !cx.has_active_drag()
                        {
                            crate::tab_strip::drag::pointer_move(view, event, window, cx);
                            if let Some(drag) = crate::tab_strip::drag::native_payload(&view.id) {
                                view.drag_out =
                                    Some(drag.source.tab_ids(&view.shell.read(cx).store));
                                crate::tab_strip::drag::incoming::external(
                                    view, &drag, event, window, cx,
                                );
                            }
                        }
                    });
                });
                let released = released.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        let _ =
                            released.update(cx, |view, cx| view.release_drag(event, window, cx));
                    }
                });
            },
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }

    fn release_drag(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        crate::toolbar_actions::release_holds(&self.id, cx);
        let inserted = crate::tab_strip::drag::incoming::release_external(self, window, cx)
            || crate::tab_strip::drag::incoming::release(self, event, window, cx);
        if inserted {
            self.drag_out = None;
        } else {
            sidebar::drag_motion::end(self, event.position, true, cx);
        }
        crate::tab_strip::drag::release(self, event, cx);
        sidebar::space_switcher::release(self, true, cx);
        self.sidebar.pressed_tile = None;
        let size = window.viewport_size();
        let (x, y) = (
            f64::from(f32::from(event.position.x)),
            f64::from(f32::from(event.position.y)),
        );
        let outside = x < 0.
            || y < 0.
            || x > f64::from(f32::from(size.width))
            || y > f64::from(f32::from(size.height));
        if !outside {
            self.drag_out = None;
        } else if event.button == MouseButton::Left
            && let Some(ids) = self.drag_out.take()
        {
            let source = self.id.clone();
            let mut opened = None;
            update_store(&self.shell, cx, |b| {
                let before = b.windows.len();
                let to = crate::platform::drop_tabs_outside(b, &ids, &source, x, y);
                let frame = b.windows.get(&source).and_then(|w| w.frame);
                opened = to
                    .filter(|_| b.windows.len() > before)
                    .zip(frame.map(|[fx, fy, _, fh]| (fx.0 + x, fy.0 + fh.0 - y)));
            });
            if let Some((id, point)) = opened {
                self.shell
                    .update(cx, |shell, _| shell.grow_from.insert(id, point));
            }
        }
        sidebar::finish_resize(self, cx);
        crate::motion::end_drag(cx);
    }
}
