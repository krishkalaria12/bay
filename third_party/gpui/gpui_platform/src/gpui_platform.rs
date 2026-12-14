//! Convenience crate that re-exports GPUI's platform traits and the
//! `current_platform` constructor so consumers don't need `#[cfg]` gating.

pub use gpui::Platform;

#[cfg(target_family = "wasm")]
pub use gpui_platform_web::WebBackendPreference;

use std::rc::Rc;

/// Returns a background executor for the current platform.
pub fn background_executor() -> gpui::BackgroundExecutor {
    current_platform(true).background_executor()
}

pub fn application() -> gpui::Application {
    gpui::Application::with_platform(current_platform(false))
}

pub fn headless() -> gpui::Application {
    gpui::Application::with_platform(current_platform(true))
}

#[cfg(target_os = "macos")]
pub use gpui_platform_macos::hosted_window as macos_hosted_window;

#[cfg(target_os = "macos")]
pub fn attached_macos_application() -> gpui::Application {
    gpui::Application::with_platform(gpui_platform_macos::MacPlatform::new_attached())
}

#[cfg(target_os = "macos")]
pub fn prewarm_macos_renderer() {
    gpui_platform_macos::metal_renderer::prewarm_renderer();
}

/// Creates GPUI dispatch inside the host's existing Windows message pump.
///
/// Construct and launch with `run_embedded` on the host's STA UI thread. Retain the
/// application handle until shutdown, and drop it before the host pump stops.
/// Native window rendering must be supplied separately by the host.
#[cfg(target_os = "windows")]
pub fn attached_windows_application() -> anyhow::Result<gpui::Application> {
    Ok(gpui::Application::with_platform(Rc::new(
        gpui_platform_windows::WindowsPlatform::new_attached()?,
    )))
}

/// Creates a Linux GPUI driver for the host's UI scheduler without opening a display connection.
///
/// Retain the driver and the application created with its `platform()`. Watch the
/// driver's readiness FD and deadline, dispatch on notification, then refresh both
/// registrations. Remove the watches before dropping the driver on its creating
/// UI thread. Native window rendering must be supplied separately by the host.
#[cfg(all(
    any(target_os = "linux", target_os = "freebsd"),
    not(target_env = "ohos")
))]
pub fn attached_linux_driver() -> anyhow::Result<gpui_platform_linux::LinuxHostDriver> {
    gpui_platform_linux::LinuxHostDriver::new()
}

/// Returns a Linux app that may switch among `allowed_modes`.
///
/// It starts windowed in the process's own environment, or headless if that names no allowed
/// display server. Set another initial mode with [`gpui::Application::with_windowing`], and
/// switch later with [`gpui::App::request_windowing`].
#[cfg(all(
    any(target_os = "linux", target_os = "freebsd"),
    not(target_env = "ohos")
))]
pub fn linux(allowed_modes: gpui::WindowingModes) -> gpui::Application {
    gpui::Application::with_platform(gpui_platform_linux::linux_platform(allowed_modes))
}

#[cfg(target_family = "wasm")]
pub fn application_with_web_backend(backend_preference: WebBackendPreference) -> gpui::Application {
    let platform = Rc::new(gpui_platform_web::WebPlatform::new_with_backend(
        true,
        backend_preference,
    ));
    gpui::Application::with_platform(platform)
}

/// Unlike `application`, this function returns a single-threaded web application.
#[cfg(target_family = "wasm")]
pub fn single_threaded_web() -> gpui::Application {
    let platform = Rc::new(gpui_platform_web::WebPlatform::new(false));
    gpui::Application::with_platform(platform)
}

/// Initializes panic hooks and logging for the web platform.
/// Call this before running the application in a wasm_bindgen entrypoint.
#[cfg(target_family = "wasm")]
pub fn web_init() {
    console_error_panic_hook::set_once();
    gpui_platform_web::init_logging();
}

/// Returns the default [`Platform`] for the current OS.
pub fn current_platform(headless: bool) -> Rc<dyn Platform> {
    cfg_select! {
        target_os = "ios" => gpui_platform_ios::current_platform(headless),
        target_os = "macos" => Rc::new(gpui_platform_macos::MacPlatform::new(headless)),
        target_os = "windows" => Rc::new(
            gpui_platform_windows::WindowsPlatform::new(headless)
                .expect("failed to initialize Windows platform"),
        ),
        all(
            any(target_os = "linux", target_os = "freebsd"),
            not(target_env = "ohos")
        ) => gpui_platform_linux::current_platform(headless),
        target_family = "wasm" => {
            let _ = headless;
            Rc::new(gpui_platform_web::WebPlatform::new_with_backend(
                true,
                gpui_platform_web::WebBackendPreference::Auto,
            ))
        },
    }
}
