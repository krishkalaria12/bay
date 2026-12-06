//! Tab switcher's input capture and endings (ShellModule setSwitcherCapture, sidebarEffects.ts).

use gpui::{App, AppContext, Context, Entity, KeyDownEvent, ModifiersChangedEvent, Window};

use super::BrowserWindow;
use crate::app::{Inbound, Shell};

pub(crate) fn start_switcher_capture(shell: &Entity<Shell>, cx: &App) {
    let queue = shell.read(cx).queue();
    crate::platform::services::subscribe("switcher", move |_, value| {
        if let Some(input) = value.as_str() {
            let _ = queue.unbounded_send(Inbound::Switcher(input.to_owned()));
        }
    });
}

pub(super) fn capture(enabled: bool) {
    crate::platform::services::call(
        "switcher.capture",
        &serde_json::json!({"enabled": enabled}),
        |_| {},
    );
}

pub(crate) fn switcher_input(shell: &Entity<Shell>, input: &str, cx: &mut App) {
    let windows: Vec<_> = shell
        .read(cx)
        .store
        .windows
        .keys()
        .filter_map(|id| shell.read(cx).window_view(id, cx))
        .collect();
    for (handle, view) in windows {
        let _ = cx.update_window(handle, |_, window, cx| {
            if let Some(view) = view.upgrade() {
                view.update(cx, |view, cx| match input {
                    "commit" => view.commit_switcher(window, cx),
                    "cancel" => view.cancel_switcher(window, cx),
                    "next" if view.switcher.is_some() => view.step_switcher(false, cx),
                    "previous" if view.switcher.is_some() => view.step_switcher(true, cx),
                    _ => {}
                });
            }
        });
    }
}

/// Leaving the app commits the tab already chosen, as releasing Control does.
pub(crate) fn app_resigned(shell: &Entity<Shell>, cx: &mut App) {
    end_switchers(shell, true, cx);
}

fn end_switchers(shell: &Entity<Shell>, commit: bool, cx: &mut App) {
    let windows: Vec<_> = {
        let shell = shell.read(cx);
        shell
            .store
            .windows
            .keys()
            .filter_map(|id| shell.window_view(id, cx))
            .collect()
    };
    for (handle, view) in windows {
        let _ = cx.update_window(handle, |_, window, cx| {
            if let Some(view) = view.upgrade() {
                view.update(cx, |view, cx| {
                    if commit {
                        view.commit_switcher(window, cx);
                    } else {
                        view.cancel_switcher(window, cx);
                    }
                });
            }
        });
    }
}

impl BrowserWindow {
    pub(super) fn cancel_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.switcher.take().is_none() {
            return;
        }
        capture(false);
        self.switcher_generation += 1;
        let focus = self
            .switcher_focus
            .take()
            .unwrap_or_else(|| self.focus_handle_for_page(cx));
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(super) fn commit_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((ids, index, _)) = self.switcher.as_ref() else {
            return;
        };
        let unchanged = ids.get(*index)
            == self
                .shell
                .read(cx)
                .store
                .active_tab_id(&self.id, None)
                .as_ref();
        let previous = self.switcher_focus.take();
        self.finish_switcher(cx);
        let focus = previous
            .filter(|_| unchanged)
            .unwrap_or_else(|| self.focus_handle_for_page(cx));
        window.focus(&focus, cx);
    }

    pub(super) fn switcher_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.switcher.is_none() {
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" => self.cancel_switcher(window, cx),
            "left" => self.step_switcher(true, cx),
            "right" => self.step_switcher(false, cx),
            "tab" if event.keystroke.modifiers.control => {
                self.step_switcher(event.keystroke.modifiers.shift, cx)
            }
            _ => {}
        }
        cx.stop_propagation();
    }

    pub(super) fn switcher_modifiers(
        &mut self,
        event: &ModifiersChangedEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.switcher.is_some() && !event.modifiers.control {
            self.commit_switcher(window, cx);
        }
    }

    pub(super) fn switcher_mouse_up(&mut self, cx: &mut Context<Self>) {
        // ShellModule's capture applies to mouse-up in any of the app's windows.
        let shell = self.shell.clone();
        cx.defer(move |cx| end_switchers(&shell, false, cx));
    }
}
