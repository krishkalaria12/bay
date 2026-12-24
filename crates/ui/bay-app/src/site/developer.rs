//! Developer Mode's address, inspector and local-server offer (components/developer).

use bay_runtime::site::developer::{self as model, Message, Run};
use bay_theme::Theme;
use bay_widgets::ui::{Question, SurfaceRole, icon_tile, solid_look};
use bay_widgets::{Icon, color};
use gpui::{AnyElement, App, Context, Entity, SharedString, div, prelude::*, px};
use serde_json::Value;

use super::{copy_text, state};
use crate::app::{Shell, update_store};
use crate::card::ToolbarGeometry;
use crate::prompts::view as prompt;
use crate::toast::{Toast, show};
use crate::window::BrowserWindow;

const INSPECTOR: &str = include_str!(concat!(env!("OUT_DIR"), "/inspector.js"));
const JSON_VIEWER: &str = include_str!(concat!(env!("OUT_DIR"), "/json_viewer.js"));
pub const HEIGHT: f32 = 38.;

pub fn label(url: String) -> impl IntoElement {
    super::fade_text(url)
}

pub fn enabled(shell: &Shell, tab: &str) -> bool {
    shell
        .store
        .tabs
        .get(tab)
        .is_some_and(|t| model::is_developer_url(&shell.store.settings, &t.url))
}

fn inspector(shell: &Shell, tab: &str, on: bool) {
    let mod_key = bay_widgets::tokens::hint("⌘", "Ctrl");
    let script = format!("const ON = {on}; const MOD_KEY_LABEL = '{mod_key}';\n{INSPECTOR}");
    shell.evaluate_in(tab, &script, |_| {});
}

pub fn follow(shell: &Entity<Shell>, cx: &mut App) {
    let runs = cx.update_default_global(|state: &mut super::SiteState, cx| {
        state.developer.follow(&shell.read(cx).store)
    });
    let shell = shell.read(cx);
    for run in runs {
        match run {
            Run::Inspector(tab, on) => inspector(shell, &tab, on),
            Run::JsonViewer(tab) => shell.evaluate_in(&tab, JSON_VIEWER, |_| {}),
        }
    }
}

pub fn toggle(shell: &Entity<Shell>, tab: &str, cx: &mut App) {
    let b = &shell.read(cx).store;
    let Some(t) = b.tabs.get(tab) else { return };
    let site = model::site_key(&t.url);
    if site.is_empty() {
        return;
    }
    let on = !model::is_developer_url(&b.settings, &t.url);
    let patch = model::sites_patch(&b.settings, &site, on);
    let window = t.window_id.clone();
    state(cx).developer.settle(&site);
    if !on {
        set_inspecting(shell, tab, false, cx);
    }
    update_store(shell, cx, |b| {
        if let Some(patch) = patch.as_object() {
            b.update_settings(patch.clone());
        }
    });
    show(
        cx,
        &window,
        Toast::new(
            "chevron.left.forwardslash.chevron.right",
            if on {
                "Developer Mode is on"
            } else {
                "Developer Mode is off"
            },
        )
        .message(site),
    );
}

pub fn set_inspecting(shell: &Entity<Shell>, tab: &str, on: bool, cx: &mut App) {
    if on && !enabled(shell.read(cx), tab) {
        return;
    }
    if state(cx).developer.set_inspecting(tab, on) {
        inspector(shell.read(cx), tab, on);
        if on {
            shell.read(cx).tab_command(tab, "focus");
        }
        cx.refresh_windows();
    }
}

pub fn message(shell: &Shell, tab: &str, data: &Value, cx: &mut App) {
    let on = enabled(shell, tab);
    let inspecting = state(cx).developer.inspecting(tab);
    let Some(message) = model::read_message(data, on, inspecting) else {
        return;
    };
    let window = shell.store.tabs.get(tab).map(|t| t.window_id.clone());
    match message {
        Message::CopyPath(text) | Message::CopyElement(text) => {
            let path = data.get("type").and_then(Value::as_str) == Some("copyJsonPath");
            copy_text(&text, cx);
            if let Some(window) = window {
                show(
                    cx,
                    &window,
                    Toast::new(
                        if path { "curlybraces" } else { "doc.on.doc" },
                        if path {
                            "Copied path"
                        } else {
                            "Copied for agent"
                        },
                    )
                    .message(if path {
                        text.chars().take(120).collect()
                    } else {
                        "The element, its styles and where it is.".to_owned()
                    }),
                );
            }
        }
        Message::Exit | Message::Elements => {
            state(cx).developer.set_inspecting(tab, false);
            inspector(shell, tab, false);
            if matches!(message, Message::Elements)
                && let Some(live) = shell.live(tab)
            {
                live.page().dev_tools(Some("inspect"));
            }
            cx.refresh_windows();
        }
    }
}

pub fn answer(shell: &Entity<Shell>, tab: &str, on: bool, cx: &mut App) {
    let Some(site) = state(cx).developer.offer(tab).map(str::to_owned) else {
        return;
    };
    state(cx).developer.settle(&site);
    if on
        && shell
            .read(cx)
            .store
            .tabs
            .get(tab)
            .is_some_and(|t| model::site_key(&t.url) == site)
    {
        toggle(shell, tab, cx);
    }
    shell.read(cx).tab_command(tab, "focus");
    cx.refresh_windows();
}

/// Inspector, DevTools and screenshot buttons beside a developer address.
pub fn buttons(
    view: &BrowserWindow,
    theme: &Theme,
    tab: &str,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let inspecting = state(cx).developer.inspecting(tab);
    let buttons = [
        (
            "inspect",
            "ruler",
            if inspecting {
                "Stop Inspecting (Esc)"
            } else {
                "Inspect Elements"
            },
        ),
        (
            "tools",
            "chevron.left.forwardslash.chevron.right",
            bay_widgets::tokens::hint("Developer Tools (⌥⌘I)", "Developer Tools (Ctrl+Shift+I)"),
        ),
        ("copy", "link", "Copy Link"),
        ("screenshot", "camera", "Copy Screenshot"),
    ]
    .into_iter()
    .map(|(action, icon, title)| {
        let (shell, tab) = (view.shell.clone(), tab.to_owned());
        div()
            .id(SharedString::from(format!("developer-{action}")))
            .size(px(26.))
            .flex_none()
            .rounded(px(7.))
            .flex()
            .items_center()
            .justify_center()
            .when(action == "inspect" && inspecting, |d| {
                d.bg(color(&theme.toolbar_pressed))
            })
            .hover(|d| d.bg(color(&theme.toolbar_hover)))
            .role(gpui::Role::Button)
            .aria_label(title)
            .tooltip(bay_widgets::tooltip(title))
            .child(Icon::new(icon).size(13.).color(color(&theme.icon)))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                match action {
                    "inspect" => {
                        let on = !state(cx).developer.inspecting(&tab);
                        set_inspecting(&shell, &tab, on, cx);
                    }
                    "tools" => {
                        if let Some(live) = shell.read(cx).live(&tab) {
                            live.page().dev_tools(None);
                        }
                    }
                    "copy" => super::address::copy_page_url(&shell, &tab, cx),
                    _ => shell.update(cx, |shell, cx| {
                        crate::capture::command(shell, "copyScreenshot", &tab, cx)
                    }),
                }
            })
    });
    div()
        .flex()
        .items_center()
        .gap(px(2.))
        .children(buttons)
        .into_any_element()
}

/// The full address above a page when its normal address lives in the sidebar.
pub fn bar(
    view: &BrowserWindow,
    theme: &Theme,
    tab: &str,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let url = view
        .shell
        .read(cx)
        .store
        .tabs
        .get(tab)
        .map(|t| t.url.clone())
        .unwrap_or_default();
    let (shell, window, address) = (view.shell.clone(), view.id.clone(), url.clone());
    let controls = (view.shell.clone(), tab.to_owned());
    div()
        .h(px(HEIGHT))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(2.))
        .px(px(6.))
        .bg(color(&theme.card))
        .child(
            div()
                .id("developer-address")
                .flex_1()
                .min_w_0()
                .h(px(28.))
                .px(px(8.))
                .rounded(px(7.))
                .text_size(px(12.))
                .font_family(bay_widgets::tokens::mono_font())
                .text_color(color(&theme.text_primary))
                .hover(|d| d.bg(color(&theme.toolbar_hover)))
                .child(super::fade_text(url))
                .on_click(move |_, _, cx| {
                    update_store(&shell, cx, |b| b.open_panel(&window, &address));
                }),
        )
        .child(buttons(view, theme, tab, cx))
        .child(
            div()
                .id("developer-controls")
                .size(px(26.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(7.))
                .hover(|d| d.bg(color(&theme.toolbar_hover)))
                .role(gpui::Role::Button)
                .aria_label("Site Controls")
                .child(
                    Icon::new("slider.horizontal.3")
                        .size(13.)
                        .color(color(&theme.icon)),
                )
                .on_click(move |_, _, cx| super::open_controls(&controls.0, &controls.1, cx)),
        )
        .into_any_element()
}

/// The offer to turn Developer Mode on for a page this computer serves.
pub fn offer(
    view: &BrowserWindow,
    theme: &Theme,
    tab: &str,
    geometry: &ToolbarGeometry,
    width: f32,
    cx: &mut Context<BrowserWindow>,
) -> Option<AnyElement> {
    let site = state(cx).developer.offer(tab)?.to_owned();
    let look = &solid_look(SurfaceRole::Popover, theme);
    let choose = |on: bool| {
        let (shell, tab) = (view.shell.clone(), tab.to_owned());
        move |cx: &mut App| answer(&shell, &tab, on, cx)
    };
    let body = Question::new(format!("Turn on Developer Mode for {site}?"), look)
        .icon(icon_tile(
            &look.roles,
            "chevron.left.forwardslash.chevron.right",
        ))
        .message("The full address, an element inspector and developer tools, right over the page.")
        .answer(prompt::answer(
            "developer-not-now",
            "Not Now",
            look,
            choose(false),
        ))
        .answer(prompt::main_answer(
            "developer-turn-on",
            "Turn On",
            look,
            choose(true),
        ))
        .on_close(prompt::clicked(choose(false)));
    Some(prompt::under_address(
        look,
        format!("developer-offer:{tab}"),
        geometry.url_left,
        width,
        choose(false),
        body,
    ))
}
