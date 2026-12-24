//! Bay's existing GPUI app, store and runtime, shared by desktop host entry points.
//!
//! The macOS binary calls `run` on the process's main thread. Chromium owns the event loop and
//! invokes the app after engine startup. Native hosting is isolated in bay-platform (re-exported as
//! `platform`); UI modules call capability adapters selected for each desktop, and `host_hooks` gives it the app's
//! callbacks.
//! The Settings window is bay-settings (used as `settings`); `settings_host` gives it the app and the app's own panes.

mod adaptive_dark;
mod app;
mod ask;
mod bookmarks_bar;
mod capture_host;
mod card;
#[cfg(feature = "harness")]
mod change_probe;
mod chrome_tabs;
mod cli;
mod command_bar_host;
mod commands;
mod desktop;
mod diagnostics;
mod engine;
mod extensions_host;
mod feature_metrics;
mod feedback;
#[cfg(all(feature = "harness", debug_assertions))]
mod gallery_pictures;
mod host;
mod host_hooks;
mod icon_grid;
mod kill_switches;
mod library_host;
mod little_bay;
mod live_host;
#[cfg(target_os = "macos")]
mod mac;
mod menu_bar;
mod motion;
#[cfg(feature = "harness")]
mod overlay_probe;
mod page_engines;
mod pages_host;
mod peek;
mod plugin_host;
use bay_plugins_ui as plugins;
mod profile_cleanup;
mod prompts;
mod reading;
mod settings_host;
mod sidebar;
mod site;
mod site_search;
mod space_panel_host;
mod sync;
mod tab_strip;
mod telemetry;
mod tidy;
mod toast;
mod toolbar_actions;
mod translate_host;
mod updates;
mod window;

use bay_calendar as calendar;
use bay_capture as capture;
use bay_command_bar as command_bar;
use bay_extensions as extensions;
use bay_import_ui as import;
use bay_library::{boosts, easel, library, sharing};
use bay_live_ui as live;
use bay_media as media;
use bay_new_tab as new_tab;
use bay_onboarding as onboarding;
use bay_pages as pages;
pub use bay_platform as platform;
use bay_settings as settings;
use bay_space_panel as space_panel;
use bay_translate as translate;

/// Runs the app on the process's main thread and returns Chromium's exit code after shutdown.
///
/// Pass the complete process argument list, including the executable name. Call once, before
/// starting other threads: startup selects the development profile before Chromium reads it.
/// This entry point owns engine startup; an embedded host will also need executor wakeups and
/// native window attachment before it can drive the same app on another platform.
#[cfg(target_os = "macos")]
pub fn run(args: impl IntoIterator<Item = String>) -> i32 {
    app::run(args)
}
