//! New Tab's default-browser trial check-in, diagnostics consent and release-notes postcard.

use bay_engine::macos::shell;
use bay_runtime::new_tab_cards as model;
use bay_state::DataDir;
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{AnyElement, App, Global, MouseButton, SharedString, div, prelude::*, px};
use serde_json::{Value, json};

use crate::window::BrowserWindow;

#[derive(Default)]
struct Cards {
    loaded: bool,
    release: Value,
    page: Option<String>,
}
impl Global for Cards {}

fn data() -> Option<DataDir> {
    std::env::var_os("BAY_DATA_DIR").map(DataDir::new)
}
fn read(name: &str) -> Option<Value> {
    serde_json::from_str(&data()?.read(name).ok()??).ok()
}
fn write(name: &str, value: &Value) {
    if let Some(data) = data()
        && let Err(e) = data.write(name, &value.to_string())
    {
        eprintln!("bay: {name} couldn't be saved: {e}");
    }
}
fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0., |d| d.as_secs_f64() * 1000.)
}

pub fn start(cx: &mut App) {
    if cx.default_global::<Cards>().loaded {
        return;
    }
    let version = shell::info_string("CFBundleShortVersionString").unwrap_or_default();
    let release = model::track_version(
        read(model::RELEASE_NOTES).as_ref(),
        &version,
        read("session.json").is_some(),
        now(),
        std::env::var("BAY_WHATS_NEW").as_deref() == Ok("1"),
    );
    write(model::RELEASE_NOTES, &release);
    let state = cx.default_global::<Cards>();
    state.loaded = true;
    state.release = release;
}

fn retire(cx: &mut App) {
    let state = cx.default_global::<Cards>();
    state.release["pending"] = Value::Null;
    write(model::RELEASE_NOTES, &state.release);
    cx.refresh_windows();
}

fn dismiss_check_in(cx: &mut App) {
    let saved = data().and_then(|d| d.read("onboarding.json").ok().flatten());
    let next = bay_runtime::onboarding::patched(
        saved.as_deref(),
        &json!({"defaultBrowserCheckInDoneAt":now()}),
    );
    if let Ok(next) = serde_json::from_str(&next) {
        write("onboarding.json", &next);
    }
    cx.refresh_windows();
}

fn action(id: &str, title: &str, theme: &Theme) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(id.to_owned()))
        .rounded(px(7.))
        .px(px(9.))
        .py(px(5.))
        .bg(color(&theme.toolbar_hover))
        .hover(|d| d.opacity(0.8))
        .text_size(px(12.))
        .role(gpui::Role::Button)
        .aria_label(SharedString::from(title.to_owned()))
        .child(SharedString::from(title.to_owned()))
}

fn card(id: &str, theme: &Theme) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(id.to_owned()))
        .w(px(282.))
        .p(px(12.))
        .rounded(px(10.))
        .border(px(0.5))
        .border_color(color(&theme.panel_border))
        .bg(color(&theme.panel))
        .text_color(color(&theme.text_primary))
        .text_size(px(12.))
        .flex()
        .flex_col()
        .gap(px(9.))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

fn title(text: &str) -> gpui::Div {
    div()
        .text_size(px(13.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(SharedString::from(text.to_owned()))
}

pub fn render(view: &BrowserWindow, theme: &Theme, cx: &mut App) -> Vec<AnyElement> {
    start(cx);
    let onboarding = read("onboarding.json").unwrap_or_default();
    if onboarding["completedAt"].is_null() {
        return Vec::new();
    }
    let state = cx.global::<Cards>();
    let notes = state.release["pending"]["version"]
        .as_str()
        .is_some_and(model::has_notes);
    let page = state.page.as_deref() == Some(view.id.as_str());
    if page {
        return vec![notes_page(&view.id, theme).into_any_element()];
    }
    let mut out = Vec::new();
    if notes {
        let w = view.id.clone();
        out.push(
            card("new-tab-release", theme)
                .absolute()
                .right(px(16.))
                .top(px(16.))
                .child(
                    Icon::new("envelope.open")
                        .size(26.)
                        .color(color(&theme.accent)),
                )
                .child(title("Hello, Bay"))
                .child("What's new in Bay 1.0")
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(action("release-read", "Read what's new", theme).on_click(
                            move |_, _, cx| {
                                cx.default_global::<Cards>().page = Some(w.clone());
                                retire(cx);
                            },
                        ))
                        .child(
                            action("release-dismiss", "Dismiss", theme)
                                .on_click(|_, _, cx| retire(cx)),
                        ),
                )
                .into_any_element(),
        );
        return out;
    }
    if model::check_in_due(&onboarding, now()) {
        let (shell, w) = (view.shell.clone(), view.id.clone());
        out.push(
            card("new-tab-check-in", theme)
                .absolute()
                .left(px(8.))
                .top(px(8.))
                .child(title("How are you liking Bay?"))
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            action("check-in-feedback", "Leave us feedback ↗", theme).on_click(
                                move |_, _, cx| {
                                    dismiss_check_in(cx);
                                    shell.update(cx, |s, cx| {
                                        s.store.ui.focused_window_id = Some(w.clone());
                                        crate::commands::run(s, "sendFeedback", cx);
                                    });
                                },
                            ),
                        )
                        .child(
                            action("check-in-dismiss", "Dismiss", theme)
                                .on_click(|_, _, cx| dismiss_check_in(cx)),
                        ),
                )
                .into_any_element(),
        );
    } else if !crate::telemetry::ask_done() {
        let shell = view.shell.clone();
        let space = shell
            .read(cx)
            .store
            .windows
            .get(&view.id)
            .map(|w| w.space_id.clone());
        out.push(
            card("new-tab-telemetry", theme)
                .absolute()
                .left(px(8.))
                .top(px(8.))
                .w(px(300.))
                .child(title("Help fix Bay?"))
                .child(
                    div()
                        .text_color(color(&theme.text_secondary))
                        .child(crate::telemetry::SHARING_SUMMARY),
                )
                .child(action("telemetry-details", "What's Sent", theme).on_click(
                    move |_, _, cx| {
                        crate::settings::open(&shell, Some("privacy"), space.as_deref(), cx)
                    },
                ))
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            action("telemetry-not-now", "Not now", theme)
                                .on_click(|_, _, cx| crate::telemetry::set_sharing(false, cx)),
                        )
                        .child(
                            action("telemetry-share", "Share", theme)
                                .on_click(|_, _, cx| crate::telemetry::set_sharing(true, cx)),
                        )
                        .child(
                            action("telemetry-dismiss", "Dismiss", theme)
                                .on_click(|_, _, cx| crate::telemetry::dismiss_ask(cx)),
                        ),
                )
                .into_any_element(),
        );
    }
    out
}

fn notes_page(window: &str, theme: &Theme) -> gpui::Stateful<gpui::Div> {
    let window = window.to_owned();
    div().id("release-notes-page").absolute().inset_0().bg(color(&theme.panel)).p(px(32.)).text_color(color(&theme.text_primary)).flex().flex_col().gap(px(16.)).occlude()
        .child(div().text_size(px(28.)).font_weight(gpui::FontWeight::BOLD).child("Hello, Bay"))
        .child("Bay 1.0 · September 2026")
        .child("The first release: a calm, fast browser that keeps your tabs, your pages and your focus in one place.")
        .children([
            ("A command bar for everything", "Search, type an address or jump to an open tab from New Tab, or use ⌘L from any page."),
            ("Split view", "Drag a tab onto the page to see two or three side by side, stacked or in columns."),
            ("Tab groups and pinned tabs", "Group related tabs, pin the ones you live in, and let Clean Up Tabs tidy the rest."),
            ("Picture in Picture that stays out of the way", "Stash a video at the edge of the screen; click its site name to jump back to the tab."),
            ("Bring everything with you", "Import bookmarks, history, passwords and open tabs from Chrome, Safari, Arc and more."),
            ("Spaces with their own colour", "Keep work and personal apart, each with its own theme on New Tab."),
        ].iter().map(|(heading, body)| div().flex().flex_col().gap(px(4.)).child(title(heading)).child(*body)))
        .child(action("release-close", "Close release notes", theme).on_click(move |_, _, cx| { if cx.default_global::<Cards>().page.as_deref() == Some(window.as_str()) { cx.default_global::<Cards>().page = None; cx.refresh_windows(); } }))
}
