//! New Tab's default-browser trial check-in, diagnostics consent and release-notes postcard.

use bay_platform::about;
use bay_runtime::new_tab_cards as model;
use bay_state::DataDir;
use bay_theme::Theme;

use std::cell::RefCell;
use std::time::SystemTime;

use gpui::{AnyElement, App, Global};
use serde_json::{Value, json};

use crate::NewTab;

#[derive(Default)]
struct Cards {
    loaded: bool,
    release: Value,
    page: Option<String>,
}
impl Global for Cards {}

fn data() -> Option<DataDir> {
    bay_platform::data_dir()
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
thread_local! {
    /// onboarding.json as last read, by its modification time and length.
    static ONBOARDING: RefCell<Option<((SystemTime, u64), Value)>> = const { RefCell::new(None) };
}

/// onboarding.json, read again only when the file changed (New Tab draws from it every frame).
fn onboarding() -> Value {
    let key = data()
        .and_then(|d| d.path("onboarding.json").ok())
        .and_then(|path| std::fs::metadata(path).ok())
        .and_then(|meta| Some((meta.modified().ok()?, meta.len())));
    let Some(key) = key else {
        return read("onboarding.json").unwrap_or_default();
    };
    ONBOARDING.with_borrow_mut(|cached| {
        if cached.as_ref().is_none_or(|(at, _)| *at != key) {
            *cached = Some((key, read("onboarding.json").unwrap_or_default()));
        }
        cached
            .as_ref()
            .map(|(_, doc)| doc.clone())
            .unwrap_or_default()
    })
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
    let version = about::version().unwrap_or_default();
    let saved = read(model::RELEASE_NOTES);
    // Whether a session was saved before only matters without a record of the last version.
    let existing = saved.is_none() && read("session.json").is_some();
    let release = model::track_version(
        saved.as_ref(),
        &version,
        existing,
        now(),
        std::env::var("BAY_WHATS_NEW").as_deref() == Ok("1"),
    );
    if saved.as_ref() != Some(&release) {
        write(model::RELEASE_NOTES, &release);
    }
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

/// The page's cards. A banner gives its place to Personalize while that's open.
pub fn render(
    view: &NewTab,
    theme: &Theme,
    size: (f32, f32),
    personalizing: bool,
    cx: &mut App,
) -> Vec<AnyElement> {
    start(cx);
    let onboarding = onboarding();
    if onboarding["completedAt"].is_null() {
        return Vec::new();
    }
    let state = cx.global::<Cards>();
    let notes = state.release["pending"]["version"]
        .as_str()
        .is_some_and(model::has_notes);
    let page = state.page.as_deref() == Some(view.id);
    if page {
        return vec![super::postcard::page(view, theme, size, cx)];
    }
    let mut out = Vec::new();
    if !personalizing && !notes && size.0 >= 540. {
        let b = view.host.store(cx);
        let quick = onboarding["quickStart"] == true;
        let previous = (std::env::var("BAY_RETURN_ROW").as_deref() == Ok("1"))
            .then(|| bay_runtime::new_tab::previous_work(b, view.id))
            .flatten();
        let receipt = &onboarding["lastImport"];
        if b.windows
            .get(view.id)
            .is_some_and(|w| receipt["space"] == w.space_id)
            && (receipt["state"] != "done"
                || receipt["bookmarks"].as_u64().unwrap_or_default() > 0
                || receipt["history"].as_u64().unwrap_or_default() > 0
                || receipt["tab"].as_str().is_some_and(|id| {
                    bay_runtime::import_apply::can_open_imported_page(
                        b,
                        &b.windows[view.id].space_id,
                        id,
                    )
                })
                || cx
                    .try_global::<bay_parts::import::BackgroundImport>()
                    .is_some_and(|s| s.0.is_some()))
        {
            out.push(super::banners::import_row(view, theme, receipt, cx));
        } else if quick || previous.is_some() {
            out.push(super::banners::start_row(view, theme, quick, previous, cx));
        }
    }
    if notes {
        out.extend(super::postcard::card(view, theme, size, cx));
    }
    if !personalizing
        && let Some(banner) = model::banner(&onboarding, now(), notes, || view.host.ask_done())
    {
        out.push(super::banners::render(
            view,
            theme,
            banner == model::Banner::CheckIn,
            cx,
        ));
    }
    out
}

pub(super) fn open_page(window: &str, cx: &mut App) {
    super::postcard::reset(window, cx);
    super::close_bar(window, cx);
    cx.default_global::<Cards>().page = Some(window.to_owned());
    retire(cx);
}

pub(super) fn close_page(window: &str, cx: &mut App) {
    if cx.default_global::<Cards>().page.as_deref() == Some(window) {
        cx.default_global::<Cards>().page = None;
        cx.refresh_windows();
    }
}

pub(super) fn dismiss_quick_start(cx: &mut App) {
    let mut saved = onboarding();
    saved["quickStart"] = json!(false);
    write("onboarding.json", &saved);
    cx.refresh_windows();
}

pub(super) fn dismiss_import(cx: &mut App) {
    let mut saved = onboarding();
    saved["lastImport"] = Value::Null;
    write("onboarding.json", &saved);
    cx.refresh_windows();
}
