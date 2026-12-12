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
mod boosts;
mod calendar;
mod capture;
mod card;
mod change_probe;
mod chrome_tabs;
mod cli;
mod command_bar;
mod commands;
mod desktop;
mod easel;
mod engine;
mod extensions;
mod feedback;
mod host_hooks;
mod icon_grid;
mod import;
mod kill_switches;
mod library;
mod little_bay;
mod live;
#[cfg(target_os = "macos")]
mod mac;
mod media;
mod menu_bar;
mod motion;
mod new_tab;
mod onboarding;
mod overlay_probe;
mod page_engines;
mod pages;
mod peek;
mod plugins;
mod profile_cleanup;
mod prompts;
mod settings_host;
mod sharing;
mod sidebar;
mod site;
mod space_panel;
mod sync;
mod tab_strip;
mod telemetry;
mod tidy;
mod toast;
mod toolbar_actions;
mod translate;
mod updates;
mod window;

pub use bay_platform as platform;
use bay_settings as settings;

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
