//! The app's side of the host adapters (bay-platform): the callbacks they need from it, given before anything starts,
//! and on Windows and Linux the entry points the Chromium host calls.

use bay_platform::hooks::{Hooks, install};

/// Gives bay-platform the app's callbacks. Runs first in every entry point.
pub(crate) fn install_hooks() {
    install(Hooks {
        #[cfg(target_os = "macos")]
        run_loop_busy: crate::diagnostics::activity,
        refresh_later: crate::app::refresh_later,
        picker_without_window: || crate::diagnostics::hit("picker_without_window"),
        toast: |cx, window, title, message| {
            crate::toast::show(
                cx,
                window,
                crate::toast::Toast::plain(title).message(message),
            )
        },
        settings_name: crate::prompts::SETTINGS,
        is_settings_window: |handle| {
            handle
                .downcast::<crate::settings::SettingsWindow>()
                .is_some()
        },
        handles: crate::import::native::handles,
        call: |verb, args, done| crate::import::native::call(verb, args, done),
        ask: crate::import::native::ask,
    });
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
mod entry {
    use bay_engine::chromium::ffi;

    /// # Safety
    /// Called once by Chromium on its UI thread with live, versioned ABI tables.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn bay_gpui_app_start(
        host: *const ffi::HostApi,
        params: *const ffi::StartParams,
    ) -> *const ffi::AppApi {
        super::install_hooks();
        // SAFETY: as the caller's.
        unsafe { bay_platform::chromium::start(host, params, crate::app::launch) }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn bay_gpui_app_stop() {
        bay_platform::chromium::stop(crate::app::stop);
    }
}
