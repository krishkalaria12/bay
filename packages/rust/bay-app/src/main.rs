//! Bay on GPUI (docs/gpui-desktop-plan.html). macOS first: NNCore makes the windows and their pages, GPUI draws the app
//! in them, and the store (bay-state) is the React Native app's, read and written in place.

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
mod routes;
#[cfg(target_os = "macos")]
mod settings;
#[cfg(target_os = "macos")]
mod sharing;
#[cfg(target_os = "macos")]
mod sidebar;
#[cfg(target_os = "macos")]
mod site;
#[cfg(target_os = "macos")]
mod space_icons;
#[cfg(target_os = "macos")]
mod space_panel;
#[cfg(target_os = "macos")]
mod symbol_colors;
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

fn main() {
    #[cfg(target_os = "macos")]
    std::process::exit(app::run());
    #[cfg(not(target_os = "macos"))]
    eprintln!(
        "bay: the GPUI app runs on macOS for now (docs/gpui-desktop-plan.html, Phase 6 for Windows and Linux)"
    );
}
