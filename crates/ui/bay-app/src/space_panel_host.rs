//! Connect the space editor to the window that owns it.
use crate::{
    app::{Shell, SpaceEdit},
    host::ShellHost,
};
use bay_space_panel::{SpacePanel, SpacePanelHost};
use gpui::{App, AppContext, Entity};
#[cfg(feature = "harness")]
use serde_json::Value;

impl SpacePanelHost for ShellHost {
    fn close_panel(&self, w: &str, cx: &mut App) {
        self.0.update(cx, |shell, cx| {
            if shell
                .sheets
                .space
                .as_ref()
                .is_some_and(|edit| edit.window == w)
            {
                shell.sheets.space = None;
            }
            shell.changed(cx);
        });
    }
    fn set_appearance(&self, mode: &str) {
        crate::app::set_appearance(mode)
    }
    fn plugin_themes(&self) -> Vec<(String, Vec<String>)> {
        crate::plugins::active()
            .into_iter()
            .flat_map(|p| p.contributes.themes)
            .map(|t| (t.name, t.colors))
            .collect()
    }
}

/// Change Icon… opens the existing space editor with its icon chooser already showing.
pub fn open_icon(shell: &Entity<Shell>, window_id: &str, space_id: &str, cx: &mut App) {
    open_panel(shell, window_id, Some(space_id.to_owned()), None, cx);
}

pub fn open_for_tab(shell: &Entity<Shell>, window_id: &str, tab: String, cx: &mut App) {
    open_panel(shell, window_id, None, Some(tab), cx);
}

fn open_panel(
    shell: &Entity<Shell>,
    window_id: &str,
    space: Option<String>,
    tab: Option<String>,
    cx: &mut App,
) {
    let Some((handle, view)) = shell.read(cx).window_view(window_id, cx) else {
        return;
    };
    let window = window_id.to_owned();
    shell.update(cx, |s, cx| {
        s.sheets.space = Some(SpaceEdit {
            window: window.clone(),
            space: space.clone(),
            at_look: false,
        });
        s.changed(cx);
    });
    cx.defer(move |cx| {
        let _ = handle.update(cx, |_, native, cx| {
            let _ = view.update(cx, |view, cx| {
                let panel = cx
                    .new(|cx| SpacePanel::new(view.host.clone(), window, space, false, native, cx));
                if let Some(tab) = tab {
                    panel.update(cx, |panel, cx| panel.take_tab(tab, native, cx));
                } else {
                    panel.update(cx, SpacePanel::pick_icon);
                }
                view.space_panel = Some(panel);
                cx.notify();
            });
        });
    });
}

#[cfg(feature = "harness")]
pub fn describe(shell: &Shell, cx: &App) -> Value {
    let Some(window) = shell.store.resolve_window_id(None) else {
        return Value::Null;
    };
    let Some((_, view)) = shell.window_view(&window, cx) else {
        return Value::Null;
    };
    let Some(view) = view.upgrade() else {
        return Value::Null;
    };
    let Some(panel) = &view.read(cx).space_panel else {
        return Value::Null;
    };
    bay_space_panel::describe(panel, cx)
}

#[cfg(feature = "harness")]
pub fn dev(request: &Value, shell: &Entity<Shell>, cx: &mut App) {
    let Some(window) = shell
        .read(cx)
        .store
        .resolve_window_id(request["window"].as_str())
    else {
        return;
    };
    if let Some(kind) = request["open"].as_str() {
        shell.update(cx, |shell, cx| {
            let space = if kind == "look" {
                shell.store.windows.get(&window).map(|w| w.space_id.clone())
            } else {
                None
            };
            shell.sheets.space = Some(SpaceEdit {
                window: window.clone(),
                space,
                at_look: kind == "look",
            });
            shell.changed(cx);
        });
        return;
    }
    let Some((handle, view)) = shell.read(cx).window_view(&window, cx) else {
        return;
    };
    let Some(view) = view.upgrade() else {
        return;
    };
    let Some(panel) = view.read(cx).space_panel.clone() else {
        return;
    };
    let _ = handle.update(cx, |_, window, cx| {
        bay_space_panel::dev(request, &panel, window, cx);
    });
}
