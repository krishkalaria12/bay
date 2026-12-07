//! Chromium-owned Windows/Linux windows, composed by the shared GPUI hosted backend.
mod entry;
mod host;

pub(super) use host::registered_window;

use bay_engine::chromium as engine;
use gpui::{App, Entity, NativeView, Render, Window, WindowHandle, WindowOptions};

pub(crate) use engine::NativeEngine as ServiceEngine;
pub(crate) use engine::shell;
pub(crate) use engine::{on_app_event, reply_terminate, system_state, terminate};

pub(crate) fn service_engine() -> ServiceEngine {
    ServiceEngine
}
#[cfg(target_os = "windows")]
pub(crate) fn application() -> gpui::Application {
    gpui_platform::attached_windows_application()
        .expect("Chromium's attached Windows GPUI platform")
}
#[cfg(target_os = "linux")]
pub(crate) fn application() -> gpui::Application {
    entry::application()
}

pub(crate) fn window_options(_chrome: &shell::ChromeWindow) -> WindowOptions {
    WindowOptions::default()
}
pub(crate) fn open_window<V: 'static + Render>(
    cx: &mut App,
    chrome: &shell::ChromeWindow,
    options: WindowOptions,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> gpui::Result<WindowHandle<V>> {
    let adapter = host::Adapter::new(chrome);
    let backend = adapter.backend()?;
    cx.open_platform_window(options, backend, move |window, cx| {
        host::register(window.window_handle(), &adapter);
        build(window, cx)
    })
}
pub(crate) fn attach_page(
    page: &shell::PageView,
    window: &mut Window,
    cx: &mut App,
) -> gpui::Result<NativeView> {
    host::attach_page(page, window, cx)
}
pub(crate) fn route_window(chrome: &shell::ChromeWindow) -> bool {
    chrome.is_live()
}
pub(crate) fn data_dir() -> Option<bay_state::DataDir> {
    bay_state::DataDir::from_host(engine::document_root(), None)
}
pub(crate) fn development_data_dir() -> Option<std::path::PathBuf> {
    None
}
pub(crate) fn open_file(path: &str) {
    shell::file_action(bay_engine::host::FileAction::Open, path);
}
pub(crate) fn simulate_mouse(_window: &Window, _steps: &str) {
    eprintln!("bay: native mouse simulation is unavailable in the Chromium host");
}
