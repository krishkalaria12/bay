//! Chromium-owned Windows/Linux windows, composed by the shared GPUI hosted backend.
mod entry;
mod host;

pub(crate) use host::registered_window;
pub(crate) use host::set_edit_handler;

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
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) -> gpui::Task<gpui::Result<WindowHandle<V>>> {
    gpui::Task::ready(open_hosted_window(cx, chrome, options, build))
}

/// Opens GPUI in the host's window at once: the host supplies the platform window, so nothing waits.
fn open_hosted_window<V: 'static + Render>(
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
pub(crate) fn open_file(path: &str) {
    shell::file_action(bay_engine::host::FileAction::Open, path);
}
pub(crate) fn simulate_mouse(_window: &Window, _steps: &str) {
    eprintln!("bay: native mouse simulation is unavailable in the Chromium host");
}

pub(super) fn open_auxiliary_window<V: 'static + Render>(
    cx: &mut App,
    kind: super::AuxiliaryWindowKind,
    options: WindowOptions,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> gpui::Result<WindowHandle<V>> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT_AUXILIARY: AtomicU64 = AtomicU64::new(0);
    let kind = match kind {
        super::AuxiliaryWindowKind::Settings => shell::AuxiliaryWindowKind::Settings,
        super::AuxiliaryWindowKind::Import => shell::AuxiliaryWindowKind::Import,
    };
    let id = format!(
        "gpui-aux-{}",
        NEXT_AUXILIARY.fetch_add(1, Ordering::Relaxed)
    );
    let title = options.titlebar.as_ref().and_then(|bar| bar.title.as_ref());
    let size = options
        .window_bounds
        .as_ref()
        .map(|bounds| bounds.get_bounds().size)
        .unwrap_or_else(|| gpui::size(gpui::px(800.), gpui::px(600.)));
    let minimum = options.window_min_size.unwrap_or_default();
    let chrome = shell::ChromeWindow::make_auxiliary(
        &id,
        kind,
        title.map_or("Bay", |title| title.as_ref()),
        [f64::from(size.width), f64::from(size.height)],
        [f64::from(minimum.width), f64::from(minimum.height)],
    )
    .ok_or_else(|| anyhow::anyhow!("Chromium could not create auxiliary window"))?;
    let show = options.show;
    let focus = options.focus;
    match open_hosted_window(cx, &chrome, options, build) {
        Ok(handle) => {
            if show {
                chrome.show(focus);
            }
            Ok(handle)
        }
        Err(error) => {
            chrome.close();
            Err(error)
        }
    }
}
