//! Import from Another Browser (components/import, packages/import): its own window, reading Chrome, Arc, Firefox, Zen
//! and the rest from their data folders (bay_import::browsers), and onboarding's handoff on the same flow.

pub mod flow;
mod window;

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

#[cfg(target_os = "macos")]
use bay_import::browsers::Places;
use gpui::{
    App, AppContext, Bounds, Entity, Global, Image, ImageFormat, TitlebarOptions, WindowBounds,
    WindowHandle, WindowOptions, point, px, size,
};

use crate::app::Shell;
pub use window::{ImportWindow, spinner};

/// The import window, while it's open, and the shell it imports into.
#[derive(Default)]
struct Imports {
    shell: Option<Entity<Shell>>,
    window: Option<WindowHandle<ImportWindow>>,
}

impl Global for Imports {}

/// Where the importer looks. BAY_IMPORT_ROOT (an Application Support folder) and BAY_IMPORT_APPS (Applications
/// folders, ':' between) point it at stand-in profiles; a test instance (BAY_BACKGROUND) without them reads none, so a
/// check never opens the person's own browsers' data.
#[cfg(target_os = "macos")]
pub fn places() -> Option<Places> {
    if let Some(root) = std::env::var_os("BAY_IMPORT_ROOT").filter(|r| !r.is_empty()) {
        let applications = std::env::var("BAY_IMPORT_APPS")
            .map(|apps| {
                apps.split(':')
                    .filter(|a| !a.is_empty())
                    .map(std::path::PathBuf::from)
                    .collect()
            })
            .unwrap_or_default();
        return Some(Places {
            support: root.into(),
            applications,
        });
    }
    if std::env::var_os("BAY_BACKGROUND").is_some() {
        return None;
    }
    std::env::var_os("HOME").map(|home| Places::home(std::path::Path::new(&home)))
}

/// Discovery uses the platform's existing browser roots and profile identity.
pub(crate) async fn list_browsers(
    cx: &mut gpui::AsyncApp,
) -> Result<Vec<serde_json::Value>, String> {
    #[cfg(target_os = "macos")]
    {
        let places = places();
        Ok(cx
            .background_executor()
            .spawn(async move { places.map(|p| p.list()).unwrap_or_default() })
            .await)
    }
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        let _ = cx;
        let answer = crate::platform::services::answer("import.list", serde_json::json!({})).await;
        if let Some(error) = answer["error"].as_str() {
            return Err(error.to_owned());
        }
        serde_json::from_value(answer).map_err(|_| "Invalid native browser list".to_owned())
    }
}

/// Picks one import file as a native filesystem path, with cancellation kept separate from failure.
#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    feature = "chromium-host-tests"
))]
#[cfg_attr(
    all(target_os = "macos", feature = "chromium-host-tests"),
    allow(dead_code)
)]
pub(crate) fn choose_file(
    parent: crate::platform::services::ServiceParent,
    kind: &str,
) -> impl std::future::Future<Output = Result<Option<String>, String>> + 'static {
    let (sender, answer) = futures::channel::oneshot::channel();
    parent.call(
        "BayImport",
        "chooseImportFile",
        &serde_json::json!([kind]),
        move |value| {
            let _ = sender.send(value);
        },
    );
    async move {
        let answer = answer.await.map_err(|_| "host stopped".to_owned())?;
        if answer
            .as_ref()
            .is_err_and(|error| error == "parent window closed")
        {
            return Ok(None);
        }
        match answer? {
            serde_json::Value::Null => Ok(None),
            serde_json::Value::String(path) => Ok(Some(path)),
            _ => Err("Invalid native import file reply".to_owned()),
        }
    }
}

/// Whether windows may take the keyboard and come forward: never in the test mode.
pub fn may_focus() -> bool {
    std::env::var_os("BAY_BACKGROUND").is_none()
}

macro_rules! bundled {
    ($($id:literal),*) => {
        &[$(($id, include_bytes!(concat!("../../../../../apps/browser/assets/browsers/", $id, ".png")))),*]
    };
}

/// The browsers' icons bundled with the React Native app (onboarding/browsers.ts BUNDLED).
const BROWSER_ICONS: &[(&str, &[u8])] = bundled!(
    "arc", "dia", "chrome", "brave", "edge", "firefox", "zen", "safari", "opera", "operaGX",
    "vivaldi", "chromium", "helium", "island"
);

const APP_ICON: &[u8] = include_bytes!("../../../../../apps/browser/assets/app-icon.png");

thread_local! {
    static ICONS: RefCell<HashMap<&'static str, Arc<Image>>> = RefCell::new(HashMap::new());
}

fn cached(key: &'static str, bytes: &'static [u8]) -> Arc<Image> {
    ICONS.with_borrow_mut(|icons| {
        icons
            .entry(key)
            .or_insert_with(|| Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec())))
            .clone()
    })
}

/// A browser's icon by its id (Dia's tabs take Dia's; Chrome's channels take Chrome's).
pub fn browser_icon(id: &str) -> Option<Arc<Image>> {
    let id = match id {
        bay_import::browsers::DIA_TABS_ID => "dia",
        "chromeBeta" | "chromeDev" | "chromeCanary" => "chrome",
        other => other,
    };
    BROWSER_ICONS
        .iter()
        .find(|(name, _)| *name == id)
        .map(|(name, bytes)| cached(name, bytes))
}

/// Bay's own icon (lib/assets.ts APP_ICON).
pub fn app_icon() -> Arc<Image> {
    cached("bay", APP_ICON)
}

/// Remembers the shell, for the windows opened from a command.
pub fn attach(shell: &Entity<Shell>, cx: &mut App) {
    cx.default_global::<Imports>().shell = Some(shell.clone());
}

/// Opens the import window (openImport), showing `browser` first when it's given, or brings it back.
pub fn open(browser: Option<String>, cx: &mut App) {
    cx.defer(move |cx| open_now(browser, cx));
}

fn open_now(browser: Option<String>, cx: &mut App) {
    let Some(shell) = cx.default_global::<Imports>().shell.clone() else {
        return;
    };
    if let Some(handle) = cx.default_global::<Imports>().window {
        let shown = handle.update(cx, |view, window, cx| {
            if let Some(id) = &browser {
                view.flow.update(cx, |flow, cx| {
                    if flow.step == bay_runtime::import_flow::Step::Choose {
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
    let handle = crate::platform::open_auxiliary_window(
        cx,
        crate::platform::AuxiliaryWindowKind::Import,
        options,
        move |window, cx| {
            let flow = cx.new(|cx| flow::ImportFlow::new(shell, browser, cx));
            cx.new(|cx| ImportWindow::new(flow, window, cx))
        },
    )
    .ok();
    cx.default_global::<Imports>().window = handle;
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
            crate::platform::simulate_mouse(window, &steps)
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
