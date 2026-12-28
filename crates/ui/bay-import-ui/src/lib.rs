//! Import from Another Browser (components/import, packages/import): its own window, reading Chrome, Arc, Firefox, Zen
//! and the rest from their data folders (bay_import::browsers), and onboarding's handoff on the same flow.

pub mod native;
mod window;

use bay_parts::import::ImportFlow;
use bay_platform::may_focus;
use gpui::{
    App, AppContext, Bounds, Global, TitlebarOptions, WindowBounds, WindowHandle, WindowOptions,
    point, px, size,
};

use window::ImportWindow;

/// The import window and any pending request to open it.
#[derive(Default)]
struct Imports {
    window: Option<WindowHandle<ImportWindow>>,
    /// GPUI is opening the window: another ask waits for that one.
    opening: bool,
    pending_browser: Option<String>,
}

impl Global for Imports {}

/// Opens the import window (openImport), showing `browser` first when it's given, or brings it back.
pub fn open(browser: Option<String>, cx: &mut App) {
    cx.defer(move |cx| open_now(browser, cx));
}

fn open_now(browser: Option<String>, cx: &mut App) {
    if let Some(handle) = cx.default_global::<Imports>().window {
        let shown = handle.update(cx, |view, window, cx| {
            if let Some(id) = &browser {
                view.flow.update(cx, |flow, cx| {
                    if flow.step == bay_runtime::import_flow::Step::Loading {
                        flow.requested = Some(id.clone());
                    } else if flow.step == bay_runtime::import_flow::Step::Choose {
                        flow.choose(id, cx);
                    }
                });
            }
            if may_focus() {
                window.activate_window();
            }
        });
        if shown.is_ok() {
            return;
        }
    }
    if cx.default_global::<Imports>().opening {
        if browser.is_some() {
            cx.default_global::<Imports>().pending_browser = browser;
        }
        return;
    }
    let bounds = Bounds::centered(None, size(px(640.), px(600.)), cx);
    let options = WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some("Import from Another Browser".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(9.), px(9.))),
        }),
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(640.), px(600.))),
        focus: may_focus(),
        ..WindowOptions::default()
    };
    let opening = bay_platform::open_auxiliary_window(
        cx,
        bay_platform::AuxiliaryWindowKind::Import,
        options,
        move |window, cx| {
            let flow = cx
                .default_global::<bay_parts::import::BackgroundImport>()
                .0
                .take()
                .unwrap_or_else(|| cx.new(|cx| ImportFlow::new(bay_host::host(cx), browser, cx)));
            cx.new(|cx| ImportWindow::new(flow, window, cx))
        },
    );
    cx.default_global::<Imports>().opening = true;
    cx.spawn(async move |cx| {
        let handle = opening.await.ok();
        cx.update(|cx| {
            let browser = {
                let imports = cx.default_global::<Imports>();
                imports.opening = false;
                imports.window = handle;
                imports.pending_browser.take()
            };
            if browser.is_some() {
                open_now(browser, cx);
            }
        });
    })
    .detach();
}

/// The window closed: the next Import opens a new one.
fn closed(id: gpui::WindowId, cx: &mut App) {
    if cx
        .default_global::<Imports>()
        .window
        .is_some_and(|handle| gpui::AnyWindowHandle::from(handle).window_id() == id)
    {
        cx.default_global::<Imports>().window = None;
    }
}

/// The dev harness's `{"app": "import", …}`: `"do": "open"` opens the window; the rest go to its flow
/// (ImportFlow::dev); `"mouse": [steps]` clicks in it, as the harness's mouse does in Settings.
pub fn dev(command: serde_json::Value, cx: &mut App) {
    let Some(handle) = cx.default_global::<Imports>().window else {
        if command.get("do").and_then(|v| v.as_str()) == Some("open") {
            open(
                command
                    .get("id")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
                cx,
            );
        }
        return;
    };
    if let Some(keys) = command["keys"].as_array()
        && std::env::var_os("BAY_BACKGROUND").is_some()
    {
        let _ = cx.update_window(handle.into(), |_, window, cx| {
            for key in keys.iter().filter_map(serde_json::Value::as_str) {
                if let Ok(key) = gpui::Keystroke::parse_with_os(key, gpui::OperatingSystem::Mac) {
                    window.dispatch_keystroke(key, cx);
                }
            }
        });
        return;
    }
    if let Some(steps) = command.get("mouse").map(|s| s.to_string()) {
        let _ = handle.update(cx, |_, window, _| {
            bay_platform::simulate_mouse(window, &steps)
        });
        return;
    }
    if let Some(y) = command.get("scroll").and_then(serde_json::Value::as_f64) {
        let _ = handle.update(cx, |view, _, cx| {
            view.scroll.set_offset(gpui::point(px(0.), px(-(y as f32))));
            cx.notify();
        });
        return;
    }
    let _ = handle.update(cx, |view, _, cx| {
        view.flow.update(cx, |flow, cx| {
            if let Err(error) = flow.dev(&command, cx) {
                eprintln!("bay: {error}");
            }
        });
    });
}

/// The window's flow as the dev harness reads it.
pub fn describe(cx: &App) -> serde_json::Value {
    cx.try_global::<Imports>()
        .and_then(|i| i.window)
        .and_then(|handle| handle.read(cx).ok())
        .map_or(serde_json::Value::Null, |view| {
            let mut state = view.flow.read(cx).describe();
            if std::env::var_os("BAY_BACKGROUND").is_some() {
                state["passwordLength"] = view.password_length(cx).into();
            }
            state
        })
}
