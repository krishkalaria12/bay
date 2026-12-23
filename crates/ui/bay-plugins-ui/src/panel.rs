//! A plugin's sidebar view (components/plugins/PluginPanel.tsx): a list the plugin fills (bay.views.set), beside the
//! page as an extension's side panel is. Its rows open their address in a new tab, or tell the plugin they were chosen.

use std::cell::RefCell;
use std::collections::BTreeMap;

use bay_state::store::NewTab;
use bay_theme::Theme;
use bay_theme::design::{Ground, Roles, TextRole, corner, space};
use bay_widgets::ui::{IconButton, ink, picture_button, text};
use bay_widgets::{Icon, color};
use gpui::{AnyElement, App, Role, SharedString, div, prelude::*, px};
use serde_json::{Value, json};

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

fn row(window_id: &str, plugin: &str, view_id: &str, item: &Value, r: &Roles) -> AnyElement {
    let part = |name: &str| {
        item.get(name)
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
    };
    let (id, url) = (part("id").unwrap_or_default(), part("url"));
    let symbol =
        part("icon").unwrap_or_else(|| if url.is_some() { "link" } else { "circle" }.into());
    let title = part("title").unwrap_or_default();
    let (hover, pressed) = (ink(r.hovered), ink(r.selected));
    let window = window_id.to_owned();
    let (plugin, view_id) = (plugin.to_owned(), view_id.to_owned());
    let row = div()
        .id(SharedString::from(format!("plugin-item:{id}")))
        .flex()
        .items_center()
        .gap(px(space::SMALL))
        .px(px(space::SMALL))
        .py(px(space::LABEL))
        .rounded(px(corner::CONTROL))
        .hover(move |d| d.bg(hover))
        .active(move |d| d.bg(pressed))
        .when_some(url.clone(), |d, url| d.tooltip(bay_widgets::tooltip(url)))
        .child(
            div()
                .flex_none()
                .size(px(space::BLOCK))
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(&symbol).size(12.).color(ink(r.icon))),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(text(TextRole::Body, r.text, title.clone()).truncate())
                .children(part("subtitle").map(|subtitle| {
                    text(TextRole::Support, r.text_second, subtitle).line_clamp(2)
                })),
        );
    picture_button(row, title, corner::CONTROL, r, move |_, _, cx| match &url {
        Some(url) => bay_host::host(cx).edit(cx, |b| {
            b.new_tab(
                &window,
                NewTab {
                    url: Some(url.clone()),
                    ..Default::default()
                },
            );
        }),
        None => crate::select_item(&plugin, &view_id, &id, cx),
    })
    .into_any_element()
}

/// The panel and the room it takes beside the page (PluginSidePanel); a plugin turned off takes its view with it.
pub fn render(window_id: &str, theme: &Theme, cx: &App) -> Option<(f32, AnyElement)> {
    let window = bay_host::host(cx).store(cx).windows.get(window_id)?;
    if window.is_small() {
        return None;
    }
    let (plugin, view_id) = SHOWN.with_borrow(|s| s.get(window_id).cloned())?;
    let spec = crate::active()
        .into_iter()
        .find(|m| m.id == plugin)?
        .contributes
        .sidebar_views
        .into_iter()
        .find(|v| v.id == view_id)?;
    let items = crate::view_items(&key(&plugin, &view_id));
    let r = &theme.roles(Ground::Color(&theme.card));
    let gap = layout::CARD_INSET - 1.;
    let window = window_id.to_owned();
    let mut list = div()
        .id("plugin-panel-items")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p(px(space::LABEL));
    match items.as_deref() {
        Some(items) if !items.is_empty() => {
            list = list.children(
                items
                    .iter()
                    .map(|i| row(window_id, &plugin, &view_id, i, r)),
            );
        }
        other => {
            list = list.child(
                text(
                    TextRole::Support,
                    r.text_second,
                    if other.is_some() {
                        "Nothing here right now."
                    } else {
                        "Loading…"
                    },
                )
                .m(px(space::ITEM)),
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
                        .items_center()
                        .pl(px(space::ROW))
                        .pr(px(space::TIGHT))
                        .gap(px(space::SMALL))
                        .child(Icon::new(&spec.icon).size(13.).color(ink(r.icon)))
                        .child(
                            text(TextRole::Label, r.text, spec.title)
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        )
                        .child(
                            IconButton::new("plugin-panel-close", "xmark", "Close", r)
                                .on_click(move |_, _, cx| close(&window, cx)),
                        ),
                )
                .child(div().flex_none().h(px(1.)).bg(ink(r.separator)))
                .child(list),
        )
        .into_any_element();
    Some((PLUGIN_PANEL_WIDTH + gap, panel))
}
