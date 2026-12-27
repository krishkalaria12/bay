//! Plugins' toolbar buttons (components/plugins/PluginButtons.tsx), beside the extensions': a command to run or a
//! sidebar view to open, with the title and badge the plugin last set (bay.toolbar.set).

use bay_plugins::manifest::{ToolbarButton, ToolbarTarget};
use bay_theme::design::{Roles, TextRole, corner};
use bay_widgets::ui::{IconButton, ink, typed};
use gpui::{AnyElement, App, SharedString, div, prelude::*, px};
use serde_json::Value;

use super::panel;
use bay_runtime::plugin_host::key;

/// The buttons the active plugins add, each with its plugin (usePluginButtons).
fn buttons() -> Vec<(String, ToolbarButton)> {
    crate::active()
        .into_iter()
        .flat_map(|m| {
            let id = m.id;
            m.contributes
                .toolbar
                .into_iter()
                .map(move |b| (id.clone(), b))
        })
        .collect()
}

pub fn count() -> usize {
    buttons().len()
}

fn act(window_id: &str, plugin: &str, button: &ToolbarButton, cx: &mut App) {
    match &button.target {
        ToolbarTarget::View(view) => panel::toggle(window_id, plugin, view, cx),
        ToolbarTarget::Command(command) => {
            crate::run_command(window_id, plugin, command, crate::Source::Toolbar, None, cx)
        }
    }
}

/// Presses a button by its id (the dev harness's way in).
pub fn press(window_id: &str, plugin: &str, button: &str, cx: &mut App) {
    if let Some((id, b)) = buttons()
        .into_iter()
        .find(|(id, b)| id == plugin && b.id == button)
    {
        act(window_id, &id, &b, cx);
    }
}

pub(crate) fn title(button: &ToolbarButton, state: Option<&Value>) -> String {
    state
        .and_then(|s| s.get("title"))
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .unwrap_or(&button.title)
        .to_owned()
}

/// The buttons for the window's toolbar (PluginButton), on what `r` reads on.
pub fn render(window_id: &str, r: &Roles) -> Vec<AnyElement> {
    buttons()
        .into_iter()
        .map(|(plugin, button)| {
            let state = crate::toolbar_state(&key(&plugin, &button.id));
            let badge = state
                .as_ref()
                .and_then(|s| s.get("badge"))
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
                .map(str::to_owned);
            let title = title(&button, state.as_ref());
            let window = window_id.to_owned();
            let id = SharedString::from(format!("plugin:{plugin}/{}", button.id));
            let icon = button.icon.clone();
            let press = IconButton::new(id, icon, title, r).on_click(move |_, _, cx| {
                cx.stop_propagation();
                act(&window, &plugin, &button, cx);
            });
            div()
                .relative()
                .child(press)
                .children(badge.map(|badge| {
                    typed(div(), TextRole::Badge)
                        .absolute()
                        .right_0()
                        .bottom_0()
                        .min_w(px(TextRole::Badge.line()))
                        .h(px(TextRole::Badge.line()))
                        .px(px(3.))
                        .rounded(px(corner::MARK))
                        .bg(ink(r.action))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(ink(r.on_action))
                        .whitespace_nowrap()
                        .child(SharedString::from(badge))
                }))
                .into_any_element()
        })
        .collect()
}
