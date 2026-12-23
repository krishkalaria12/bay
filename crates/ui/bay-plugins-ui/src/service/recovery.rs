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
        if live.package.manifest.manifest_version == 1 {
            lines.push(format!("{} active requests", live.fetches));
        }
        lines
    });
    rows.extend(super::development::status(id));
    rows.extend(portable::diagnostics(id));
    rows
}

pub(crate) use bay_runtime::plugins_pane::valid_shortcut;

pub(crate) fn arm_root(cx: &mut App) -> Result<(), String> {
    let token = MODE.with_borrow_mut(|mode| mode.arm_root(data_dir().as_ref()))?;
    if let Some(token) = token {
        cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(15))
                .await;
            MODE.with_borrow_mut(|mode| mode.root_ready(token, data_dir().as_ref()));
        })
        .detach();
    }
    Ok(())
}

pub(crate) fn clean_exit() {
    MODE.with_borrow_mut(|mode| mode.clean_exit(data_dir().as_ref()));
}

pub fn window_context(window: &str) -> gpui::KeyContext {
    let mut context = gpui::KeyContext::default();
    context.add("BrowserWindow");
    if !safe_mode() && !halted() {
        for name in super::shortcut_names(window) {
            if valid_shortcut(&name) {
                context.add(format!(
                    "PluginShortcut{}",
                    &name["ctrl-alt-shift-".len()..]
                ));
            }
        }
    }
    context
}

/// Reserve recovery everywhere. Native views only yield other chords when their
/// window's rendered key context contains a live plugin registration.
pub(crate) fn install(cx: &mut App) {
    use bay_platform::PluginHostKey;
    use gpui::{KeyBinding, KeyBindingContextPredicate};

    let mut bindings = vec![KeyBinding::new(
        "ctrl-alt-shift-escape",
        PluginHostKey,
        None,
    )];
    for key in 'a'..='z' {
        let context = KeyBindingContextPredicate::parse(&format!("PluginShortcut{key}"))
            .expect("static plugin key context");
        bindings.push(
            KeyBinding::load(
                &format!("ctrl-alt-shift-{key}"),
                Box::new(PluginHostKey),
                Some(context.into()),
                false,
                None,
                cx,
            )
            .expect("static plugin shortcut"),
        );
    }
    cx.bind_keys(bindings);
    cx.intercept_keystrokes(|event, window, cx| {
        let key = &event.keystroke;
        let m = key.modifiers;
        if !m.control || !m.alt || !m.shift || m.platform || m.function {
            return;
        }
        if key.key == "escape" {
            cx.stop_propagation();
            if !safe_mode() {
                set_safe_mode(true, cx);
            }
            return;
        }
        if safe_mode()
            || halted()
            || event.input_preference == gpui::InputPreference::CharacterInput
        {
            return;
        }
        let name = format!("ctrl-alt-shift-{}", key.key);
        // A replacement can remove the focused GPUI node. The actual window
        // handle stays authoritative even when its context stack is empty.
        if valid_shortcut(&name) && super::shortcut(window.window_handle(), &name, cx) {
            cx.stop_propagation();
        }
    })
    .detach();
}
