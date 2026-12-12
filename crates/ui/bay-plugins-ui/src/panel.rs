//! A plugin's sidebar view (components/plugins/PluginPanel.tsx): a list the plugin fills (bay.views.set), beside the
//! page as an extension's side panel is. Its rows open their address in a new tab, or tell the plugin they were chosen.

use std::cell::RefCell;
use std::collections::BTreeMap;

use bay_state::store::NewTab;
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{AnyElement, App, Role, SharedString, div, prelude::*, px, rgba};
use serde_json::{Value, json};

use crate::PluginViews;
use bay_host::HostExt;
use bay_runtime::plugin_host::key;
use bay_widgets::layout;

const PLUGIN_PANEL_WIDTH: f32 = 320.;
const HEADER: f32 = 40.;

thread_local! {
    /// The view each window shows: its plugin and the view.
    static SHOWN: RefCell<BTreeMap<String, (String, String)>> = RefCell::default();
}

/// Opens a plugin's view in a window, or closes it when it's the one open there (togglePluginPanel).
pub fn toggle(window_id: &str, plugin: &str, view: &str, cx: &mut App) {
    SHOWN.with_borrow_mut(|s| {
        let next = (plugin.to_owned(), view.to_owned());
        if s.get(window_id) == Some(&next) {
            s.remove(window_id);
        } else {
            s.insert(window_id.to_owned(), next);
        }
    });
    cx.refresh_windows();
}

pub fn close(window_id: &str, cx: &mut App) {
    SHOWN.with_borrow_mut(|s| s.remove(window_id));
    cx.refresh_windows();
}

/// A later generation must not reopen panels left by a stopped plugin.
pub fn stop(plugin: &str) {
    SHOWN.with_borrow_mut(|shown| shown.retain(|_, (owner, _)| owner != plugin));
}

pub fn describe() -> Value {
    SHOWN.with_borrow(|s| json!(s))
}

fn row(
    host: &'static dyn PluginViews,
    window_id: &str,
    plugin: &str,
    view_id: &str,
    item: &Value,
    theme: &Theme,
) -> AnyElement {
    let text = |name: &str| {
        item.get(name)
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
    };
    let (id, url) = (text("id").unwrap_or_default(), text("url"));
    let symbol =
        text("icon").unwrap_or_else(|| if url.is_some() { "link" } else { "circle" }.into());
    let title = text("title").unwrap_or_default();
    let hover = if theme.dark {
        rgba(0xffffff12)
    } else {
        rgba(0x0000000d)
    };
    let window = window_id.to_owned();
    let (plugin, view_id) = (plugin.to_owned(), view_id.to_owned());
    div()
        .id(SharedString::from(format!("plugin-item:{id}")))
        .role(Role::Button)
        .aria_label(SharedString::from(title.clone()))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(9.))
        .px(px(8.))
        .py(px(6.))
        .rounded(px(7.))
        .hover(|d| d.bg(hover))
        .when_some(url.clone(), |d, url| d.tooltip(bay_widgets::tooltip(url)))
        .child(
            div()
                .flex_none()
                .size(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new(&symbol)
                        .size(12.)
                        .color(color(&theme.text_secondary)),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .text_size(px(13.))
                        .text_color(color(&theme.text_primary))
                        .child(SharedString::from(title)),
                )
                .when_some(text("subtitle"), |d, subtitle| {
                    d.child(
                        div()
                            .mt(px(1.))
                            .line_clamp(2)
                            .text_size(px(11.5))
                            .text_color(color(&theme.text_secondary))
                            .child(SharedString::from(subtitle)),
                    )
                }),
        )
        .on_click(move |_, _, cx| match &url {
            Some(url) => bay_host::host(cx).edit(cx, |b| {
                b.new_tab(
                    &window,
                    NewTab {
                        url: Some(url.clone()),
                        ..Default::default()
                    },
                );
            }),
            None => host.select_item(&plugin, &view_id, &id, cx),
        })
        .into_any_element()
}

/// The panel and the room it takes beside the page (PluginSidePanel); a plugin turned off takes its view with it.
pub fn render(
    host: &'static dyn PluginViews,
    window_id: &str,
    theme: &Theme,
    cx: &App,
) -> Option<(f32, AnyElement)> {
    let window = bay_host::host(cx).store(cx).windows.get(window_id)?;
    if window.is_small() {
        return None;
    }
    let (plugin, view_id) = SHOWN.with_borrow(|s| s.get(window_id).cloned())?;
    let spec = host
        .active()
        .into_iter()
        .find(|m| m.id == plugin)?
        .contributes
        .sidebar_views
        .into_iter()
        .find(|v| v.id == view_id)?;
    let items = host.view_items(&key(&plugin, &view_id));
    let gap = layout::CARD_INSET - 1.;
    let window = window_id.to_owned();
    let mut list = div()
        .id("plugin-panel-items")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p(px(6.));
    match items.as_deref() {
        Some(items) if !items.is_empty() => {
            list = list.children(
                items
                    .iter()
                    .map(|i| row(host, window_id, &plugin, &view_id, i, theme)),
            );
        }
        other => {
            list = list.child(
                div()
                    .m(px(10.))
                    .text_size(px(12.))
                    .text_color(color(&theme.text_secondary))
                    .child(if other.is_some() {
                        "Nothing here right now."
                    } else {
                        "Loading…"
                    }),
            );
        }
    }
    let panel = div()
        .flex_none()
        .h_full()
        .w(px(PLUGIN_PANEL_WIDTH + gap))
        .pl(px(gap))
        .child(
            div()
                .id("plugin-panel")
                .role(Role::Group)
                .aria_label(SharedString::from(spec.title.clone()))
                .size_full()
                .flex()
                .flex_col()
                .rounded(px(layout::CARD_RADIUS))
                .overflow_hidden()
                .bg(color(&theme.card))
                .child(
                    div()
                        .flex_none()
                        .h(px(HEADER))
                        .flex()
                        .flex_row()
                        .items_center()
                        .pl(px(12.))
                        .pr(px(5.))
                        .gap(px(8.))
                        .child(
                            Icon::new(&spec.icon)
                                .size(13.)
                                .color(color(&theme.text_secondary)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(color(&theme.text_primary))
                                .child(SharedString::from(spec.title)),
                        )
                        .child(
                            bay_widgets::controls::panel_header_button(
                                "plugin-panel-close",
                                "xmark",
                                12.,
                                500,
                                theme,
                            )
                            .aria_label("Close")
                            .tooltip(bay_widgets::tooltip("Close"))
                            .on_click(move |_, _, cx| close(&window, cx)),
                        ),
                )
                .child(div().flex_none().h(px(0.5)).bg(if theme.dark {
                    rgba(0xffffff1a)
                } else {
                    rgba(0x00000014)
                }))
                .child(list),
        )
        .into_any_element();
    Some((PLUGIN_PANEL_WIDTH + gap, panel))
}
