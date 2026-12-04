//! Bay's ties to the Mac: Finder files in the sidebar.

pub mod files;

use gpui::{App, Context, Entity};
use serde_json::{Value, json};

use crate::app::Shell;

pub fn start(shell: &Entity<Shell>, cx: &mut App) {
    files::start(shell, cx);
}

/// The store changed.
pub fn follow(shell: &Shell, cx: &mut Context<Shell>) {
    files::follow(shell, cx);
}

/// A window came forward.
pub fn window_focused(cx: &mut Context<Shell>) {
    let shell = cx.entity();
    cx.defer(move |cx| files::refresh(&shell, cx));
}

/// `{"app": "mac", "area": …, "do": …}`: a check of one of these.
pub fn dev(command: &Value, shell: &Entity<Shell>, cx: &mut App) -> Value {
    match command["area"].as_str().unwrap_or_default() {
        "files" => files::dev(command, shell, cx),
        other => json!({ "error": format!("no area {other}") }),
    }
}
