//! Plugins' toolbar buttons (components/plugins/PluginButtons.tsx), beside the extensions': a command to run or a
//! sidebar view to open, with the title and badge the plugin last set (bay.toolbar.set).

use bay_plugins::manifest::ToolbarButton;
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{AnyElement, App, SharedString, div, prelude::*, px, rgb};
use serde_json::Value;

use super::{PluginViews, panel};
use bay_runtime::plugin_host::key;

/// The buttons the active plugins add, each with its plugin (usePluginButtons).
fn buttons(host: &dyn PluginViews) -> Vec<(String, ToolbarButton)> {
    host.active()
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

pub fn count(host: &dyn PluginViews) -> usize {
    buttons(host).len()
}

fn act(
    host: &dyn PluginViews,
    window_id: &str,
    plugin: &str,
    button: &ToolbarButton,
    cx: &mut App,
) {
    if let Some(view) = &button.view {
        panel::toggle(window_id, plugin, view, cx);
    } else if let Some(command) = &button.command {
        host.run_toolbar_command(window_id, plugin, command, cx);
    }
}

/// Presses a button by its id (the dev harness's way in).
pub fn press(host: &dyn PluginViews, window_id: &str, plugin: &str, button: &str, cx: &mut App) {
    if let Some((id, b)) = buttons(host)
        .into_iter()
        .find(|(id, b)| id == plugin && b.id == button)
    {
        act(host, window_id, &id, &b, cx);
    }
}

/// The buttons for the window's toolbar (PluginButton).
pub fn render(host: &'static dyn PluginViews, window_id: &str, theme: &Theme) -> Vec<AnyElement> {
    buttons(host)
        .into_iter()
        .map(|(plugin, button)| {
            let state = host.toolbar_state(&key(&plugin, &button.id));
            let text = |name: &str| {
                state
                    .as_ref()
                    .and_then(|s| s.get(name))
                    .and_then(Value::as_str)
                    .filter(|t| !t.is_empty())
                    .map(str::to_owned)
            };
            let title = text("title").unwrap_or_else(|| button.title.clone());
            let window = window_id.to_owned();
            bay_widgets::controls::toolbar_button(
                SharedString::from(format!("plugin:{plugin}/{}", button.id)),
                theme,
                false,
            )
            .aria_label(SharedString::from(title.clone()))
            .tooltip(bay_widgets::tooltip(title))
            .child(Icon::new(&button.icon).size(14.).color(color(&theme.icon)))
            .when_some(text("badge"), |b, badge| {
                b.child(
                    div()
                        .absolute()
                        .right(px(1.))
                        .bottom(px(3.))
                        .min_w(px(13.))
                        .h(px(11.))
                        .px(px(2.5))
                        .rounded(px(3.))
                        .bg(rgb(0x5f6368))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(8.5))
                        .line_height(px(11.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(gpui::white())
                        .whitespace_nowrap()
                        .child(SharedString::from(badge)),
                )
            })
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                act(host, &window, &plugin, &button, cx);
            })
            .into_any_element()
        })
        .collect()
}
