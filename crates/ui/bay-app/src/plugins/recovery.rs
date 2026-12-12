//! Host-owned controls. Stopping and restarting never waits for plugin JavaScript.
use std::cell::RefCell;

use bay_runtime::plugins_pane::SafeMode;
use gpui::App;

use super::{MODEL, Status, data_dir, halted, portable, reload, stop_one};

pub const PAUSED: &str = "Paused by Plugin Safe Mode";

thread_local! {
    static MODE: RefCell<SafeMode> = RefCell::new(SafeMode::load(
        data_dir().as_ref(), std::env::var("BAY_PLUGIN_SAFE_MODE").ok().as_deref(),
    ));
}

pub fn safe_mode() -> bool {
    MODE.with_borrow(SafeMode::enabled)
}

pub fn forced() -> bool {
    MODE.with_borrow(SafeMode::forced)
}

pub fn error() -> Option<String> {
    MODE.with_borrow(|mode| mode.error().map(str::to_owned))
}

pub fn set_safe_mode(enabled: bool, cx: &mut App) {
    MODE.with_borrow_mut(|mode| mode.set(enabled, data_dir().as_ref()));
    if safe_mode() {
        // Cancel every process before scanning the folder, even if its files are missing.
        let running = MODEL.with_borrow(|m| m.running.keys().cloned().collect::<Vec<_>>());
        for id in running {
            stop_one(&id, Status::Off, Some(PAUSED));
        }
    }
    reload(cx);
}

pub fn restart(id: &str, cx: &mut App) {
    if safe_mode() || halted() || !MODEL.with_borrow(|m| m.saved.enabled.get(id) == Some(&true)) {
        return;
    }
    stop_one(id, Status::Off, None);
    reload(cx);
}

pub fn diagnostics(id: &str) -> Vec<String> {
    let mut rows = MODEL.with_borrow(|m| {
        let Some(live) = m.running.get(id) else {
            return vec!["No active process".to_owned()];
        };
        let mut lines = vec![format!(
            "Generation {} · {} pending runs",
            live.generation,
            live.runs.len()
        )];
        if live.manifest.manifest_version == 1 {
            lines.push(format!("{} active requests", live.fetches));
        }
        lines
    });
    rows.extend(portable::diagnostics(id));
    rows
}
