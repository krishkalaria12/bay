//! Reference host adapter: Chromium owns AppKit windows and GPUI draws into their root views.

mod paths;
mod routes;

use bay_engine::host::FileAction;
use gpui::{App, Application, ExternalWindowHandle, NativeView, Window, WindowOptions};

pub use bay_engine::macos::NativeEngine as ServiceEngine;
pub use bay_engine::macos::{on_app_event, reply_terminate, run, shell, system_state, terminate};

pub fn service_engine() -> ServiceEngine {
    ServiceEngine
}

pub fn application() -> Application {
    gpui_platform::attached_macos_application()
}

pub fn prewarm_renderer() {
    gpui_platform::prewarm_macos_renderer();
}

pub fn window_options(chrome: &shell::ChromeWindow) -> WindowOptions {
    // SAFETY: the live window's NSWindow and embedded root view, on the main thread.
    let host = unsafe { ExternalWindowHandle::new(chrome.ns_window(), chrome.root_view()) };
    WindowOptions {
        host_window: Some(host),
        ..WindowOptions::default()
    }
}

/// Attaches a newly created engine page. Call before putting its view in any other hierarchy.
pub fn attach_page(
    page: &shell::PageView,
    window: &mut Window,
    cx: &mut App,
) -> gpui::Result<NativeView> {
    // SAFETY: the caller just created this page, whose view has no parent. GPUI retains it and
    // owns its frame and ordering from this point; the engine page remains alive in Shell::live.
    let view = unsafe { NativeView::new(page.view(), window, cx) }?;
    view.reserve_action::<crate::PluginHostKey>();
    Ok(view)
}

pub fn route_window(chrome: &shell::ChromeWindow) -> bool {
    bay_engine::macos::route_ns_window(chrome.ns_window(), routes::GpuiRoutes)
}

pub fn open_file(path: &str) {
    super::files::file_action(FileAction::Open, path);
}

/// Native input for the settings-window development probe.
pub fn simulate_mouse(window: &Window, steps: &str) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if let Ok(handle) = HasWindowHandle::window_handle(window)
        && let RawWindowHandle::AppKit(appkit) = handle.as_raw()
    {
        // SAFETY: the window's own view, alive during its GPUI update; main thread.
        unsafe { shell::simulate_mouse_in_view(appkit.ns_view.as_ptr(), steps) };
    }
}

pub fn data_dir() -> Option<bay_state::DataDir> {
    bay_state::DataDir::from_host(
        paths::document_root(
            std::env::var_os("HOME").as_deref(),
            option_env!("BAY_DISTRIBUTION") == Some("1"),
        ),
        std::env::var_os(bay_state::documents::DATA_DIR_ENV).map(Into::into),
    )
}

pub fn development_data_dir() -> Option<std::path::PathBuf> {
    paths::development_data_dir(std::env::var_os("HOME").as_deref())
}

/// Opens GPUI in the live AppKit host window.
pub fn open_window<V: 'static + gpui::Render>(
    cx: &mut App,
    _chrome: &shell::ChromeWindow,
    options: WindowOptions,
    build: impl FnOnce(&mut Window, &mut App) -> gpui::Entity<V> + 'static,
) -> gpui::Result<gpui::WindowHandle<V>> {
    cx.open_window_sync(options, build)
}
