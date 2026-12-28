//! What the host adapters need from the app above them, given once at startup (`install`) before any host operation
//! runs: the app is the crate that knows its windows, toasts and in-process services, so this crate calls back into it
//! instead of depending on it.

use std::sync::OnceLock;

use gpui::AnyWindowHandle;
use serde_json::Value;

/// Hears an in-process service's answer.
pub type Done = Box<dyn FnOnce(Value)>;

/// The app's callbacks.
pub struct Hooks {
    /// Marks the main run loop active after wake and idle before waiting.
    #[cfg(target_os = "macos")]
    pub run_loop_busy: fn(bool),
    /// Queues a redraw after a native or background callback, including one delivered during a GPUI update.
    pub refresh_later: fn(),
    /// Counts a native UI request missing its originating window.
    pub picker_without_window: fn(),
    /// Shows a toast with `title` and `message` in browser window `window`.
    pub toast: fn(cx: &mut gpui::App, window: &str, title: &'static str, message: &'static str),
    /// The Settings window's logical name in service requests, and whether a GPUI window is Settings.
    pub settings_name: &'static str,
    pub is_settings_window: fn(AnyWindowHandle) -> bool,
    /// The service verbs the app answers in process (import), and its answers to them.
    pub handles: fn(verb: &str) -> bool,
    pub call: fn(verb: &str, args: &Value, done: Done),
    pub ask: fn(verb: &str, args: &Value) -> Value,
}

static HOOKS: OnceLock<Hooks> = OnceLock::new();

/// Gives the app's callbacks; only the first call counts.
pub fn install(hooks: Hooks) {
    let _ = HOOKS.set(hooks);
}

pub(crate) fn hooks() -> &'static Hooks {
    HOOKS
        .get()
        .expect("the app installs bay_platform::hooks before it starts")
}

#[cfg(target_os = "macos")]
pub(crate) fn try_hooks() -> Option<&'static Hooks> {
    HOOKS.get()
}
