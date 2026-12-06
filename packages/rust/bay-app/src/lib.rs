//! Bay's existing GPUI app, store and runtime, shared by desktop host entry points.
//!
//! The macOS binary calls `run` on the process's main thread. Chromium owns the event loop and
//! invokes the app after engine startup. Native hosting is isolated in `platform`; UI modules that
//! still consume Swift services remain macOS-gated until those services have desktop adapters.

#[cfg(target_os = "macos")]
mod a11y;
#[cfg(target_os = "macos")]
mod app;
#[cfg(target_os = "macos")]
mod ask;
#[cfg(target_os = "macos")]
mod bench;
#[cfg(target_os = "macos")]
mod boosts;
#[cfg(target_os = "macos")]
mod calendar;
#[cfg(target_os = "macos")]
mod capture;
#[cfg(target_os = "macos")]
mod card;
#[cfg(target_os = "macos")]
mod change_probe;
#[cfg(target_os = "macos")]
mod chrome_tabs;
#[cfg(target_os = "macos")]
mod cli;
#[cfg(target_os = "macos")]
mod command_bar;
#[cfg(target_os = "macos")]
mod commands;
#[cfg(target_os = "macos")]
mod easel;
#[cfg(target_os = "macos")]
mod engine;
#[cfg(target_os = "macos")]
mod extensions;
#[cfg(target_os = "macos")]
mod feedback;
#[cfg(target_os = "macos")]
mod frames;
#[cfg(target_os = "macos")]
mod icon_grid;
#[cfg(target_os = "macos")]
mod import;
#[cfg(target_os = "macos")]
mod kill_switches;
#[cfg(target_os = "macos")]
mod library;
#[cfg(target_os = "macos")]
mod little_bay;
#[cfg(target_os = "macos")]
mod live;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
mod media;
#[cfg(target_os = "macos")]
mod menu_bar;
#[cfg(target_os = "macos")]
mod motion;
#[cfg(target_os = "macos")]
mod new_tab;
#[cfg(target_os = "macos")]
mod onboarding;
#[cfg(target_os = "macos")]
mod overlay_probe;
#[cfg(target_os = "macos")]
mod page_engines;
#[cfg(target_os = "macos")]
mod pages;
#[cfg(target_os = "macos")]
mod peek;
#[cfg(target_os = "macos")]
mod plugins;
#[cfg(target_os = "macos")]
mod profile_cleanup;
#[cfg(target_os = "macos")]
mod prompts;
#[cfg(target_os = "macos")]
mod settings;
#[cfg(target_os = "macos")]
mod sharing;
#[cfg(target_os = "macos")]
mod sidebar;
#[cfg(target_os = "macos")]
mod site;
pub mod space_icons;
#[cfg(target_os = "macos")]
mod space_panel;
pub mod symbol_colors;
#[cfg(target_os = "macos")]
mod sync;
#[cfg(target_os = "macos")]
mod tab_strip;
#[cfg(target_os = "macos")]
mod telemetry;
#[cfg(target_os = "macos")]
mod tidy;
#[cfg(target_os = "macos")]
mod toast;
#[cfg(target_os = "macos")]
mod tokens;
#[cfg(target_os = "macos")]
mod toolbar_actions;
#[cfg(target_os = "macos")]
mod translate;
#[cfg(target_os = "macos")]
mod updates;
#[cfg(target_os = "macos")]
mod window;

#[cfg(target_os = "macos")]
mod platform;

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
