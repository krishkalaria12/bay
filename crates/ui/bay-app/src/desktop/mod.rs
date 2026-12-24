//! Shared desktop files and notification orchestration, with optional Apple integration.

pub mod files;

pub mod notifications;

use gpui::{App, Context, Entity};
use serde_json::Value;
#[cfg(feature = "harness")]
use serde_json::json;

use crate::app::Shell;

pub fn start(shell: &Entity<Shell>, cx: &mut App) {
    files::start(shell, cx);
    notifications::start(shell, cx);
    #[cfg(target_os = "macos")]
    crate::mac::integration::start(shell, cx);
}

/// A page view's event, when it's the Mac's (a notification).
pub fn page_event(
    shell: &mut Shell,
    tab_id: &str,
    name: &str,
    payload: &Value,
    cx: &mut Context<Shell>,
) {
    notifications::page_event(shell, tab_id, name, payload, cx);
}

/// The app became active, or went to the background.
pub fn set_active(active: bool) {
    notifications::set_active(active);
}

/// The shell's tick.
pub fn tick() {
    notifications::tick();
}

/// The store changed.
pub fn follow(shell: &Shell, cx: &mut Context<Shell>) {
    files::follow(shell, cx);
    #[cfg(target_os = "macos")]
    crate::mac::integration::follow(cx);
}

/// A window came forward.
pub fn window_focused(cx: &mut Context<Shell>) {
    let shell = cx.entity();
    cx.defer(move |cx| files::refresh(&shell, cx));
}

/// `{"app": "mac", "area": …, "do": …}`: a check of one of these.
#[cfg(feature = "harness")]
pub fn dev(command: &Value, shell: &Entity<Shell>, cx: &mut App) -> Value {
    match command["area"].as_str().unwrap_or_default() {
        "files" => files::dev(command, shell, cx),
        "notifications" => notifications::dev(command, shell, cx),
        #[cfg(target_os = "macos")]
        "integration" => crate::mac::integration::dev(command, shell, cx),
        other => json!({ "error": format!("no area {other}") }),
    }
}
