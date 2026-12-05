//! New Tab's default-browser trial check-in, diagnostics consent and release-notes postcard.

use bay_engine::macos::shell;
use bay_runtime::new_tab_cards as model;
use bay_state::DataDir;
use bay_theme::Theme;

use gpui::{AnyElement, App, Global};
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

pub(super) fn retire(cx: &mut App) {
    let state = cx.default_global::<Cards>();
    state.release["pending"] = Value::Null;
    write(model::RELEASE_NOTES, &state.release);
    cx.refresh_windows();
}

pub(super) fn queue(cx: &mut App) {
    let state = cx.default_global::<Cards>();
    state.release["pending"] = json!({"version":"1.0","since":now()});
    write(model::RELEASE_NOTES, &state.release);
    cx.refresh_windows();
}

pub(super) fn dismiss_check_in(cx: &mut App) {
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

pub fn render(
    view: &BrowserWindow,
    theme: &Theme,
    size: (f32, f32),
    cx: &mut App,
) -> Vec<AnyElement> {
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
        return vec![super::postcard::page(view, theme, size, cx)];
    }
    let mut out = Vec::new();
    if notes {
        out.extend(super::postcard::card(view, theme, size, cx));
    }
    let check_in = model::check_in_due(&onboarding, now());
    if check_in || !notes && !crate::telemetry::ask_done() {
        out.push(super::banners::render(view, theme, check_in, cx));
    }
    out
}

pub(super) fn open_page(window: &str, cx: &mut App) {
    super::postcard::reset(window, cx);
    cx.default_global::<Cards>().page = Some(window.to_owned());
    retire(cx);
}

pub(super) fn close_page(window: &str, cx: &mut App) {
    if cx.default_global::<Cards>().page.as_deref() == Some(window) {
        cx.default_global::<Cards>().page = None;
        cx.refresh_windows();
    }
}
